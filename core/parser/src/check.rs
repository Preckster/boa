//! Checks the syntax of a whole script, module or function body without making a tree, and lists its
//! functions.
//!
//! The parser can then leave a function until it is called: the check has seen that there is no early
//! error in it, where it ends, and which variables it takes from the code around it.
//!
//! What the check refuses it does not judge: the parser reads such a script in full and decides. It
//! refuses some scripts that are right, for example those that nest very deeply. It must never accept a
//! script that is wrong, because the error would come at a call and not before the script runs.
//!
//! A script that Boa's parser refuses although it is right would be listed in `NOT_TAKEN` or, if the check
//! took it, in `PARSER_REFUSES` (lists of the tests). Both are empty.
//!
//! This file belongs to the topic `late-parse` of the Preckster fork of Boa (see `PRECK.md`). It is not
//! part of Boa 0.22.0.

#![allow(
    clippy::cast_possible_truncation,
    clippy::struct_excessive_bools,
    missing_debug_implementations
)]
#![allow(
    clippy::pedantic,
    clippy::missing_docs_in_private_items,
    unused_qualifications
)]

use boa_ast::function::{CheckedFunction, FunctionTable, LateFlags};
use boa_string::JsString;

use crate::lexer::{identifier::Identifier, regex::RegExpFlags};
use crate::source::is_high_surrogate;

/// What a text has to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Goal {
    /// A script, or the text of an indirect `eval`.
    Script {
        /// Whether the host makes all code strict.
        strict: bool,
    },
    /// A module.
    Module,
    /// The body of a function without its braces, as `Function` and its siblings take it.
    Body {
        /// Whether `yield` is an operator in it.
        generator: bool,
        /// Whether `await` is an operator in it.
        asynchronous: bool,
    },
}

/// Checks a text. Gives its functions, or `None` if the parser has to decide.
///
/// Functions with a body of less than `least` bytes are left out of the table.
#[must_use]
pub fn functions(units: &[u16], goal: Goal, least: u32) -> Option<FunctionTable> {
    // The check knows only the grammar with annex B. Positions are 32 bits wide here.
    if !cfg!(feature = "annex-b") || units.len() > (u32::MAX / 4) as usize {
        return None;
    }
    let text = utf8(units)?;
    let mut checker = Checker::new(text.as_bytes());
    checker.check(goal).ok()?;
    Some(checker.table(&text, text.len() == units.len(), least))
}

/// The text in UTF-8, or `None` if half of a surrogate pair is in it.
fn utf8(units: &[u16]) -> Option<String> {
    // Scripts are nearly all ASCII, which is only narrowed, a block at once.
    const BLOCK: usize = 64;
    let mut bytes = Vec::with_capacity(units.len() + units.len() / 16);
    let mut rest = units;
    while !rest.is_empty() {
        let mut end = rest.len().min(BLOCK);
        if rest[..end].iter().fold(0, |all, unit| all | unit) < 0x80 {
            bytes.extend(rest[..end].iter().map(|&unit| unit as u8));
        } else {
            if end < rest.len() && is_high_surrogate(rest[end - 1]) {
                end += 1;
            }
            for character in char::decode_utf16(rest[..end].iter().copied()) {
                bytes.extend_from_slice(character.ok()?.encode_utf8(&mut [0; 4]).as_bytes());
            }
        }
        rest = &rest[end..];
    }
    String::from_utf8(bytes).ok()
}

/// How much of the native stack the checker takes at most. A script that nests deeper is refused, and the
/// parser decides. In a release build this is enough for some hundred levels of the dearest kind.
const STACK: usize = 512 * 1024;

/// What the checker leaves free of the native stack, however little it has taken.
const STACK_LEFT: usize = 128 * 1024;

/// About where the native stack ends now.
#[inline(always)]
fn stack_address() -> usize {
    let here = 0_u8;
    std::ptr::from_ref(std::hint::black_box(&here)).addr()
}

/// A syntax error. Where it is, the checker knows.
type R<T = ()> = Option<T>;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tok {
    Eof,
    Bad,
    Name,
    Private,
    Number,
    Text,
    Tick,
    BraceOpen,
    BraceClose,
    ParenOpen,
    ParenClose,
    BracketOpen,
    BracketClose,
    Dot,
    Dots,
    Semicolon,
    Comma,
    Colon,
    Question,
    OptionalDot,
    Arrow,
    Assign,
    OperatorAssign,
    LogicalAssign,
    PlusMinus,
    Step,
    Not,
    Star,
    Slash,
    SlashAssign,
    Power,
    Nullish,
    /// Any other operator between two values, with its precedence.
    Binary(u8),
}

/// The words that the grammar knows. Up to `With` they are never names.
#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
#[rustfmt::skip]
enum Word {
    Break, Case, Catch, Class, Const, Continue, Debugger, Default, Delete, Do, Else, Enum, Export, Extends,
    False, Finally, For, Function, If, Import, In, Instanceof, New, Null, Return, Super, Switch, This, Throw,
    True, Try, Typeof, Var, Void, While, With,
    // Not names in strict mode.
    Reserved, Let, Static, Yield,
    // Names, but not to be bound in strict mode.
    Eval, Arguments,
    Await, Async, Of, Using, Get, Set, Constructor, Plain,
}

fn word(text: &[u8]) -> Word {
    if !(2..=11).contains(&text.len()) || !text[0].is_ascii_lowercase() {
        return Word::Plain;
    }
    match text {
        b"break" => Word::Break,
        b"case" => Word::Case,
        b"catch" => Word::Catch,
        b"class" => Word::Class,
        b"const" => Word::Const,
        b"continue" => Word::Continue,
        b"debugger" => Word::Debugger,
        b"default" => Word::Default,
        b"delete" => Word::Delete,
        b"do" => Word::Do,
        b"else" => Word::Else,
        b"enum" => Word::Enum,
        b"export" => Word::Export,
        b"extends" => Word::Extends,
        b"false" => Word::False,
        b"finally" => Word::Finally,
        b"for" => Word::For,
        b"function" => Word::Function,
        b"if" => Word::If,
        b"import" => Word::Import,
        b"in" => Word::In,
        b"instanceof" => Word::Instanceof,
        b"new" => Word::New,
        b"null" => Word::Null,
        b"return" => Word::Return,
        b"super" => Word::Super,
        b"switch" => Word::Switch,
        b"this" => Word::This,
        b"throw" => Word::Throw,
        b"true" => Word::True,
        b"try" => Word::Try,
        b"typeof" => Word::Typeof,
        b"var" => Word::Var,
        b"void" => Word::Void,
        b"while" => Word::While,
        b"with" => Word::With,
        b"implements" | b"interface" | b"package" | b"private" | b"protected" | b"public" => {
            Word::Reserved
        }
        b"let" => Word::Let,
        b"static" => Word::Static,
        b"yield" => Word::Yield,
        b"eval" => Word::Eval,
        b"arguments" => Word::Arguments,
        b"await" => Word::Await,
        b"async" => Word::Async,
        b"of" => Word::Of,
        b"using" => Word::Using,
        b"get" => Word::Get,
        b"set" => Word::Set,
        b"constructor" => Word::Constructor,
        _ => Word::Plain,
    }
}

#[derive(Clone, Copy)]
struct Token {
    tok: Tok,
    start: usize,
    end: usize,
    /// A line ended before it.
    line: bool,
    /// A string or a number that strict mode forbids.
    odd: bool,
    word: Word,
    /// The number of the name.
    id: u32,
}

// What an expression can still become.
type E = u16;
const OTHER: E = 0;
/// It can stand left of `=`.
const TARGET: E = 1;
/// `x = y`, which in a pattern is a target with a default.
const DEFAULT: E = 2;
/// It holds `{ a = 1 }`, which only a pattern may.
const INIT: E = 4;
/// It can stand beside `++` and `+=`.
const SIMPLE: E = 8;
const NAME: E = 16;
/// An arrow function, which cannot be the side of an operator.
const ARROW: E = 32;
const UNARY: E = 64;
const LOGIC: E = 128;
const NULLISH: E = 256;
/// The word `async` alone.
const ASYNC: E = 512;
/// The name `eval`, with or without parentheses around it.
const EVAL: E = 1024;
/// A variable, with or without parentheses around it.
const VARIABLE: E = 2048;
/// A member with a private name, with or without parentheses around it.
const PRIVATE: E = 4096;
/// A target in parentheses.
const PARENTHESES: E = 8192;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Lexical,
    Var,
    Parameter,
    Catch,
    Function,
    BlockFunction,
}

#[derive(Clone, Copy)]
struct Declared {
    id: u32,
    kind: Kind,
    scope: u32,
    /// The declaration of the same name that this one hides.
    before: u32,
}

const NONE: u32 = u32::MAX;

/// What a function changes for the code in it.
#[derive(Clone, Copy)]
struct Context {
    strict: bool,
    function: bool,
    generator: bool,
    asynchronous: bool,
    parameters: bool,
    super_property: bool,
    super_call: bool,
    new_target: bool,
    /// In the value of a class field or in a static block, where `arguments` is an error.
    field: bool,
    static_block: bool,
    loops: u32,
    breaks: u32,
    labels: usize,
    number: u32,
    /// An `eval` that is not strict was seen here, not in a function inside: it can add variables.
    eval: bool,
    /// In a declaration after `export`, not in a function inside: what is declared is exported.
    exports: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Plain,
    Arrow,
    Method,
    Constructor,
    DerivedConstructor,
    Getter,
    Setter,
}

/// The name of a property.
#[derive(Clone, Copy)]
struct Property {
    token: Token,
    computed: bool,
}

/// A function, with places in bytes.
struct Record {
    open: usize,
    end: usize,
    flags: LateFlags,
    names: (u32, u32),
}

/// How far the lists were before something was read that may have to be read again.
struct Mark {
    records: usize,
    stack: usize,
    lists: usize,
    seen: LateFlags,
}

struct Checker<'a> {
    text: &'a [u8],
    at: usize,
    t: Token,
    context: Context,
    functions: u32,
    /// Where an arrow function may start.
    arrow_at: usize,
    // The names: an open table of numbers, and for each number the name.
    table: Vec<u32>,
    names: Vec<Name>,
    /// The numbers of the names that are one ASCII letter, by the letter.
    letters: [u32; 128],
    escaped: Vec<Box<[u8]>>,
    /// For each name its last declaration.
    last: Vec<u32>,
    /// For each name the function in which it is on `stack` already.
    used_in: Vec<u32>,
    /// The names that were used and not declared yet, those of the innermost function last.
    stack: Vec<u32>,
    /// For each open scope how long `stack` was when it was opened.
    starts_of_scopes: Vec<usize>,
    /// The names that each function takes from outside.
    lists: Vec<u32>,
    records: Vec<Record>,
    /// Which records are inside a function to which an `eval` can add variables: from and to, in order.
    evals: Vec<(usize, usize)>,
    /// What was seen in this function.
    seen: LateFlags,
    /// The number of the name `arguments`.
    arguments: u32,
    /// The number of the name of the function expression that comes next.
    own: u32,
    /// Where the token after the last `(` before a value is.
    parenthesis_at: usize,
    /// Where a statement starts that may not be a function with a label.
    statement_at: usize,
    /// The same for the arrow function that comes next.
    parenthesis_of_arrow: usize,
    declared: Vec<Declared>,
    scope: u32,
    /// In the parameters of an arrow function.
    arrow_parameters: bool,
    /// The labels one after another that were read ahead: from, to, and whether a loop follows.
    row: (usize, usize, bool),
    /// Where the declarations of the innermost class start in `private_declared`.
    private_from: usize,
    /// For each name its last declaration as a private one.
    private_last: Vec<u32>,
    /// How many steps went into searches that a script can make long.
    steps: usize,
    hoisted: Vec<u32>,
    labels: Vec<(u32, bool)>,
    /// A binding that strict mode forbids was seen in the head of this function.
    not_strict: bool,
    twice: bool,
    /// The private names of the open classes: name, halves (see `private_declare`), and the declaration of the
    /// same name in a class around it.
    private_declared: Vec<(u32, u8, u32)>,
    private_used: Vec<u32>,
    classes: u32,
    /// Where the native stack ended at the start.
    stack_start: usize,
    /// How many bytes were read a second time.
    again: usize,
    /// Whether the text is a module: `await` is no name anywhere in it, and it has no HTML comments.
    module: bool,
    /// The names that the module exports, and those that it has to declare for that.
    exported: Vec<u32>,
    exported_from_here: Vec<u32>,
}

/// Whether a name can have this letter, or start with it.
fn is_letter(c: char, first: bool) -> bool {
    if first {
        Identifier::is_identifier_start(u32::from(c))
    } else {
        Identifier::is_identifier_part(u32::from(c))
    }
}

pub(crate) fn is_part(byte: u8) -> bool {
    const PART: [bool; 256] = {
        let mut part = [false; 256];
        let mut byte = 0;
        while byte < 128 {
            part[byte] = (byte as u8).is_ascii_alphanumeric() || matches!(byte as u8, b'_' | b'$');
            byte += 1;
        }
        part
    };
    PART[byte as usize]
}

/// A name, as it is known in the table.
#[derive(Clone, Copy)]
struct Name {
    key: u64,
    /// Where it is in the text, or its number among those with an escape.
    start: u32,
    /// How many bytes it has.
    size: u32,
    escaped: bool,
    word: Word,
}

const FACTOR: u64 = 0x9E37_79B9_7F4A_7C15;

/// A number for a name. Two names of the same size with at most 8 bytes are the same if their keys are.
fn key(name: &[u8]) -> u64 {
    let half = |bytes: &[u8; 4]| u64::from(u32::from_le_bytes(*bytes));
    if let (Some(first), Some(last)) = (name.first_chunk::<8>(), name.last_chunk::<8>()) {
        let mut key = u64::from_le_bytes(*first);
        if name.len() == 8 {
            return key;
        }
        for part in name[8..].as_chunks::<8>().0 {
            key = key.wrapping_mul(FACTOR).rotate_left(29) ^ u64::from_le_bytes(*part);
        }
        key.wrapping_mul(FACTOR).rotate_left(29) ^ u64::from_le_bytes(*last)
    } else if let (Some(first), Some(last)) = (name.first_chunk::<4>(), name.last_chunk::<4>()) {
        half(first) | half(last) << 32
    } else if let (Some(first), Some(last)) = (name.first(), name.last()) {
        u64::from(*first) | u64::from(name[name.len() / 2]) << 8 | u64::from(*last) << 16
    } else {
        0
    }
}

/// Where the search for a name starts in a table of `mask + 1` places.
fn first_slot(key: u64, mask: usize) -> usize {
    // Only the highest bits of the product depend on every byte of the name.
    (key.wrapping_mul(FACTOR) >> mask.leading_zeros()) as usize
}

impl<'a> Checker<'a> {
    fn new(text: &'a [u8]) -> Self {
        let nothing = Token {
            tok: Tok::Eof,
            start: 0,
            end: 0,
            line: true,
            odd: false,
            word: Word::Plain,
            id: 0,
        };
        let context = Context {
            strict: false,
            function: false,
            generator: false,
            asynchronous: false,
            parameters: false,
            super_property: false,
            super_call: false,
            new_target: false,
            field: false,
            static_block: false,
            loops: 0,
            breaks: 0,
            labels: 0,
            number: 0,
            eval: false,
            exports: false,
        };
        Self {
            text,
            at: 0,
            t: nothing,
            context,
            functions: 0,
            arrow_at: usize::MAX,
            table: vec![NONE; 1024],
            names: Vec::new(),
            letters: [NONE; 128],
            escaped: Vec::new(),
            last: Vec::new(),
            used_in: Vec::new(),
            declared: Vec::new(),
            scope: 0,
            arrow_parameters: false,
            row: (usize::MAX, 0, false),
            private_from: 0,
            private_last: Vec::new(),
            steps: 0,
            hoisted: Vec::new(),
            labels: Vec::new(),
            not_strict: false,
            twice: false,
            private_declared: Vec::new(),
            private_used: Vec::new(),
            classes: 0,
            stack_start: stack_address(),
            again: 0,
            module: false,
            exported: Vec::new(),
            exported_from_here: Vec::new(),
            stack: Vec::new(),
            starts_of_scopes: Vec::new(),
            lists: Vec::new(),
            records: Vec::new(),
            evals: Vec::new(),
            seen: LateFlags::empty(),
            arguments: NONE,
            own: NONE,
            parenthesis_at: usize::MAX,
            statement_at: usize::MAX,
            parenthesis_of_arrow: usize::MAX,
        }
    }

    /// Whether the text is what it has to be; if not, where the error was seen.
    fn check(&mut self, goal: Goal) -> Result<(), usize> {
        match goal {
            Goal::Script { strict } => self.context.strict = strict,
            Goal::Module => {
                self.module = true;
                self.context.strict = true;
                self.context.asynchronous = true;
            }
            Goal::Body {
                generator,
                asynchronous,
            } => {
                self.enter(Role::Plain, asynchronous, generator);
                self.context.parameters = false;
            }
        }
        if !matches!(goal, Goal::Body { .. }) && self.text.starts_with(b"#!") {
            self.line_comment();
        }
        self.next();
        self.whole().ok_or(self.t.start)
    }

    fn whole(&mut self) -> R {
        self.directives(true)?;
        while self.t.tok != Tok::Eof {
            if self.module {
                self.module_item()?;
            } else {
                self.item(true)?;
            }
        }
        if self.context.function {
            self.settle_evals(0);
        }
        // Each name is exported once, and what is exported from here is declared here.
        self.exported.sort_unstable();
        let twice = self.exported.windows(2).any(|pair| pair[0] == pair[1]);
        let declared = |id: &u32| self.last[*id as usize] != NONE;
        (!twice && self.exported_from_here.iter().all(declared)).then_some(())
    }

    // The lexer.

    fn byte(&self, at: usize) -> u8 {
        self.text.get(at).copied().unwrap_or(0)
    }

    fn line_comment(&mut self) {
        while let Some(&byte) = self.text.get(self.at) {
            if matches!(byte, b'\n' | b'\r') || (byte == 0xE2 && self.separator(self.at)) {
                return;
            }
            self.at += 1;
        }
    }

    /// U+2028 or U+2029, which end a line.
    fn separator(&self, at: usize) -> bool {
        self.text[at..].starts_with(b"\xE2\x80\xA8") || self.text[at..].starts_with(b"\xE2\x80\xA9")
    }

    fn character(&self, at: usize) -> Option<char> {
        let end = (at + 4).min(self.text.len());
        self.text[at..end]
            .utf8_chunks()
            .next()?
            .valid()
            .chars()
            .next()
    }

    fn next(&mut self) {
        self.t.line = false;
        self.t.odd = false;
        loop {
            let byte = self.byte(self.at);
            match byte {
                b' ' | b'\t' | 0x0B | 0x0C => self.at += 1,
                b'\n' | b'\r' => {
                    self.at += 1;
                    self.t.line = true;
                }
                b'/' if self.byte(self.at + 1) == b'/' => self.line_comment(),
                b'/' if self.byte(self.at + 1) == b'*' => {
                    let mut at = self.at + 2;
                    loop {
                        match self.text.get(at) {
                            None => return self.bad(),
                            Some(b'*') if self.byte(at + 1) == b'/' => break,
                            Some(b'\n' | b'\r') => self.t.line = true,
                            Some(0xE2) if self.separator(at) => self.t.line = true,
                            _ => {}
                        }
                        at += 1;
                    }
                    self.at = at + 2;
                }
                b'<' if !self.module && self.text[self.at..].starts_with(b"<!--") => {
                    self.line_comment();
                }
                // Boa's parser does not take it before the first token.
                b'-' if self.t.line
                    && !self.module
                    && self.t.end != 0
                    && self.text[self.at..].starts_with(b"-->") =>
                {
                    self.line_comment();
                }
                0x80.. => match self.character(self.at) {
                    Some('\u{2028}' | '\u{2029}') => {
                        self.at += 3;
                        self.t.line = true;
                    }
                    Some(c) if c == '\u{FEFF}' || (c.is_whitespace() && c != '\u{85}') => {
                        self.at += c.len_utf8()
                    }
                    _ => break,
                },
                _ => break,
            }
        }
        self.t.start = self.at;
        let Some(&byte) = self.text.get(self.at) else {
            self.t.tok = Tok::Eof;
            self.t.end = self.at;
            return;
        };
        self.at += 1;
        let one = self.byte(self.at);
        let two = self.byte(self.at + 1);
        let (tok, more) = match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'$' | b'\\' | 0x80.. => {
                return self.name(Tok::Name);
            }
            b'#' => {
                self.t.start += 1;
                if !(is_part(one) || one == b'\\' || one >= 0x80) || one.is_ascii_digit() {
                    return self.bad();
                }
                self.at += 1;
                return self.name(Tok::Private);
            }
            b'0'..=b'9' => return self.number(),
            b'.' if one.is_ascii_digit() => return self.number(),
            b'"' | b'\'' => return self.string(byte),
            b'`' => (Tok::Tick, 0),
            b'{' => (Tok::BraceOpen, 0),
            b'}' => (Tok::BraceClose, 0),
            b'(' => (Tok::ParenOpen, 0),
            b')' => (Tok::ParenClose, 0),
            b'[' => (Tok::BracketOpen, 0),
            b']' => (Tok::BracketClose, 0),
            b'.' if one == b'.' && two == b'.' => (Tok::Dots, 2),
            b'.' => (Tok::Dot, 0),
            b';' => (Tok::Semicolon, 0),
            b',' => (Tok::Comma, 0),
            b':' => (Tok::Colon, 0),
            b'~' => (Tok::Not, 0),
            b'?' => match (one, two) {
                (b'?', b'=') => (Tok::LogicalAssign, 2),
                (b'?', _) => (Tok::Nullish, 1),
                (b'.', two) if !two.is_ascii_digit() => (Tok::OptionalDot, 1),
                _ => (Tok::Question, 0),
            },
            b'=' => match (one, two) {
                (b'=', b'=') => (Tok::Binary(6), 2),
                (b'=', _) => (Tok::Binary(6), 1),
                (b'>', _) => (Tok::Arrow, 1),
                _ => (Tok::Assign, 0),
            },
            b'!' => match (one, two) {
                (b'=', b'=') => (Tok::Binary(6), 2),
                (b'=', _) => (Tok::Binary(6), 1),
                _ => (Tok::Not, 0),
            },
            b'+' | b'-' if one == byte => (Tok::Step, 1),
            b'+' | b'-' if one == b'=' => (Tok::OperatorAssign, 1),
            b'+' | b'-' => (Tok::PlusMinus, 0),
            b'*' => match (one, two) {
                (b'*', b'=') => (Tok::OperatorAssign, 2),
                (b'*', _) => (Tok::Power, 1),
                (b'=', _) => (Tok::OperatorAssign, 1),
                _ => (Tok::Star, 0),
            },
            b'/' if one == b'=' => (Tok::SlashAssign, 1),
            b'/' => (Tok::Slash, 0),
            b'%' | b'^' if one == b'=' => (Tok::OperatorAssign, 1),
            b'%' => (Tok::Binary(10), 0),
            b'^' => (Tok::Binary(4), 0),
            b'&' | b'|' => match (one == byte, two) {
                (true, b'=') => (Tok::LogicalAssign, 2),
                (true, _) => (Tok::Binary(if byte == b'&' { 2 } else { 1 }), 1),
                _ if one == b'=' => (Tok::OperatorAssign, 1),
                _ => (Tok::Binary(if byte == b'&' { 5 } else { 3 }), 0),
            },
            b'<' => match (one, two) {
                (b'<', b'=') => (Tok::OperatorAssign, 2),
                (b'<', _) => (Tok::Binary(8), 1),
                (b'=', _) => (Tok::Binary(7), 1),
                _ => (Tok::Binary(7), 0),
            },
            b'>' => {
                let signs = 1 + usize::from(one == b'>') + usize::from(one == b'>' && two == b'>');
                let equal = self.byte(self.at + signs - 1) == b'=';
                match (signs, equal) {
                    (1, equal) => (Tok::Binary(7), usize::from(equal)),
                    (_, true) => (Tok::OperatorAssign, signs),
                    (_, false) => (Tok::Binary(8), signs - 1),
                }
            }
            _ => (Tok::Bad, 0),
        };
        self.at += more;
        self.t.tok = tok;
        self.t.end = self.at;
    }

    fn bad(&mut self) {
        self.t.tok = Tok::Bad;
        self.t.start = self.at;
        self.t.end = self.at;
    }

    fn name(&mut self, tok: Tok) {
        let start = self.t.start;
        // Nearly half of the names of a minified script are one letter long. From its second use on, such a
        // name is found here.
        let (letter, after) = (self.byte(start), self.byte(start + 1));
        if is_part(letter) && after < 0x80 && after != b'\\' && !is_part(after) {
            let id = self.letters[usize::from(letter)];
            if id != NONE {
                self.at = start + 1;
                self.t.end = start + 1;
                self.t.tok = tok;
                self.t.id = id;
                // No word of the grammar is that short.
                self.t.word = Word::Plain;
                return;
            }
        }
        let mut at = start;
        loop {
            while self.text.get(at).is_some_and(|&byte| is_part(byte)) {
                at += 1;
            }
            match self.byte(at) {
                b'\\' => return self.escaped_name(tok),
                0..0x80 => break,
                _ => {}
            }
            let Some(c) = self.character(at) else {
                self.at = at;
                return self.bad();
            };
            if c.is_whitespace() || matches!(c, '\u{FEFF}' | '\u{2028}' | '\u{2029}') {
                break;
            }
            if !is_letter(c, at == start) {
                self.at = at;
                return self.bad();
            }
            at += c.len_utf8();
        }
        self.at = at;
        if at == start {
            return self.bad();
        }
        self.t.end = at;
        self.t.tok = tok;
        let key = key(&self.text[start..at]);
        self.t.id = self.intern(key, start as u32, (at - start) as u32, false);
        self.t.word = self.names[self.t.id as usize].word;
        if at == start + 1 {
            self.letters[usize::from(letter)] = self.t.id;
        }
        if self.t.word == Word::Arguments {
            self.arguments = self.t.id;
        }
        self.many_steps();
    }

    /// Whoever knows how the key is made can write names that all fall on one place of the table, and each is then
    /// held against all the others. No other script comes near this limit.
    fn few_steps(&self) -> R {
        (self.steps <= self.text.len() * 2 + 1000).then_some(())
    }

    /// The lexer gives no token then, so that the script is refused.
    fn many_steps(&mut self) {
        if self.few_steps().is_none() {
            self.bad();
        }
    }

    fn name_text(&self, name: &Name) -> &[u8] {
        if name.escaped {
            &self.escaped[name.start as usize]
        } else {
            &self.text[name.start as usize..(name.start + name.size) as usize]
        }
    }

    /// The number of a name.
    fn intern(&mut self, key: u64, start: u32, size: u32, escaped: bool) -> u32 {
        let mut new = Name {
            key,
            start,
            size,
            escaped,
            word: Word::Plain,
        };
        let mask = self.table.len() - 1;
        let mut slot = first_slot(key, mask);
        while self.table[slot] != NONE {
            let id = self.table[slot];
            let known = &self.names[id as usize];
            if known.key == key
                && known.size == size
                && (size <= 8 || self.name_text(known) == self.name_text(&new))
            {
                return id;
            }
            slot = (slot + 1) & mask;
            self.steps += 1;
        }
        // One with an escape is never a word of the grammar: `escaped_name` refuses those.
        new.word = word(self.name_text(&new));
        let id = self.names.len() as u32;
        self.table[slot] = id;
        self.names.push(new);
        self.last.push(NONE);
        self.used_in.push(NONE);
        self.private_last.push(NONE);
        if self.names.len() * 2 > self.table.len() {
            let mask = self.table.len() * 2 - 1;
            self.table = vec![NONE; mask + 1];
            for (id, name) in self.names.iter().enumerate() {
                let mut slot = first_slot(name.key, mask);
                while self.table[slot] != NONE {
                    slot = (slot + 1) & mask;
                }
                self.table[slot] = id as u32;
            }
        }
        id
    }

    fn escaped_name(&mut self, tok: Tok) {
        let mut plain = Vec::new();
        let mut at = self.t.start;
        while let Some(c) = self.character(at) {
            let c = if c == '\\' {
                self.at = at + 1;
                let Some(c) = self.unicode_escape().and_then(char::from_u32) else {
                    return self.bad();
                };
                if !is_letter(c, plain.is_empty()) {
                    return self.bad();
                }
                at = self.at;
                c
            } else if is_letter(c, plain.is_empty()) {
                at += c.len_utf8();
                c
            } else {
                break;
            };
            plain.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        }
        self.at = at;
        // A word of the grammar with an escape in it is a name in some places and an error in others, and
        // Boa's parser has its own view of some. Nobody writes one.
        if word(&plain) != Word::Plain {
            return self.bad();
        }
        self.t.end = at;
        self.t.tok = tok;
        self.t.word = Word::Plain;
        let (key, size) = (key(&plain), plain.len() as u32);
        self.escaped.push(plain.into());
        self.t.id = self.intern(key, self.escaped.len() as u32 - 1, size, true);
        self.many_steps();
    }

    /// `u0041` or `u{41}`, after the backslash.
    fn unicode_escape(&mut self) -> Option<u32> {
        if self.byte(self.at) != b'u' {
            return None;
        }
        self.at += 1;
        let mut value = 0;
        if self.byte(self.at) == b'{' {
            self.at += 1;
            let start = self.at;
            while self.byte(self.at) != b'}' {
                value = value * 16 + char::from(self.byte(self.at)).to_digit(16)?;
                if value > 0x10_FFFF {
                    return None;
                }
                self.at += 1;
            }
            self.at += 1;
            return (self.at > start + 1).then_some(value);
        }
        for _ in 0..4 {
            value = value * 16 + char::from(self.byte(self.at)).to_digit(16)?;
            self.at += 1;
        }
        Some(value)
    }

    fn digits(&mut self, allowed: impl Fn(u8) -> bool) -> bool {
        let start = self.at;
        loop {
            let byte = self.byte(self.at);
            if byte == b'_' {
                // Only between two digits.
                if self.at == start
                    || self.byte(self.at - 1) == b'_'
                    || !allowed(self.byte(self.at + 1))
                {
                    return false;
                }
            } else if !allowed(byte) {
                return self.at > start;
            }
            self.at += 1;
        }
    }

    fn number(&mut self) {
        let start = self.t.start;
        self.at = start;
        let first = self.byte(start);
        let mut good = true;
        match (first, self.byte(start + 1)) {
            (b'0', kind @ (b'x' | b'X' | b'o' | b'O' | b'b' | b'B')) => {
                self.at += 2;
                good = match kind {
                    b'x' | b'X' => self.digits(|byte| byte.is_ascii_hexdigit()),
                    b'o' | b'O' => self.digits(|byte| matches!(byte, b'0'..=b'7')),
                    _ => self.digits(|byte| matches!(byte, b'0' | b'1')),
                };
                self.at += usize::from(self.byte(self.at) == b'n');
            }
            (b'0', b'0'..=b'9') => {
                self.t.odd = true;
                let mut octal = true;
                while self.byte(self.at).is_ascii_digit() {
                    octal &= self.byte(self.at) < b'8';
                    self.at += 1;
                }
                if !octal {
                    self.fraction(&mut good);
                }
            }
            _ => {
                if first != b'.' {
                    good = self.digits(|byte| byte.is_ascii_digit());
                    good &= !(first == b'0' && self.byte(start + 1) == b'_');
                }
                if first != b'.' && self.byte(self.at) == b'n' {
                    self.at += 1;
                } else {
                    self.fraction(&mut good);
                }
            }
        }
        let after = self.byte(self.at);
        if !good || is_part(after) || after == b'\\' {
            return self.bad();
        }
        self.t.tok = Tok::Number;
        self.t.end = self.at;
    }

    fn fraction(&mut self, good: &mut bool) {
        if self.byte(self.at) == b'.' {
            self.at += 1;
            if self.byte(self.at).is_ascii_digit() {
                *good &= self.digits(|byte| byte.is_ascii_digit());
            }
        }
        if matches!(self.byte(self.at), b'e' | b'E') {
            self.at += 1;
            self.at += usize::from(matches!(self.byte(self.at), b'+' | b'-'));
            *good &= self.digits(|byte| byte.is_ascii_digit());
        }
    }

    fn string(&mut self, quote: u8) {
        loop {
            match self.text.get(self.at) {
                None | Some(b'\n' | b'\r') => return self.bad(),
                Some(b'\\') => {
                    self.at += 1;
                    match self.escape() {
                        Some(octal) => self.t.odd |= octal,
                        None => return self.bad(),
                    }
                }
                Some(&byte) => {
                    self.at += 1;
                    if byte == quote {
                        break;
                    }
                }
            }
        }
        self.t.tok = Tok::Text;
        self.t.end = self.at;
    }

    /// Whether the value of this string is `known`, which has only letters of ASCII. An octal escape counts as
    /// the letter that is wanted: such a string is not worth more.
    fn is_text(&mut self, string: Token, known: &[u8]) -> bool {
        let raw = &self.text[string.start + 1..string.end - 1];
        if !raw.contains(&b'\\') {
            return raw == known;
        }
        let at = std::mem::replace(&mut self.at, string.start + 1);
        let mut known = known.iter();
        let same = loop {
            if self.at == string.end - 1 {
                break known.next().is_none();
            }
            let mut value = u32::from(self.byte(self.at));
            self.at += 1;
            if value == u32::from(b'\\') {
                let kind = self.byte(self.at);
                match kind {
                    b'u' => value = self.unicode_escape().unwrap_or(0),
                    b'x' => {
                        let digit = |at| char::from(self.byte(at)).to_digit(16).unwrap_or(0);
                        value = digit(self.at + 1) * 16 + digit(self.at + 2);
                        self.at += 3;
                    }
                    b'0'..=b'9' => break true,
                    // A line that goes on in the next one.
                    b'\n' | b'\r' => {
                        self.at +=
                            1 + usize::from(kind == b'\r' && self.byte(self.at + 1) == b'\n');
                        continue;
                    }
                    0xE2 if self.separator(self.at) => {
                        self.at += 3;
                        continue;
                    }
                    b'b' | b'f' | b'n' | b'r' | b't' | b'v' => break false,
                    _ => {
                        value = u32::from(kind);
                        self.at += 1;
                    }
                }
            }
            if known
                .next()
                .is_none_or(|letter| u32::from(*letter) != value)
            {
                break false;
            }
        };
        self.at = at;
        same
    }

    /// After a backslash in a string or a template. Gives whether strict mode forbids it.
    fn escape(&mut self) -> Option<bool> {
        match self.byte(self.at) {
            b'u' => {
                self.unicode_escape()?;
                return Some(false);
            }
            b'x' => {
                if !self.byte(self.at + 1).is_ascii_hexdigit()
                    || !self.byte(self.at + 2).is_ascii_hexdigit()
                {
                    return None;
                }
                self.at += 3;
                return Some(false);
            }
            b'0' if !self.byte(self.at + 1).is_ascii_digit() => {}
            b'0'..=b'9' => {
                self.at += 1;
                return Some(true);
            }
            b'\r' if self.byte(self.at + 1) == b'\n' => self.at += 1,
            _ => {}
        }
        if self.at >= self.text.len() {
            return None;
        }
        self.at += 1;
        Some(false)
    }

    /// The token before was the `` ` ``. Ends on the token after the template.
    fn template(&mut self, tagged: bool) -> R {
        loop {
            match *self.text.get(self.at)? {
                b'`' => {
                    self.at += 1;
                    self.next();
                    return Some(());
                }
                b'\\' => {
                    self.at += 1;
                    let start = self.at;
                    let forbidden = self.escape().unwrap_or(true);
                    if forbidden {
                        if !tagged {
                            return None;
                        }
                        self.at = start + 1;
                    }
                }
                b'$' if self.byte(self.at + 1) == b'{' => {
                    self.at += 2;
                    self.next();
                    self.expression(false)?;
                    if self.t.tok != Tok::BraceClose {
                        return None;
                    }
                }
                _ => self.at += 1,
            }
        }
    }

    /// The token is `/` or `/=`, where a value has to stand.
    fn regexp(&mut self) -> R {
        self.at = self.t.start + 1;
        let mut class = false;
        loop {
            match *self.text.get(self.at)? {
                b'\n' | b'\r' => return None,
                0xE2 if self.separator(self.at) => return None,
                b'\\' => {
                    self.at += 1;
                    if matches!(self.byte(self.at), b'\n' | b'\r') || self.separator(self.at) {
                        return None;
                    }
                }
                b'[' => class = true,
                b']' => class = false,
                b'/' if !class => break,
                _ => {}
            }
            self.at += 1;
        }
        let pattern = (self.t.start + 1, self.at);
        self.at += 1;
        let mut flags = 0_u32;
        while is_part(self.byte(self.at)) {
            let byte = self.byte(self.at);
            let flag = b"dgimsuvy".iter().position(|known| *known == byte)?;
            if flags & (1 << flag) != 0 {
                return None;
            }
            flags |= 1 << flag;
            self.at += 1;
        }
        // Not `u` and `v` together.
        if flags & 0b110_0000 == 0b110_0000 || self.byte(self.at) == b'\\' {
            return None;
        }
        // The same test as in the lexer: a wrong pattern is an early error.
        let pattern_text = std::str::from_utf8(&self.text[pattern.0..pattern.1]).ok()?;
        let flags: RegExpFlags = std::str::from_utf8(&self.text[pattern.1 + 1..self.at])
            .ok()?
            .parse()
            .ok()?;
        let pattern: Vec<u32> = pattern_text.chars().map(u32::from).collect();
        let parse_flags = flags.for_check();
        crate::lexer::regex_stack::with_stack_for(&pattern, || {
            regress::backends::try_parse(pattern.iter().copied(), parse_flags)
                .map(drop)
                .ok()
        })
        .ok()??;
        self.next();
        Some(())
    }

    // Small help for the parser.

    /// Every part of the grammar that can hold itself comes through here.
    #[inline(always)]
    fn level(&self) -> R {
        // The caller may be deep in a recursion of its own, with less than `STACK` left.
        let room = boa_ast::stack::remaining().is_none_or(|left| left >= STACK_LEFT);
        (room && self.stack_start.abs_diff(stack_address()) < STACK).then_some(())
    }

    /// Goes back to read again what may be the parameters of an arrow function. Each level of such
    /// functions in the parameters of others doubles the work, so there is a limit for the whole script.
    fn read_again(&mut self, (t, at): (Token, usize), mark: &Mark) -> R {
        self.again += self.at.saturating_sub(at);
        if self.again > self.text.len() + 1000 {
            return None;
        }
        (self.t, self.at) = (t, at);
        self.back_to(mark);
        Some(())
    }

    fn eat(&mut self, tok: Tok) -> bool {
        let found = self.t.tok == tok;
        if found {
            self.next();
        }
        found
    }

    fn expect(&mut self, tok: Tok) -> R {
        self.eat(tok).then_some(())
    }

    fn is(&self, word: Word) -> bool {
        self.t.tok == Tok::Name && self.t.word == word
    }

    fn eat_word(&mut self, word: Word) -> bool {
        let found = self.is(word);
        if found {
            self.next();
        }
        found
    }

    fn peek(&mut self) -> Token {
        let (t, at) = (self.t, self.at);
        self.next();
        let found = self.t;
        (self.t, self.at) = (t, at);
        found
    }

    fn semicolon(&mut self) -> R {
        (self.eat(Tok::Semicolon)
            || self.t.line
            || matches!(self.t.tok, Tok::BraceClose | Tok::Eof))
        .then_some(())
    }

    /// Whether the token is a name that can stand for a variable here.
    fn is_identifier(&self) -> bool {
        self.t.tok == Tok::Name
            && match self.t.word {
                word if word <= Word::With => false,
                Word::Yield => !self.context.strict && !self.context.generator,
                Word::Reserved | Word::Let | Word::Static => !self.context.strict,
                // In the value of a class field it is a name, and Boa's parser refuses it in some functions.
                Word::Await => {
                    !self.module
                        && !self.context.asynchronous
                        && !self.context.static_block
                        && !self.context.field
                }
                // Boa's parser reads it as the start of a declaration in most places.
                Word::Using => false,
                Word::Arguments => !self.context.field,
                _ => true,
            }
    }

    fn used(&mut self, id: u32) {
        let used = &mut self.used_in[id as usize];
        if *used != self.context.number {
            *used = self.context.number;
            self.stack.push(id);
        }
    }

    fn mark(&self) -> Mark {
        Mark {
            records: self.records.len(),
            stack: self.stack.len(),
            lists: self.lists.len(),
            seen: self.seen,
        }
    }

    /// Forgets what was seen since the mark: it is read again.
    fn back_to(&mut self, mark: &Mark) {
        self.records.truncate(mark.records);
        self.forget_evals(mark.records);
        self.lists.truncate(mark.lists);
        self.seen = mark.seen;
        for id in self.stack.drain(mark.stack..) {
            self.used_in[id as usize] = NONE;
        }
    }

    /// Takes the names from `stack` that `declared` says yes to.
    fn drop_names(&mut self, from: usize, declared: impl Fn(&Self, u32) -> bool) {
        let mut kept = from;
        for at in from..self.stack.len() {
            let id = self.stack[at];
            if declared(self, id) {
                self.used_in[id as usize] = NONE;
            } else {
                self.stack[kept] = id;
                kept += 1;
            }
        }
        self.stack.truncate(kept);
    }

    /// After the parameters. A name that is used in them and is none of them is from outside, even if
    /// the body declares it too. Gives how many names are settled by that.
    fn settle_parameters(&mut self, from: usize) -> usize {
        let start = self.starts_of_scopes.last().copied().unwrap_or(0);
        self.drop_names(start, |this, id| {
            let last = this.last[id as usize];
            last != NONE && last as usize >= from
        });
        // They may be used again in the body, and mean something else there.
        for at in start..self.stack.len() {
            self.used_in[self.stack[at] as usize] = NONE;
        }
        self.stack.len()
    }

    /// At the end of a function, before its scope is closed.
    fn finish_function(&mut self, from: usize, settled: usize, arrow: bool, own: u32) {
        self.drop_names(settled, |this, id| {
            let last = this.last[id as usize];
            last != NONE && last as usize >= from
        });
        let start = self.starts_of_scopes.last().copied().unwrap_or(0);
        let arguments = if arrow { NONE } else { self.arguments };
        // Each name once. `used_in` holds no number of a function that is this large.
        const HERE: u32 = NONE - 1;
        self.drop_names(start, |_, id| id == own || id == arguments);
        let mut kept = start;
        for at in start..self.stack.len() {
            let id = self.stack[at];
            if self.used_in[id as usize] != HERE {
                self.used_in[id as usize] = HERE;
                self.stack[kept] = id;
                kept += 1;
            }
        }
        self.stack.truncate(kept);
        for at in start..kept {
            self.used_in[self.stack[at] as usize] = NONE;
        }
    }

    /// Writes the names that are left on `stack` to the entry of the function. A name is in the list of
    /// every function between its use and its declaration, so there is a limit for the whole script.
    fn list_names(&mut self, record: usize, start: usize) -> R {
        let first = self.lists.len() as u32;
        self.lists.extend_from_slice(&self.stack[start..]);
        self.records[record].names = (first, self.lists.len() as u32 - first);
        (self.lists.len() <= self.text.len() * 2 + 1000).then_some(())
    }

    fn direct_eval(&mut self) {
        self.seen |= LateFlags::EVAL;
        // In strict code the variables of the text are its own.
        self.context.eval |= !self.context.strict;
    }

    fn forget_evals(&mut self, record: usize) {
        while self.evals.pop_if(|(from, _)| *from >= record).is_some() {}
    }

    /// At the end of a function whose first record, or that of a function inside, is `from`. What a name
    /// means in the functions inside depends on whether an `eval` in this one ran before they were parsed.
    /// So they do not wait.
    fn settle_evals(&mut self, from: usize) {
        if self.context.eval && from < self.records.len() {
            self.forget_evals(from);
            self.evals.push((from, self.records.len()));
        }
    }

    /// What was seen in a function counts for the function around it, as far as it means the same there.
    fn seen_inside(&mut self, outer: LateFlags, arrow: bool) {
        let shared = if arrow {
            LateFlags::all() - LateFlags::STRICT
        } else {
            LateFlags::EVAL
        };
        self.seen = outer | (self.seen & shared);
    }

    fn on_the_spot(&mut self, record: Option<usize>) {
        if let Some(record) = record {
            self.records[record].flags |= LateFlags::ON_THE_SPOT;
        }
    }

    /// The functions for the parser, with places in UTF-16 code units.
    fn table(&self, text: &str, ascii: bool, least: u32) -> FunctionTable {
        // The names that functions take from outside, numbered in the order in which they come.
        let mut numbers = vec![NONE; self.names.len()];
        let mut names = Vec::new();
        let mut uses = Vec::new();
        let mut functions = Vec::with_capacity(self.records.len());
        // The places of the bodies in the order of the text, because each step goes on from the last one.
        let mut place = (0, 0);
        let mut ends: Vec<(usize, usize)> = Vec::new();
        let mut unit = |byte: usize| {
            if ascii {
                return byte as u32;
            }
            place.1 += text[place.0..byte].encode_utf16().count();
            place.0 = byte;
            place.1 as u32
        };
        let mut evals = self.evals.iter().peekable();
        for (index, record) in self.records.iter().enumerate() {
            while evals.next_if(|(_, to)| *to <= index).is_some() {}
            let mut flags = record.flags;
            if evals.peek().is_some_and(|(from, _)| *from <= index) {
                flags |= LateFlags::EVAL;
            }
            while let Some((end, index)) = ends.pop_if(|(end, _)| *end <= record.open) {
                let end = unit(end);
                let function: &mut CheckedFunction = &mut functions[index];
                function.end = end;
            }
            let open = unit(record.open);
            if (record.end - record.open) < least as usize {
                continue;
            }
            let first = uses.len() as u32;
            let (from, count) = record.names;
            for id in &self.lists[from as usize..(from + count) as usize] {
                let number = &mut numbers[*id as usize];
                if *number == NONE {
                    *number = names.len() as u32;
                    let name = self.name_text(&self.names[*id as usize]);
                    names.push(JsString::from(&*String::from_utf8_lossy(name)));
                }
                uses.push(*number);
            }
            ends.push((record.end, functions.len()));
            functions.push(CheckedFunction {
                open,
                end: 0,
                flags,
                names: (first, count),
            });
        }
        while let Some((end, index)) = ends.pop() {
            functions[index].end = unit(end);
        }
        FunctionTable::new(
            functions.into_boxed_slice(),
            uses.into_boxed_slice(),
            names.into_boxed_slice(),
        )
    }

    // Scopes.

    fn open(&mut self) -> usize {
        self.scope += 1;
        self.starts_of_scopes.push(self.stack.len());
        self.declared.len()
    }

    fn declare(&mut self, id: u32, kind: Kind) -> R {
        if self.context.exports {
            self.exported.push(id);
        }
        let before = self.last[id as usize];
        if before != NONE {
            let old = self.declared[before as usize];
            if old.scope == self.scope {
                let clash = match kind {
                    Kind::Lexical => true,
                    // In a static block Boa's parser takes a function for a lexical name.
                    Kind::Var => {
                        matches!(old.kind, Kind::Lexical | Kind::BlockFunction)
                            || (self.context.static_block && old.kind == Kind::Function)
                    }
                    Kind::Function => old.kind == Kind::Lexical || self.context.static_block,
                    Kind::BlockFunction => old.kind != Kind::BlockFunction || self.context.strict,
                    Kind::Parameter | Kind::Catch => {
                        self.twice = true;
                        kind == Kind::Catch
                    }
                };
                if clash {
                    return None;
                }
                if old.kind == kind {
                    return Some(());
                }
            }
        }
        self.last[id as usize] = self.declared.len() as u32;
        self.declared.push(Declared {
            id,
            kind,
            scope: self.scope,
            before,
        });
        Some(())
    }

    /// Ends a scope. The `var`s of a block belong to the scope around it too.
    fn close(&mut self, from: usize, block: bool) -> R {
        let start = self.starts_of_scopes.pop().unwrap_or(0);
        if block && self.declared.len() > from {
            // A `var` belongs to the function, so its name stays on the stack.
            self.drop_names(start, |this, id| {
                let last = this.last[id as usize];
                last != NONE
                    && last as usize >= from
                    && this.declared[last as usize].kind != Kind::Var
            });
        }
        self.hoisted.clear();
        while self.declared.len() > from {
            let Some(old) = self.declared.pop() else {
                break;
            };
            self.last[old.id as usize] = old.before;
            if block && old.kind == Kind::Var {
                self.hoisted.push(old.id);
            }
        }
        self.scope -= 1;
        while let Some(id) = self.hoisted.pop() {
            self.declare(id, Kind::Var)?;
        }
        Some(())
    }

    /// A name that is declared here.
    fn binding_name(&mut self, kind: Kind) -> R {
        if !self.is_identifier() || (kind == Kind::Lexical && self.t.word == Word::Let) {
            return None;
        }
        self.bound(self.t.word)?;
        self.declare(self.t.id, kind)?;
        self.next();
        Some(())
    }

    /// What strict mode has against binding this word.
    fn bound(&mut self, word: Word) -> R {
        if (Word::Reserved..=Word::Arguments).contains(&word) {
            if self.context.strict {
                return None;
            }
            self.not_strict = true;
        }
        Some(())
    }

    fn binding(&mut self, kind: Kind) -> R {
        self.level()?;
        match self.t.tok {
            Tok::BracketOpen => {
                self.next();
                while self.t.tok != Tok::BracketClose {
                    if self.eat(Tok::Comma) {
                        continue;
                    }
                    if self.eat(Tok::Dots) {
                        self.binding(kind)?;
                        break;
                    }
                    self.binding_with_default(kind)?;
                    if self.t.tok != Tok::BracketClose {
                        self.expect(Tok::Comma)?;
                    }
                }
                self.expect(Tok::BracketClose)
            }
            Tok::BraceOpen => {
                self.next();
                while self.t.tok != Tok::BraceClose {
                    if self.eat(Tok::Dots) {
                        self.binding_name(kind)?;
                        break;
                    }
                    if self.t.tok == Tok::Name && self.peek().tok != Tok::Colon {
                        self.binding_name(kind)?;
                        if self.eat(Tok::Assign) {
                            self.value(false)?;
                        }
                    } else {
                        let name = self.property_name(false)?;
                        self.expect(Tok::Colon)?;
                        // The same rule as for an object that becomes a pattern (`object_member`).
                        let plain = !name.computed && name.token.tok != Tok::Number;
                        let simple = self.t.tok == Tok::Name;
                        self.binding(kind)?;
                        if self.arrow_parameters && !plain && (!simple || self.t.tok == Tok::Assign)
                        {
                            return None;
                        }
                        if self.eat(Tok::Assign) {
                            self.value(false)?;
                        }
                    }
                    if self.t.tok != Tok::BraceClose {
                        self.expect(Tok::Comma)?;
                    }
                }
                self.expect(Tok::BraceClose)
            }
            _ => self.binding_name(kind),
        }
    }

    fn binding_with_default(&mut self, kind: Kind) -> R {
        self.binding(kind)?;
        if self.eat(Tok::Assign) {
            self.value(false)?;
        }
        Some(())
    }

    // Statements.

    /// The strings at the start of a script or a function. Gives whether one of them is `use strict`.
    fn directives(&mut self, simple: bool) -> R {
        let mut odd = false;
        while self.t.tok == Tok::Text {
            let token = self.t;
            let next = self.peek();
            if !(matches!(next.tok, Tok::Semicolon | Tok::BraceClose | Tok::Eof)
                || (next.line
                    && !matches!(
                        next.tok,
                        Tok::Dot
                            | Tok::OptionalDot
                            | Tok::ParenOpen
                            | Tok::BracketOpen
                            | Tok::Tick
                            | Tok::Comma
                            | Tok::Question
                            | Tok::Assign
                            | Tok::PlusMinus
                            | Tok::Star
                            | Tok::Slash
                            | Tok::SlashAssign
                            | Tok::Power
                            | Tok::Nullish
                            | Tok::Binary(_)
                            | Tok::OperatorAssign
                            | Tok::LogicalAssign
                    )
                    && !(next.tok == Tok::Name
                        && matches!(next.word, Word::In | Word::Instanceof))))
            {
                break;
            }
            odd |= token.odd;
            if &self.text[token.start + 1..token.end - 1] == b"use strict" {
                if !simple {
                    return None;
                }
                self.context.strict = true;
                self.seen |= LateFlags::STRICT;
            }
            if odd && self.context.strict {
                return None;
            }
            self.next();
            self.semicolon()?;
        }
        Some(())
    }

    /// A statement or a declaration. `top`: of a script or a function, not of a block.
    fn item(&mut self, top: bool) -> R {
        self.level()?;
        if self.t.tok == Tok::Name {
            let word = self.t.word;
            match word {
                Word::Function => return self.function_declaration(top),
                Word::Class => {
                    self.next();
                    return self.class(true);
                }
                Word::Const => {
                    self.next();
                    self.declarations(Kind::Lexical, true, false)?;
                    return self.semicolon();
                }
                Word::Let if self.let_declares() => {
                    self.next();
                    self.declarations(Kind::Lexical, false, false)?;
                    return self.semicolon();
                }
                Word::Async => {
                    let next = self.peek();
                    if next.tok == Tok::Name && next.word == Word::Function && !next.line {
                        return self.function_declaration(top);
                    }
                }
                _ => {}
            }
        }
        self.statement()
    }

    /// A statement, a declaration, an `import` or an `export` of a module.
    fn module_item(&mut self) -> R {
        if self.is(Word::Import) && !matches!(self.peek().tok, Tok::ParenOpen | Tok::Dot) {
            self.next();
            return self.import_declaration();
        }
        if self.eat_word(Word::Export) {
            return self.export_declaration();
        }
        // A function of a module is declared as one of a block is: once, and not beside a `var`.
        self.item(false)
    }

    /// Whether the token is this name, which is no word of the grammar elsewhere.
    fn is_plain(&self, name: &[u8]) -> bool {
        self.t.tok == Tok::Name && &self.text[self.t.start..self.t.end] == name
    }

    fn expect_plain(&mut self, name: &[u8]) -> R {
        let found = self.is_plain(name);
        if found {
            self.next();
        }
        found.then_some(())
    }

    /// After the word `import`.
    fn import_declaration(&mut self) -> R {
        if self.t.tok == Tok::Text {
            return self.requested_module();
        }
        let mut more = true;
        if self.t.tok == Tok::Name {
            self.binding_name(Kind::Lexical)?;
            more = self.eat(Tok::Comma);
        }
        if more {
            if self.eat(Tok::Star) {
                self.expect_plain(b"as")?;
                self.binding_name(Kind::Lexical)?;
            } else {
                self.expect(Tok::BraceOpen)?;
                while self.t.tok != Tok::BraceClose {
                    self.import_specifier()?;
                    if self.t.tok != Tok::BraceClose {
                        self.expect(Tok::Comma)?;
                    }
                }
                self.next();
            }
        }
        self.expect_plain(b"from")?;
        self.requested_module()
    }

    /// `a` or `a as b`. A string for the name is right, and left to the parser.
    fn import_specifier(&mut self) -> R {
        if self.t.tok != Tok::Name || self.peek().tok != Tok::Name {
            return self.binding_name(Kind::Lexical);
        }
        self.next();
        self.expect_plain(b"as")?;
        self.binding_name(Kind::Lexical)
    }

    /// A string of an `import` or an `export`. A module is strict, so it has no octal escape.
    fn module_text(&mut self) -> R {
        if self.t.odd {
            return None;
        }
        self.expect(Tok::Text)
    }

    /// The text after `from`, with what may follow it. More than one attribute is left to the parser.
    fn requested_module(&mut self) -> R {
        self.module_text()?;
        if self.eat_word(Word::With) {
            self.expect(Tok::BraceOpen)?;
            if self.t.tok != Tok::BraceClose {
                if !matches!(self.t.tok, Tok::Name | Tok::Text) || self.t.odd {
                    return None;
                }
                self.next();
                self.expect(Tok::Colon)?;
                self.module_text()?;
                self.eat(Tok::Comma);
            }
            self.expect(Tok::BraceClose)?;
        }
        self.semicolon()
    }

    /// After the word `export`. A string for a name is right, and left to the parser.
    fn export_declaration(&mut self) -> R {
        if self.eat(Tok::Star) {
            if self.is_plain(b"as") {
                self.next();
                if self.t.tok != Tok::Name {
                    return None;
                }
                self.exported.push(self.t.id);
                self.next();
            }
            self.expect_plain(b"from")?;
            return self.requested_module();
        }
        if self.eat(Tok::BraceOpen) {
            return self.export_list();
        }
        if self.is(Word::Default) {
            self.exported.push(self.t.id);
            self.next();
            return self.export_default();
        }
        let declares = match self.t.word {
            _ if self.t.tok != Tok::Name => false,
            Word::Var | Word::Const | Word::Class | Word::Function => true,
            Word::Let => self.let_declares(),
            Word::Async => self.is_async_function(),
            _ => false,
        };
        if !declares {
            return None;
        }
        self.context.exports = true;
        self.item(false)?;
        self.context.exports = false;
        Some(())
    }

    /// `a, b as c}` and what follows.
    fn export_list(&mut self) -> R {
        let from_here = self.exported_from_here.len();
        let mut all_names = true;
        while self.t.tok != Tok::BraceClose {
            if self.t.tok != Tok::Name {
                return None;
            }
            // Whether it can be the name of a variable matters if no `from` follows.
            all_names &= self.is_identifier() && self.t.word != Word::Let;
            let mut exported = self.t.id;
            self.exported_from_here.push(exported);
            self.next();
            if self.is_plain(b"as") {
                self.next();
                if self.t.tok != Tok::Name {
                    return None;
                }
                exported = self.t.id;
                self.next();
            }
            self.exported.push(exported);
            if self.t.tok != Tok::BraceClose {
                self.expect(Tok::Comma)?;
            }
        }
        self.next();
        if self.is_plain(b"from") {
            self.exported_from_here.truncate(from_here);
            self.next();
            return self.requested_module();
        }
        if !all_names {
            return None;
        }
        self.semicolon()
    }

    fn is_async_function(&mut self) -> bool {
        self.is(Word::Async) && {
            let next = self.peek();
            next.tok == Tok::Name && next.word == Word::Function && !next.line
        }
    }

    /// After `export default`.
    fn export_default(&mut self) -> R {
        if self.is(Word::Function) || self.is_async_function() {
            let asynchronous = self.eat_word(Word::Async);
            self.next();
            let generator = self.eat(Tok::Star);
            let mut name = None;
            if self.t.tok == Tok::Name {
                if !self.is_identifier() {
                    return None;
                }
                self.declare(self.t.id, Kind::Lexical)?;
                name = Some(self.t.word);
                self.next();
            }
            self.function(Role::Plain, asynchronous, generator, name)?;
            return Some(());
        }
        if self.eat_word(Word::Class) {
            let named = self.t.tok == Tok::Name && !self.is(Word::Extends);
            return self.class(named);
        }
        self.value(false)?;
        self.semicolon()
    }

    fn let_declares(&mut self) -> bool {
        let next = self.peek();
        match next.tok {
            Tok::BracketOpen | Tok::BraceOpen => true,
            Tok::Name => !matches!(next.word, Word::In | Word::Instanceof),
            _ => false,
        }
    }

    fn function_declaration(&mut self, top: bool) -> R {
        let asynchronous = self.eat_word(Word::Async);
        self.next();
        let generator = self.eat(Tok::Star);
        if !self.is_identifier() {
            return None;
        }
        let name = self.t;
        let kind = if top {
            Kind::Function
        } else if asynchronous || generator {
            Kind::Lexical
        } else {
            Kind::BlockFunction
        };
        self.declare(name.id, kind)?;
        self.next();
        self.function(Role::Plain, asynchronous, generator, Some(name.word))?;
        Some(())
    }

    /// Whether the last one had no value though it needs one (`const a`, `let [a]`) is an error, except in
    /// the head of a `for`, where the caller looks at it: gives (how many, one without a value, one with).
    fn declarations(&mut self, kind: Kind, constant: bool, head: bool) -> R<(u32, bool, bool)> {
        let (mut count, mut without, mut with) = (0, false, false);
        loop {
            let pattern = self.t.tok != Tok::Name;
            self.binding(kind)?;
            count += 1;
            if self.eat(Tok::Assign) {
                self.value(head)?;
                with = true;
            } else if constant || pattern {
                without = true;
            }
            if !self.eat(Tok::Comma) {
                break;
            }
        }
        if without && !head {
            return None;
        }
        Some((count, without, with))
    }

    fn block(&mut self) -> R {
        self.expect(Tok::BraceOpen)?;
        let from = self.open();
        while self.t.tok != Tok::BraceClose {
            if self.t.tok == Tok::Eof {
                return None;
            }
            self.item(false)?;
        }
        self.close(from, true)?;
        self.next();
        Some(())
    }

    fn condition(&mut self) -> R {
        self.expect(Tok::ParenOpen)?;
        self.expression(false)?;
        self.expect(Tok::ParenClose)
    }

    fn body(&mut self) -> R {
        self.context.loops += 1;
        self.context.breaks += 1;
        self.statement_at = self.t.start;
        self.statement()?;
        self.context.loops -= 1;
        self.context.breaks -= 1;
        Some(())
    }

    /// What comes after `if (...)` and `else`, where old scripts may write a function.
    fn branch(&mut self) -> R {
        if self.is(Word::Function) && !self.context.strict {
            let from = self.open();
            if self.peek().tok == Tok::Star {
                return None;
            }
            self.function_declaration(false)?;
            return self.close(from, true);
        }
        self.statement_at = self.t.start;
        self.statement()
    }

    fn statement(&mut self) -> R {
        self.level()?;
        match self.t.tok {
            Tok::BraceOpen => return self.block(),
            Tok::Semicolon => {
                self.next();
                return Some(());
            }
            Tok::Name => {}
            _ => return self.expression_statement(),
        }
        match self.t.word {
            Word::Var => {
                self.next();
                self.declarations(Kind::Var, false, false)?;
                self.semicolon()
            }
            Word::If => {
                self.next();
                self.condition()?;
                self.branch()?;
                if self.is(Word::Else) {
                    self.next();
                    self.branch()?;
                }
                Some(())
            }
            Word::For => self.for_statement(),
            Word::While => {
                self.next();
                self.condition()?;
                self.body()
            }
            Word::Do => {
                self.next();
                self.body()?;
                if !self.eat_word(Word::While) {
                    return None;
                }
                self.condition()?;
                self.eat(Tok::Semicolon);
                Some(())
            }
            Word::Return => {
                if !self.context.function {
                    return None;
                }
                self.next();
                if !self.t.line
                    && !matches!(self.t.tok, Tok::Semicolon | Tok::BraceClose | Tok::Eof)
                {
                    self.expression(false)?;
                }
                self.semicolon()
            }
            Word::Break | Word::Continue => {
                let next = self.t.word == Word::Continue;
                self.next();
                if self.t.tok == Tok::Name && !self.t.line {
                    if !self.is_identifier() {
                        return None;
                    }
                    let id = self.t.id;
                    let labels = &self.labels[self.context.labels..];
                    if !labels
                        .iter()
                        .any(|(label, is_loop)| *label == id && (*is_loop || !next))
                    {
                        return None;
                    }
                    self.next();
                } else if (if next {
                    self.context.loops
                } else {
                    self.context.breaks
                }) == 0
                {
                    return None;
                }
                self.semicolon()
            }
            Word::Throw => {
                self.next();
                if self.t.line {
                    return None;
                }
                self.expression(false)?;
                self.semicolon()
            }
            Word::Try => self.try_statement(),
            Word::Switch => self.switch(),
            Word::With => {
                if self.context.strict {
                    return None;
                }
                self.next();
                self.condition()?;
                self.statement_at = self.t.start;
                self.statement()
            }
            Word::Debugger => {
                self.next();
                self.semicolon()
            }
            // A declaration where only a statement may stand.
            Word::Function | Word::Class | Word::Const => None,
            Word::Let => {
                let next = self.peek();
                let declares = next.tok == Tok::BracketOpen
                    || (!next.line
                        && matches!(next.tok, Tok::Name | Tok::BraceOpen)
                        && self.let_declares());
                if declares {
                    None
                } else {
                    self.expression_statement()
                }
            }
            Word::Async => {
                let next = self.peek();
                if next.tok == Tok::Name && next.word == Word::Function && !next.line {
                    return None;
                }
                self.expression_statement()
            }
            _ => self.expression_statement(),
        }
    }

    fn expression_statement(&mut self) -> R {
        let first = self.t;
        let e = self.expression(false)?;
        if self.t.tok == Tok::Colon && e & NAME != 0 {
            if first.word == Word::Of {
                return None;
            }
            return self.labelled(first.id, self.statement_at == first.start);
        }
        self.semicolon()
    }

    fn labelled(&mut self, id: u32, no_function: bool) -> R {
        self.next();
        if self.labels[self.context.labels..]
            .iter()
            .any(|(label, _)| *label == id)
        {
            return None;
        }
        // The label belongs to a loop if one follows, with or without more labels between. A row of labels
        // is read ahead once.
        if !(self.row.0..=self.row.1).contains(&self.t.start) {
            let (t, at) = (self.t, self.at);
            while self.t.tok == Tok::Name && self.t.word > Word::With {
                self.next();
                if !self.eat(Tok::Colon) {
                    break;
                }
            }
            let is_loop = self.is(Word::For) || self.is(Word::While) || self.is(Word::Do);
            self.row = (t.start, self.t.start, is_loop);
            self.steps += self.t.start - t.start;
            self.few_steps()?;
            (self.t, self.at) = (t, at);
        }
        let is_loop = self.row.2;
        self.labels.push((id, is_loop));
        if self.is(Word::Function) {
            if no_function || self.context.strict || self.peek().tok == Tok::Star {
                return None;
            }
            self.function_declaration(false)?;
        } else {
            if no_function {
                self.statement_at = self.t.start;
            }
            self.statement()?;
        }
        self.labels.pop();
        Some(())
    }

    fn try_statement(&mut self) -> R {
        self.next();
        self.block()?;
        let mut good = false;
        if self.eat_word(Word::Catch) {
            good = true;
            let from = self.open();
            if self.eat(Tok::ParenOpen) {
                let kind = if self.t.tok == Tok::Name {
                    Kind::Catch
                } else {
                    Kind::Lexical
                };
                self.binding(kind)?;
                self.expect(Tok::ParenClose)?;
            }
            self.expect(Tok::BraceOpen)?;
            while self.t.tok != Tok::BraceClose {
                if self.t.tok == Tok::Eof {
                    return None;
                }
                self.item(false)?;
            }
            self.close(from, true)?;
            self.next();
        }
        if self.eat_word(Word::Finally) {
            good = true;
            self.block()?;
        }
        good.then_some(())
    }

    fn switch(&mut self) -> R {
        self.next();
        self.condition()?;
        self.expect(Tok::BraceOpen)?;
        let from = self.open();
        self.context.breaks += 1;
        let mut default = false;
        while self.t.tok != Tok::BraceClose {
            if self.eat_word(Word::Case) {
                self.expression(false)?;
            } else if self.eat_word(Word::Default) && !default {
                default = true;
            } else {
                return None;
            }
            self.expect(Tok::Colon)?;
            while self.t.tok != Tok::BraceClose && !self.is(Word::Case) && !self.is(Word::Default) {
                if self.t.tok == Tok::Eof {
                    return None;
                }
                self.item(false)?;
            }
        }
        self.context.breaks -= 1;
        self.close(from, true)?;
        self.next();
        Some(())
    }

    fn for_statement(&mut self) -> R {
        self.next();
        let waits = self.eat_word(Word::Await);
        if waits && !self.context.asynchronous {
            return None;
        }
        self.expect(Tok::ParenOpen)?;
        let from = self.open();
        let start = self.t;
        // Whether the head can be one of `in` or `of`, and whether it can be one with semicolons.
        let (mut each, mut plain) = (false, true);
        if self.t.tok == Tok::Semicolon {
        } else if self.eat_word(Word::Var) {
            let pattern = self.t.tok != Tok::Name;
            let (count, without, with) = self.declarations(Kind::Var, false, true)?;
            // `for (var a = 1 in b)` is for old scripts.
            let old = with && !pattern && !self.context.strict && self.is(Word::In);
            (each, plain) = (count == 1 && (!with || old), !without);
        } else if self.is(Word::Const) || (self.is(Word::Let) && self.let_declares()) {
            self.next();
            let (count, without, with) =
                self.declarations(Kind::Lexical, start.word == Word::Const, true)?;
            (each, plain) = (count == 1 && !with, !without);
        } else {
            let e = self.assignment(true)?;
            let is_let = start.word == Word::Let && start.tok == Tok::Name;
            each = e & TARGET != 0
                && !(is_let && self.is(Word::Of))
                && !(e & ASYNC != 0 && !waits && self.is(Word::Of));
            plain = e & INIT == 0;
            while plain && self.eat(Tok::Comma) {
                self.value(true)?;
                each = false;
            }
        }
        if self.is(Word::Of) || (self.is(Word::In) && !waits) {
            if !each {
                return None;
            }
            let of = self.t.word == Word::Of;
            self.next();
            if of {
                self.value(false)?;
            } else {
                self.expression(false)?;
            }
        } else {
            if !plain || waits {
                return None;
            }
            self.expect(Tok::Semicolon)?;
            if self.t.tok != Tok::Semicolon {
                self.expression(false)?;
            }
            self.expect(Tok::Semicolon)?;
            if self.t.tok != Tok::ParenClose {
                self.expression(false)?;
            }
        }
        self.expect(Tok::ParenClose)?;
        self.body()?;
        self.close(from, true)
    }

    // Functions and classes.

    /// From the `(` of the parameters to after the `}`.
    fn function(
        &mut self,
        role: Role,
        asynchronous: bool,
        generator: bool,
        name: Option<Word>,
    ) -> R<usize> {
        let own = std::mem::replace(&mut self.own, NONE);
        let first_record = self.records.len();
        let outer = self.enter(role, asynchronous, generator);
        let seen = std::mem::replace(&mut self.seen, LateFlags::empty());
        let from = self.open();
        let before = (self.not_strict, self.twice);
        (self.not_strict, self.twice) = (false, false);
        if let Some(name) = name {
            self.bound(name)?;
        }
        self.expect(Tok::ParenOpen)?;
        let simple = self.parameters(role)?;
        let settled = self.settle_parameters(from);
        let record = self.function_body(role, simple)?;
        (self.not_strict, self.twice) = before;
        self.finish_function(from, settled, false, own);
        let start = self.starts_of_scopes.last().copied().unwrap_or(0);
        self.close(from, false)?;
        self.list_names(record, start)?;
        if matches!(role, Role::Constructor | Role::DerivedConstructor) {
            self.records[record].flags |= LateFlags::CONSTRUCTOR;
        }
        self.settle_evals(first_record);
        self.seen_inside(seen, false);
        self.context = outer;
        // Only now, so that the token after the function is read outside it.
        self.next();
        Some(record)
    }

    fn enter(&mut self, role: Role, asynchronous: bool, generator: bool) -> Context {
        let outer = self.context;
        self.functions += 1;
        let arrow = role == Role::Arrow;
        let method = !matches!(role, Role::Arrow | Role::Plain);
        self.context = Context {
            strict: outer.strict,
            function: true,
            generator,
            asynchronous,
            parameters: true,
            super_property: method || (arrow && outer.super_property),
            super_call: role == Role::DerivedConstructor || (arrow && outer.super_call),
            new_target: !arrow || outer.new_target,
            field: arrow && outer.field,
            static_block: false,
            loops: 0,
            breaks: 0,
            labels: self.labels.len(),
            number: self.functions,
            eval: false,
            exports: false,
        };
        outer
    }

    /// From after the `(` to after the `)`. Gives whether they are all plain names.
    fn parameters(&mut self, role: Role) -> R<bool> {
        let mut simple = true;
        let mut count = 0;
        while self.t.tok != Tok::ParenClose {
            count += 1;
            if self.eat(Tok::Dots) {
                if role == Role::Setter {
                    return None;
                }
                self.binding(Kind::Parameter)?;
                simple = false;
                break;
            }
            simple &= self.t.tok == Tok::Name;
            self.binding(Kind::Parameter)?;
            if self.eat(Tok::Assign) {
                self.value(false)?;
                simple = false;
            }
            if self.t.tok != Tok::ParenClose {
                // Not after the only parameter of a setter.
                if role == Role::Setter {
                    return None;
                }
                self.expect(Tok::Comma)?;
            }
        }
        self.expect(Tok::ParenClose)?;
        let good = match role {
            Role::Getter => count == 0,
            Role::Setter => count == 1,
            _ => true,
        };
        good.then_some(simple)
    }

    /// From the `{` to the `}`, which stays the token.
    fn function_body(&mut self, role: Role, simple: bool) -> R<usize> {
        self.context.parameters = false;
        let record = self.records.len();
        self.records.push(Record {
            open: self.t.start,
            end: 0,
            flags: LateFlags::empty(),
            names: (0, 0),
        });
        self.expect(Tok::BraceOpen)?;
        self.directives(simple)?;
        if self.context.strict && self.not_strict {
            return None;
        }
        if self.twice && (self.context.strict || !simple || role != Role::Plain) {
            return None;
        }
        while self.t.tok != Tok::BraceClose {
            if self.t.tok == Tok::Eof {
                return None;
            }
            self.item(true)?;
        }
        self.records[record].end = self.t.end;
        self.records[record].flags = self.seen;
        Some(record)
    }

    /// An arrow function. The token is its first parameter or the `(`.
    fn arrow(&mut self, asynchronous: bool, no_in: bool) -> R<E> {
        // Asked now, because an arrow function inside this one sets it anew.
        let on_the_spot = self.t.start == self.parenthesis_of_arrow;
        let first_record = self.records.len();
        let outer = self.enter(Role::Arrow, asynchronous, false);
        let seen = std::mem::replace(&mut self.seen, LateFlags::empty());
        // `yield` and `await` around the function still count in its parameters.
        self.context.generator = outer.generator;
        self.context.asynchronous |= outer.asynchronous;
        self.context.static_block = outer.static_block;
        let from = self.open();
        let before = (self.not_strict, self.twice);
        (self.not_strict, self.twice) = (false, false);
        let around = std::mem::replace(&mut self.arrow_parameters, true);
        let simple = if self.eat(Tok::ParenOpen) {
            self.parameters(Role::Arrow)?
        } else {
            self.binding_name(Kind::Parameter)?;
            true
        };
        self.arrow_parameters = around;
        if self.t.line || !self.eat(Tok::Arrow) {
            return None;
        }
        self.context.generator = false;
        self.context.asynchronous = asynchronous;
        self.context.static_block = false;
        let braces = self.t.tok == Tok::BraceOpen;
        let settled = self.settle_parameters(from);
        let mut record = None;
        if braces {
            record = Some(self.function_body(Role::Arrow, simple)?);
        } else {
            self.context.parameters = false;
            if self.twice {
                return None;
            }
            self.value(no_in)?;
        }
        (self.not_strict, self.twice) = before;
        self.finish_function(from, settled, true, NONE);
        let start = self.starts_of_scopes.last().copied().unwrap_or(0);
        self.close(from, false)?;
        if let Some(record) = record {
            self.list_names(record, start)?;
        }
        if on_the_spot {
            self.on_the_spot(record);
        }
        self.settle_evals(first_record);
        self.seen_inside(seen, true);
        self.context = outer;
        if braces {
            self.next();
        }
        Some(ARROW)
    }

    /// After the word `class`.
    fn class(&mut self, declares: bool) -> R {
        let strict = self.context.strict;
        self.context.strict = true;
        if self.t.tok == Tok::Name && !self.is(Word::Extends) {
            if !self.is_identifier() {
                return None;
            }
            self.bound(self.t.word)?;
            if declares {
                self.declare(self.t.id, Kind::Lexical)?;
            } else if matches!(self.t.word, Word::Of | Word::Async) {
                // Right, and Boa's parser refuses it.
                return None;
            }
            self.next();
        } else if declares {
            return None;
        }
        let derived = self.eat_word(Word::Extends);
        if derived {
            let e = self.left_side()?;
            if e & (INIT | ARROW) != 0 {
                return None;
            }
        }
        let used = self.private_used.len();
        let around = std::mem::replace(&mut self.private_from, self.private_declared.len());
        self.classes += 1;
        self.expect(Tok::BraceOpen)?;
        let mut constructor = false;
        while self.t.tok != Tok::BraceClose {
            if !self.eat(Tok::Semicolon) {
                self.member(derived, &mut constructor)?;
            }
        }
        self.classes -= 1;
        // What this class does not declare, one around it must.
        let mut kept = used;
        for at in used..self.private_used.len() {
            let id = self.private_used[at];
            let last = self.private_last[id as usize];
            if last == NONE || (last as usize) < self.private_from {
                if self.classes == 0 {
                    return None;
                }
                self.private_used[kept] = id;
                kept += 1;
            }
        }
        self.private_used.truncate(kept);
        // Each class around it looks at these again.
        self.steps += kept - used;
        self.few_steps()?;
        for (id, _, before) in self.private_declared.drain(self.private_from..) {
            self.private_last[id as usize] = before;
        }
        self.private_from = around;
        self.context.strict = strict;
        self.next();
        Some(())
    }

    /// Whether the word before was a modifier and not itself the name of the member.
    fn modifies(&self) -> bool {
        !matches!(
            self.t.tok,
            Tok::ParenOpen
                | Tok::Assign
                | Tok::Semicolon
                | Tok::BraceClose
                | Tok::Comma
                | Tok::Colon
                | Tok::Eof
        )
    }

    fn member(&mut self, derived: bool, constructor: &mut bool) -> R {
        let mut fixed = false;
        let mut name = None;
        if self.is(Word::Static) {
            let token = self.t;
            self.next();
            if self.t.tok == Tok::BraceOpen {
                return self.static_block();
            }
            if self.modifies() {
                fixed = true;
            } else {
                name = Some(Property {
                    token,
                    computed: false,
                });
            }
        }
        let (mut role, mut asynchronous, mut generator) = (Role::Method, false, false);
        if name.is_none() && (self.is(Word::Get) || self.is(Word::Set) || self.is(Word::Async)) {
            let token = self.t;
            self.next();
            let ends_line = self.t.line && token.word == Word::Async;
            if ends_line && self.modifies() {
                // Right, and Boa's parser refuses it.
                return None;
            }
            if self.modifies()
                && !ends_line
                && !(self.t.tok == Tok::Star && token.word != Word::Async)
            {
                match token.word {
                    Word::Get => role = Role::Getter,
                    Word::Set => role = Role::Setter,
                    _ => asynchronous = true,
                }
            } else {
                name = Some(Property {
                    token,
                    computed: false,
                });
            }
        }
        if name.is_none() {
            generator = self.eat(Tok::Star);
            name = Some(self.property_name(true)?);
        }
        let name = name?;
        let special = asynchronous || generator || role != Role::Method;
        let is_constructor = self.is_named(name, b"constructor");
        if fixed && self.is_named(name, b"prototype") {
            return None;
        }
        if name.token.tok == Tok::Private && !name.computed {
            if name.token.word == Word::Constructor {
                return None;
            }
            // A getter and a setter may share a name.
            let half = match role {
                Role::Getter => 1,
                Role::Setter => 2,
                _ => 3,
            } | if fixed { 4 } else { 0 };
            self.private_declare(name.token.id, half)?;
        }
        if self.t.tok == Tok::ParenOpen {
            if is_constructor && !fixed {
                // With an escape in the name it is a plain method for Boa's parser.
                let escape = self.text[name.token.start..name.token.end].contains(&b'\\');
                if special || *constructor || escape {
                    return None;
                }
                *constructor = true;
                role = if derived {
                    Role::DerivedConstructor
                } else {
                    Role::Constructor
                };
            }
            self.function(role, asynchronous, generator, None)?;
            return Some(());
        }
        if special || is_constructor {
            return None;
        }
        if self.eat(Tok::Assign) {
            // Boa's parser takes the name of the field for a use, if there is an arrow function.
            if self.is_named(name, b"arguments") {
                return None;
            }
            let outer = self.enter_field();
            // In a static field `await` is no name, as in a static block.
            self.context.static_block = fixed;
            let seen = std::mem::replace(&mut self.seen, LateFlags::empty());
            self.value(false)?;
            self.seen_inside(seen, false);
            self.context = outer;
        }
        self.semicolon()
    }

    /// Whether a property that is not computed has this name.
    fn is_named(&mut self, name: Property, known: &[u8]) -> bool {
        !name.computed
            && match name.token.tok {
                Tok::Name => self.name_text(&self.names[name.token.id as usize]) == known,
                Tok::Text => self.is_text(name.token, known),
                _ => false,
            }
    }

    /// `half` is 1 for a getter, 2 for a setter, 3 for all else, and 4 more if it is static.
    fn private_declare(&mut self, id: u32, half: u8) -> R {
        let before = self.private_last[id as usize];
        if before != NONE && before as usize >= self.private_from {
            // A getter and a setter may share a name, if both are static or none is.
            let old = &mut self.private_declared[before as usize].1;
            if *old & half & 3 != 0 || (*old ^ half) & 4 != 0 {
                return None;
            }
            *old |= half;
            return Some(());
        }
        self.private_last[id as usize] = self.private_declared.len() as u32;
        self.private_declared.push((id, half, before));
        Some(())
    }

    fn enter_field(&mut self) -> Context {
        let outer = self.enter(Role::Method, false, false);
        self.context.function = false;
        self.context.parameters = false;
        self.context.field = true;
        outer
    }

    fn static_block(&mut self) -> R {
        let outer = self.enter_field();
        let seen = std::mem::replace(&mut self.seen, LateFlags::empty());
        self.context.static_block = true;
        self.next();
        let from = self.open();
        while self.t.tok != Tok::BraceClose {
            if self.t.tok == Tok::Eof {
                return None;
            }
            self.item(true)?;
        }
        self.close(from, false)?;
        self.seen_inside(seen, false);
        self.context = outer;
        self.next();
        Some(())
    }

    /// The name of a property or a member, up to the token after it.
    fn property_name(&mut self, private: bool) -> R<Property> {
        let token = self.t;
        let mut computed = false;
        match token.tok {
            Tok::Name => {}
            Tok::Private if private => {}
            Tok::Number | Tok::Text => {
                if token.odd && self.context.strict {
                    return None;
                }
            }
            Tok::BracketOpen => {
                computed = true;
                self.next();
                self.value(false)?;
                if self.t.tok != Tok::BracketClose {
                    return None;
                }
            }
            _ => return None,
        }
        self.next();
        Some(Property { token, computed })
    }

    // Expressions.

    fn expression(&mut self, no_in: bool) -> R<E> {
        let e = self.value(no_in)?;
        if self.t.tok != Tok::Comma {
            return Some(e);
        }
        while self.eat(Tok::Comma) {
            self.value(no_in)?;
        }
        Some(OTHER)
    }

    /// An assignment expression that is a value and not a pattern.
    fn value(&mut self, no_in: bool) -> R<E> {
        let e = self.assignment(no_in)?;
        (e & INIT == 0).then_some(e)
    }

    fn assignment(&mut self, no_in: bool) -> R<E> {
        self.level()?;
        if self.context.generator && self.t.tok == Tok::Name && self.t.word == Word::Yield {
            return self.yields(no_in);
        }
        self.arrow_at = self.t.start;
        let e = self.conditional(no_in)?;
        match self.t.tok {
            Tok::Assign => {
                if e & TARGET == 0 {
                    return None;
                }
                self.next();
                self.value(no_in)?;
                Some(DEFAULT)
            }
            Tok::OperatorAssign | Tok::LogicalAssign | Tok::SlashAssign => {
                if e & SIMPLE == 0 {
                    return None;
                }
                self.next();
                self.value(no_in)?;
                Some(OTHER)
            }
            _ => Some(e),
        }
    }

    fn yields(&mut self, no_in: bool) -> R<E> {
        if self.context.parameters {
            return None;
        }
        self.next();
        if self.t.line {
            return Some(OTHER);
        }
        if self.eat(Tok::Star) {
            self.value(no_in)?;
            return Some(OTHER);
        }
        // `/=/` is right here, and Boa's parser refuses it.
        if self.t.tok == Tok::SlashAssign {
            return None;
        }
        let ends = matches!(
            self.t.tok,
            Tok::ParenClose
                | Tok::BracketClose
                | Tok::BraceClose
                | Tok::Comma
                | Tok::Semicolon
                | Tok::Colon
                | Tok::Eof
        ) || self.is(Word::In)
            || self.is(Word::Of);
        if !ends {
            self.value(no_in)?;
        }
        Some(OTHER)
    }

    fn conditional(&mut self, no_in: bool) -> R<E> {
        let e = self.binary(0, no_in)?;
        if self.t.tok != Tok::Question || e & ARROW != 0 {
            return Some(e);
        }
        if e & INIT != 0 {
            return None;
        }
        self.next();
        self.value(false)?;
        self.expect(Tok::Colon)?;
        self.value(no_in)?;
        Some(OTHER)
    }

    fn precedence(&self, no_in: bool) -> u8 {
        match self.t.tok {
            Tok::Binary(precedence) => precedence,
            Tok::Nullish => 1,
            Tok::PlusMinus => 9,
            Tok::Star | Tok::Slash => 10,
            Tok::Power => 11,
            Tok::Name => match self.t.word {
                Word::Instanceof => 7,
                Word::In if !no_in => 7,
                _ => 0,
            },
            _ => 0,
        }
    }

    /// Operators that bind more than `least`.
    fn binary(&mut self, least: u8, no_in: bool) -> R<E> {
        self.level()?;
        let private = self.t.tok == Tok::Private;
        let mut compared = false;
        let mut left = if private {
            // `#a in b`.
            self.private_use()?;
            self.next();
            if !self.is(Word::In) || no_in || least >= 7 {
                return None;
            }
            OTHER
        } else {
            self.unary(no_in)?
        };
        loop {
            let precedence = self.precedence(no_in);
            // After `#a in b` Boa's parser takes no second comparison.
            if private && compared && precedence == 7 {
                return None;
            }
            compared = true;
            if precedence <= least {
                return Some(left);
            }
            if left & (INIT | ARROW) != 0 {
                return None;
            }
            let nullish = self.t.tok == Tok::Nullish;
            let power = precedence == 11;
            if power && left & UNARY != 0 {
                return None;
            }
            self.next();
            let right = self.binary(precedence - u8::from(power), no_in)?;
            if right & (INIT | ARROW) != 0 {
                return None;
            }
            if precedence <= 2 {
                let mixed = if nullish { LOGIC } else { NULLISH };
                if (left | right) & mixed != 0 {
                    return None;
                }
                left = if nullish { NULLISH } else { LOGIC };
            } else {
                left = OTHER;
            }
        }
    }

    fn unary(&mut self, no_in: bool) -> R<E> {
        self.level()?;
        match self.t.tok {
            Tok::PlusMinus | Tok::Not => {
                self.next();
                self.operand(no_in)?;
                return Some(UNARY);
            }
            Tok::Step => {
                self.next();
                let e = self.operand(no_in)?;
                return (e & SIMPLE != 0).then_some(OTHER);
            }
            Tok::Name => match self.t.word {
                Word::Typeof | Word::Void => {
                    self.next();
                    self.operand(no_in)?;
                    return Some(UNARY);
                }
                Word::Delete => {
                    self.next();
                    let e = self.operand(no_in)?;
                    if e & (VARIABLE | PRIVATE) != 0 && self.context.strict {
                        return None;
                    }
                    return Some(UNARY);
                }
                Word::Await if self.context.asynchronous => {
                    if self.context.parameters {
                        return None;
                    }
                    self.next();
                    self.operand(no_in)?;
                    return Some(UNARY);
                }
                _ => {}
            },
            _ => {}
        }
        let e = self.left_side_or_arrow(no_in)?;
        if self.t.tok == Tok::Step && !self.t.line {
            if e & SIMPLE == 0 {
                return None;
            }
            self.next();
            return Some(OTHER);
        }
        Some(e)
    }

    fn operand(&mut self, no_in: bool) -> R<E> {
        let e = self.unary(no_in)?;
        (e & (INIT | ARROW) == 0).then_some(e)
    }

    fn private_use(&mut self) -> R {
        if self.classes == 0 {
            return None;
        }
        self.private_used.push(self.t.id);
        Some(())
    }

    fn left_side(&mut self) -> R<E> {
        self.arrow_at = usize::MAX;
        self.left_side_or_arrow(false)
    }

    /// A value with its calls and properties.
    fn left_side_or_arrow(&mut self, no_in: bool) -> R<E> {
        self.level()?;
        let start = self.t;
        let arrow = self.arrow_at == start.start;
        let mut e = if self.is(Word::New) {
            self.new_expression()?
        } else {
            self.primary(no_in)?
        };
        if e & ARROW != 0 {
            return Some(e);
        }
        let mut chain = false;
        let super_end = self.t.start;
        loop {
            match self.t.tok {
                Tok::Dot | Tok::OptionalDot | Tok::BracketOpen | Tok::ParenOpen | Tok::Tick => {}
                _ => return Some(e),
            }
            if e & INIT != 0 {
                return None;
            }
            match self.t.tok {
                Tok::ParenOpen => {
                    if e & EVAL != 0 {
                        self.direct_eval();
                    }
                    let asynchronous = e & ASYNC != 0 && !self.t.line && arrow;
                    let arguments = (self.t, self.at);
                    let mark = self.mark();
                    let good = self.arguments();
                    if asynchronous
                        && (good.is_none() || (self.t.tok == Tok::Arrow && !self.t.line))
                    {
                        // `async (a) => b`: read what looked like arguments again as parameters.
                        self.read_again(arguments, &mark)?;
                        self.parenthesis_of_arrow = usize::MAX;
                        return self.arrow(true, no_in);
                    }
                    if good? & INIT != 0 {
                        return None;
                    }
                    // Boa's parser takes no `super().a`.
                    if start.tok == Tok::Name
                        && start.word == Word::Super
                        && arguments.0.start == super_end
                        && matches!(
                            self.t.tok,
                            Tok::Dot
                                | Tok::OptionalDot
                                | Tok::BracketOpen
                                | Tok::ParenOpen
                                | Tok::Tick
                        )
                    {
                        return None;
                    }
                    e = OTHER;
                }
                Tok::Tick => {
                    if chain {
                        return None;
                    }
                    self.template(true)?;
                    e = OTHER;
                }
                _ => {
                    if self.t.tok == Tok::OptionalDot {
                        chain = true;
                        if e & EVAL != 0 {
                            self.direct_eval();
                        }
                        if matches!(
                            self.peek().tok,
                            Tok::ParenOpen | Tok::BracketOpen | Tok::Tick
                        ) {
                            self.next();
                            if self.t.tok == Tok::Tick {
                                return None;
                            }
                            e = OTHER;
                            continue;
                        }
                    }
                    let private = self.property()?;
                    e = private | if chain { OTHER } else { SIMPLE | TARGET };
                }
            }
        }
    }

    /// `.a`, `.#a` or `[a]`.
    fn property(&mut self) -> R<E> {
        if self.eat(Tok::BracketOpen) {
            self.expression(false)?;
            if self.t.tok != Tok::BracketClose {
                return None;
            }
            self.next();
            return Some(OTHER);
        }
        self.next();
        let private = match self.t.tok {
            Tok::Name => OTHER,
            Tok::Private => {
                self.private_use()?;
                PRIVATE
            }
            _ => return None,
        };
        self.next();
        Some(private)
    }

    fn arguments(&mut self) -> R<E> {
        self.next();
        let mut init = 0;
        while self.t.tok != Tok::ParenClose {
            self.eat(Tok::Dots);
            init |= self.assignment(false)? & INIT;
            if self.t.tok != Tok::ParenClose {
                self.expect(Tok::Comma)?;
            }
        }
        self.next();
        Some(init)
    }

    fn new_expression(&mut self) -> R<E> {
        self.level()?;
        self.next();
        if self.eat(Tok::Dot) {
            let good = self.t.tok == Tok::Name
                && &self.text[self.t.start..self.t.end] == b"target"
                && self.context.new_target;
            self.seen |= LateFlags::NEW_TARGET;
            self.next();
            return good.then_some(OTHER);
        }
        self.arrow_at = usize::MAX;
        let e = if self.is(Word::New) {
            self.new_expression()?
        } else if self.is(Word::Import)
            || (self.is(Word::Super) && self.peek().tok == Tok::ParenOpen)
        {
            return None;
        } else {
            self.primary(false)?
        };
        if e & (INIT | ARROW) != 0 {
            return None;
        }
        // `new eval(x)` is no direct `eval`, but the tree holds it as a call of `eval`, and the
        // analysis of the scopes takes it for one.
        if e & EVAL != 0 {
            self.direct_eval();
        }
        loop {
            match self.t.tok {
                Tok::Dot | Tok::BracketOpen => {
                    self.property()?;
                }
                Tok::Tick => self.template(true)?,
                Tok::ParenOpen => {
                    return (self.arguments()? == 0).then_some(OTHER);
                }
                Tok::OptionalDot => return None,
                _ => return Some(OTHER),
            }
        }
    }

    fn primary(&mut self, no_in: bool) -> R<E> {
        let can_be_arrow = self.arrow_at == self.t.start;
        match self.t.tok {
            Tok::Name => {}
            Tok::Number | Tok::Text => {
                if self.t.odd && self.context.strict {
                    return None;
                }
                self.next();
                return Some(OTHER);
            }
            Tok::ParenOpen => return self.parentheses(can_be_arrow, no_in),
            Tok::BraceOpen => return self.object(),
            Tok::BracketOpen => return self.array(),
            Tok::Tick => {
                self.template(false)?;
                return Some(OTHER);
            }
            Tok::Slash | Tok::SlashAssign => {
                self.regexp()?;
                return Some(OTHER);
            }
            _ => return None,
        }
        match self.t.word {
            Word::Function => {
                let spot = self.parenthesis_at == self.t.start;
                self.next();
                self.function_value(false, spot)?;
                return Some(OTHER);
            }
            Word::Class => {
                self.next();
                self.class(false)?;
                return Some(OTHER);
            }
            Word::This | Word::Null | Word::True | Word::False => {
                if self.t.word == Word::This {
                    self.seen |= LateFlags::THIS;
                }
                self.next();
                return Some(OTHER);
            }
            Word::Super => {
                self.next();
                self.seen |= if self.t.tok == Tok::ParenOpen {
                    LateFlags::SUPER_CALL
                } else {
                    LateFlags::SUPER_PROPERTY
                };
                let good = match self.t.tok {
                    Tok::Dot => self.context.super_property && self.peek().tok == Tok::Name,
                    Tok::BracketOpen => self.context.super_property,
                    Tok::ParenOpen => self.context.super_call,
                    _ => false,
                };
                return good.then_some(OTHER);
            }
            Word::Import => {
                self.next();
                if self.module && self.eat(Tok::Dot) {
                    self.expect_plain(b"meta")?;
                    return Some(OTHER);
                }
                self.expect(Tok::ParenOpen)?;
                self.value(false)?;
                if self.eat(Tok::Comma) && self.t.tok != Tok::ParenClose {
                    self.value(false)?;
                    self.eat(Tok::Comma);
                }
                self.expect(Tok::ParenClose)?;
                return Some(OTHER);
            }
            Word::Async => {
                let next = self.peek();
                if next.tok == Tok::Name && !next.line {
                    if next.word == Word::Function {
                        let spot = self.parenthesis_at == self.t.start;
                        self.next();
                        self.next();
                        self.function_value(true, spot)?;
                        return Some(OTHER);
                    }
                    if can_be_arrow && next.word > Word::With {
                        let before = (self.t, self.at);
                        self.next();
                        if self.peek().tok == Tok::Arrow {
                            if matches!(self.t.word, Word::Let | Word::Async) {
                                return None;
                            }
                            self.parenthesis_of_arrow = usize::MAX;
                            return self.arrow(true, no_in);
                        }
                        // `for (async of a)` and `for (async in a)`.
                        (self.t, self.at) = before;
                    }
                }
            }
            _ => {}
        }
        if !self.is_identifier() {
            return None;
        }
        if can_be_arrow {
            let next = self.byte(self.at);
            // Most names are not followed by an arrow; do not read a token to find out.
            if matches!(next, b'=' | b' ' | b'\t' | b'/' | b'\n' | b'\r')
                && self.peek().tok == Tok::Arrow
            {
                if matches!(self.t.word, Word::Let | Word::Async | Word::Of) {
                    return None;
                }
                self.parenthesis_of_arrow = self.parenthesis_at;
                return self.arrow(false, no_in);
            }
        }
        let token = self.t;
        self.used(token.id);
        self.next();
        if !self.parser_takes(token.word) {
            return None;
        }
        let mut e = NAME | VARIABLE;
        if token.word == Word::Eval {
            e |= EVAL;
        }
        if !(self.context.strict && matches!(token.word, Word::Eval | Word::Arguments)) {
            e |= SIMPLE | TARGET;
        }
        if token.word == Word::Async {
            e |= ASYNC;
        }
        Some(e)
    }

    /// Whether Boa's parser takes this word for a variable, with the token that comes next.
    fn parser_takes(&self, word: Word) -> bool {
        match word {
            Word::Let => false,
            Word::Await => !matches!(self.t.tok, Tok::Slash | Tok::SlashAssign),
            Word::Async => matches!(
                self.t.tok,
                Tok::Dot
                    | Tok::BracketOpen
                    | Tok::Assign
                    | Tok::Comma
                    | Tok::Semicolon
                    | Tok::ParenClose
                    | Tok::ParenOpen
            ),
            _ => true,
        }
    }

    /// After the word `function` in an expression.
    fn function_value(&mut self, asynchronous: bool, spot: bool) -> R {
        let generator = self.eat(Tok::Star);
        let mut name = None;
        if self.t.tok == Tok::Name {
            // Its name is read as if inside it.
            let good = match self.t.word {
                Word::Yield => !generator && !self.context.strict,
                Word::Await => !asynchronous && !self.context.static_block && !self.module,
                // Right in sloppy code, and Boa's parser refuses it.
                Word::Let | Word::Using => false,
                Word::Reserved | Word::Static => !self.context.strict,
                word => word > Word::With,
            };
            if !good {
                return None;
            }
            name = Some(self.t.word);
            self.own = self.t.id;
            self.next();
        }
        let record = self.function(Role::Plain, asynchronous, generator, name)?;
        if spot || self.t.tok == Tok::ParenOpen {
            self.on_the_spot(Some(record));
        }
        Some(())
    }

    fn parentheses(&mut self, can_be_arrow: bool, no_in: bool) -> R<E> {
        let start = (self.t, self.at);
        let mark = self.mark();
        let around = self.parenthesis_at;
        let inside = self.in_parentheses();
        if can_be_arrow && (inside.is_none() || (self.t.tok == Tok::Arrow && !self.t.line)) {
            // Parameters after all. What cannot be parameters either gives the error now.
            // `()`, `(a, )` and `(a, ...b)` are no values.
            if inside.is_none() && !matches!(self.t.tok, Tok::ParenClose | Tok::Dots) {
                return None;
            }
            self.read_again(start, &mark)?;
            self.parenthesis_of_arrow = around;
            return self.arrow(false, no_in);
        }
        let e = inside?;
        if e & INIT != 0 {
            return None;
        }
        Some(if e & SIMPLE != 0 {
            SIMPLE | TARGET | PARENTHESES | (e & (EVAL | VARIABLE | PRIVATE))
        } else {
            e & (EVAL | VARIABLE | PRIVATE)
        })
    }

    fn in_parentheses(&mut self) -> R<E> {
        self.next();
        self.parenthesis_at = self.t.start;
        let mut e = self.assignment(false)?;
        let mut init = e & INIT;
        while self.eat(Tok::Comma) {
            init |= self.assignment(false)? & INIT;
            e = OTHER;
        }
        if self.t.tok != Tok::ParenClose {
            return None;
        }
        self.next();
        Some(e | init)
    }

    fn array(&mut self) -> R<E> {
        self.next();
        let (mut target, mut init) = (TARGET, 0);
        while self.t.tok != Tok::BracketClose {
            if self.eat(Tok::Comma) {
                continue;
            }
            let rest = self.eat(Tok::Dots);
            let e = self.assignment(false)?;
            init |= e & INIT;
            if e & (TARGET | DEFAULT) == 0 || e & PARENTHESES != 0 || (rest && e & TARGET == 0) {
                target = 0;
            }
            if self.t.tok != Tok::BracketClose {
                self.expect(Tok::Comma)?;
                if rest {
                    target = 0;
                }
            }
        }
        self.next();
        Some(target | init)
    }

    fn object(&mut self) -> R<E> {
        self.next();
        let (mut target, mut init) = (TARGET, 0);
        let mut proto = false;
        while self.t.tok != Tok::BraceClose {
            if self.eat(Tok::Dots) {
                let e = self.assignment(false)?;
                init |= e & INIT;
                if e & SIMPLE == 0 || e & PARENTHESES != 0 || self.t.tok == Tok::Comma {
                    target = 0;
                }
            } else {
                let e = self.object_member(&mut proto)?;
                init |= e & INIT;
                target &= e;
            }
            if self.t.tok != Tok::BraceClose {
                self.expect(Tok::Comma)?;
            }
        }
        self.next();
        Some(target | init)
    }

    /// Gives TARGET if the member can stand in a pattern.
    fn object_member(&mut self, proto: &mut bool) -> R<E> {
        let token = self.t;
        let (mut role, mut asynchronous) = (Role::Method, false);
        let mut name = None;
        if token.tok == Tok::Name {
            let identifier = self.is_identifier();
            self.next();
            match self.t.tok {
                Tok::Comma | Tok::BraceClose | Tok::Assign => {
                    if !identifier {
                        return None;
                    }
                    self.used(token.id);
                    let forbidden =
                        self.context.strict && matches!(token.word, Word::Eval | Word::Arguments);
                    let target = if forbidden { 0 } else { TARGET };
                    if self.eat(Tok::Assign) {
                        self.value(false)?;
                        return Some(target | INIT);
                    }
                    return Some(target);
                }
                Tok::Colon | Tok::ParenOpen => {
                    name = Some(Property {
                        token,
                        computed: false,
                    })
                }
                _ => match token.word {
                    Word::Get => role = Role::Getter,
                    Word::Set => role = Role::Setter,
                    Word::Async if !self.t.line => asynchronous = true,
                    _ => return None,
                },
            }
        }
        let mut generator = false;
        let name = match name {
            Some(name) => name,
            None => {
                generator = self.eat(Tok::Star);
                if generator && role != Role::Method {
                    return None;
                }
                self.property_name(false)?
            }
        };
        if self.t.tok == Tok::ParenOpen {
            self.function(role, asynchronous, generator, None)?;
            return Some(OTHER);
        }
        if role != Role::Method || asynchronous || generator {
            return None;
        }
        self.expect(Tok::Colon)?;
        if self.is_named(name, b"__proto__") {
            // Twice is an error in an object and none in a pattern, but Boa's parser refuses most of those.
            if *proto {
                return None;
            }
            *proto = true;
        }
        let e = self.assignment(false)?;
        // After a computed name or a number Boa's parser takes only a variable or a property, without a
        // default.
        let plain = !name.computed && name.token.tok != Tok::Number;
        let wanted = if plain { TARGET | DEFAULT } else { SIMPLE };
        Some(
            if e & wanted != 0 && e & PARENTHESES == 0 {
                TARGET
            } else {
                0
            } | (e & INIT),
        )
    }
}

#[cfg(all(test, feature = "annex-b"))]
mod tests {
    use super::{Checker, Goal};
    use crate::{Parser, Source};
    use boa_ast::scope::Scope;
    use boa_interner::Interner;

    const SCRIPT: Goal = Goal::Script { strict: false };

    fn good(text: &str) -> bool {
        Checker::new(text.as_bytes()).check(SCRIPT).is_ok()
    }

    /// Modules that the check takes.
    const RIGHT_MODULES: &[&str] = &[
        "import 'a'",
        "import'a';import\"b\"",
        "import a from 'b'",
        "import from from 'b'",
        "import * as a from 'b';a",
        "import a,* as b from 'c'",
        "import {} from 'a'",
        "import {a,b as c,default as d,if as e} from 'f';a;c",
        "import a,{b} from 'c'",
        "import {as} from 'a'",
        "import {as as as} from 'a'",
        "import {a as as,} from 'a'",
        "import async from 'a'",
        "import of from 'a';of",
        "import {of,async} from 'a';of(async)",
        "import {of as a,a as async} from 'b'",
        "import * as of from 'a'",
        "import a from 'b' with {type:'json'}",
        "import 'b' with {}",
        "import 'b' with {'type':'json',}",
        "import a from 'b'\nimport c from 'd'",
        "import('a')",
        "import('a').then(b=>{c})",
        "import.meta",
        "import.meta.url;a",
        "a=import.meta",
        "function f(){return import.meta.url}",
        "()=>{import.meta}",
        "export {}",
        "export {} from 'a'",
        "export * from 'a'",
        "export * as a from 'b'",
        "export * as default from 'b'",
        "export * as if from 'b'",
        "export {a,b as c,if as d,default,default as e} from 'f'",
        "export {a as true,b as false,c as null} from 'd'",
        "export {true} from 'a'",
        "export {false as a} from 'b'",
        "export {a,null} from 'b'",
        "export {a,b,} from 'c'",
        "export {as as as,from} from 'a'",
        "export * as true from 'a'",
        "export * as false from 'a'",
        "export * as null from 'a'",
        "import {null as a,true as b,false as c} from 'd';a;b;c",
        "import a from 'b' with {null:'c'}",
        "import 'a' with {true:'b'}",
        "export * from 'a' with {false:'b'}",
        "export {a as true};var a",
        "import '\\x61\\0'",
        "export {a};var a",
        "export {a};{var a}",
        "export {a as b,a as c};let a",
        "export {a as default};function a(){}",
        "export {a};import a from 'b'",
        "export {a as if};class a{}",
        "export var a",
        "export var a=1,b=()=>{let c;var a}",
        "export let a,[b]=c",
        "export const {a,b:[c],...d}=e",
        "export function a(){let b;var c}",
        "export async function a(){await b}",
        "export function*a(){yield}",
        "export async function*a(){}",
        "export class a{b(){let c}static{let d}}",
        "export class a extends (class b{}){}",
        "export default function(){}",
        "export default function a(){}a()",
        "export default function*(){}",
        "export default async function(){}",
        "export default async function*a(){}",
        "export default class{}",
        "export default class a{}",
        "export default class extends a{}",
        "export default a",
        "export default a=1;b",
        "export default a=>{b}",
        "export default async a=>{await b}",
        "export default(function(){})",
        "export default{a(){}}",
        "export default[a]\nb",
        "await a",
        "await a;function f(){a}",
        "for await(a of b);",
        "const a=await b,c=()=>{d}",
        "if(await a)b",
        "async()=>{await a}",
        "a<!--b",
        "a-->b",
        "#!a\nb",
        "'use strict';a",
        "this;()=>{this}",
        "function a(){}{function a(){}}",
        "{function a(){}}{let a}",
        "var a;var a",
        "function f(){var a;function a(){}}",
        "let async;async;a",
        "a=function(){return new.target}",
    ];

    /// Those that are no modules, though some are scripts.
    const WRONG_MODULES: &[&str] = &[
        "with(a)b",
        "010",
        "var let",
        "a=await",
        "var await",
        "let await",
        "function await(){}",
        "a=function await(){}",
        "class await{}",
        "a=class await{}",
        "function f(){await}",
        "function f(){await a}",
        "function f(){var await}",
        "function f(await){}",
        "()=>{await a}",
        "()=>{await}",
        "()=>await a",
        "await=>1",
        "(a=await b)=>1",
        "({await})",
        "({await}=a)",
        "await:a",
        "class a{b=await}",
        "class a{static{await}}",
        "function f(){for await(a of b);}",
        "a\n-->b",
        "<!--a",
        "-->a",
        "return",
        "super.a",
        "new.target",
        "()=>{new.target}",
        "yield",
        "arguments=1",
        "function a(){}function a(){}",
        "function a(){}var a",
        "var a;function a(){}",
        "let a;function a(){}",
        "import a from 'b';let a",
        "import a from 'b';var a",
        "import a from 'b';function a(){}",
        "import a,{a} from 'b'",
        "import {a,a} from 'b'",
        "import {if} from 'a'",
        "import {a as if} from 'a'",
        "import {a as} from 'a'",
        "import {eval} from 'a'",
        "import {await} from 'a'",
        "import {a as await} from 'a'",
        "import {'a'} from 'b'",
        "import {,} from 'c'",
        "import {a b} from 'c'",
        "import {a,,b} from 'c'",
        "import {a,,} from 'c'",
        "import let from 'a'",
        "import {let} from 'a'",
        "import {static} from 'a'",
        "import {yield} from 'a'",
        "import * from 'a'",
        "import a from b",
        "import a 'b'",
        "import a,from 'b'",
        "import {a}",
        "import 'a' b",
        "import a from 'b' with {c:d}",
        "import a from 'b' with {c:'d' e:'f'}",
        "import a from 'b' with {c:'d',c:'e'}",
        "{import a from 'b'}",
        "function f(){import a from 'b'}",
        "import.a",
        "import.meta=1",
        "import.met\\u0061",
        "export a",
        "export",
        "export default",
        "export {a}",
        "export {a};function f(){var a}",
        "export {a};{let a}",
        "export {if};",
        "export {if as a};",
        "export {'a' as b};var a",
        "export {a,a};var a",
        "export {a as b,c as b};var a,c",
        "export {a};export {a};var a",
        "export var a;export {a}",
        "export var a;export var a",
        "export let a,a",
        "export function a(){}export {b as a};var b",
        "export default 1;export default 2",
        "export default 1;export {a as default};var a",
        "export default function a(){}let a",
        "export default class a{}var a",
        "export default let a",
        "export default const a=1",
        "export default a b",
        "export * as a from 'b';export var a",
        "export * as a",
        "export *",
        "export {a} from b",
        "export {null}",
        "export {true as a}",
        "export {a b};var a,b",
        "export {a,,b};var a,b",
        "export {a,,};var a",
        "export {,}",
        "export {,a};var a",
        "export {a b} from 'c'",
        "export {a as b c} from 'd'",
        "export {a,,b} from 'c'",
        "export {a as} from 'b'",
        "export {null,null} from 'a'",
        "export * \\u0061s a from 'b'",
        "export {a \\u0061s b} from 'c'",
        "import {null} from 'a'",
        "import {a as true} from 'b'",
        "import null from 'a'",
        "import * as false from 'a'",
        "import 'a' w\\u0069th {}",
        "import '\\1'",
        "import a from '\\01'",
        "export * from '\\1'",
        "export {a} from '\\8'",
        "import a from 'b' with {'\\1':'c'}",
        "import a from 'b' with {c:'\\1'}",
        "export if(a)b",
        "export async a",
        "export function(){}",
        "export class{}",
        "{export var a}",
        "function f(){export var a}",
        "function f(){let a;let a}",
        "class a{b(){this.#c}}",
        "function f(){'use strict';010}",
    ];

    /// Bodies of functions that the check takes.
    const RIGHT_BODIES: &[&str] = &[
        "return",
        "return a",
        "return function(){return b}",
        "'use strict';return()=>{this}",
        "return new.target",
        "arguments",
        "var a;return{b(){a}}",
        "function a(){}function a(){}var a",
        "if(a)return\nb",
        "let await;await",
    ];

    /// Those that are none.
    const WRONG_BODIES: &[&str] = &[
        "}",
        "}{",
        "return}",
        "super.a",
        "super()",
        "return import.meta",
        "break",
        "let a;let a",
        "let a;function a(){}",
        "'use strict';with(a)b",
        "this.#a",
        "await a",
        "import a from 'b'",
        "function f(){let a;var a}",
    ];

    const RIGHT: &[&str] = &[
        "async(a,b)",
        "async\n(a)",
        "async()",
        "({async a(){(a=yield)=>{}}})",
        "({async a(){yield/1}})",
        "({async a(){var yield}})",
        "({async a(){yield=1}})",
        "({async a(){(yield)=>1}})",
        "[()=>{}]/a",
        "((()=>{}))/a",
        "if(a)b\n;else c",
        "if(a)var b\n;else c",
        "do a\n;while(b)",
        "if(a)while(b)c\n;else d",
        "(()=>{})/a",
        "({a:()=>{}})/b/c",
        "(()=>{})\n/a/b",
        "'a'\n;'b'\n;c",
        "'use strict'\n;a",
        "a\n;b",
        "",
        "'a'\n;b",
        "'use strict'\n;(()=>{})()",
        "a",
        "a\nb",
        "a;b",
        "var a=1,b;let c;const d=2",
        "if(a)b;else c",
        "a?b:c?d:e",
        "(a,b)",
        "a=b=c",
        "()=>1",
        "(a,)=>1",
        "(...a)=>1",
        "a=>b=>c",
        "(a,b=1,{c,d:[e]={}},...f)=>{}",
        "async a=>await a",
        "async(a)=>{await a}",
        "async function a(){for await(b of c);}",
        "({a=1})=>a",
        "({a=1}={})",
        "[a,b.c,...d]=e",
        "({a,b:c.d,...e}=f)",
        "[a=1]=b",
        "(a)=1",
        "(a.b)=1",
        "a/b/c",
        "a=/b/g",
        "`a${b}c${`d${e}`}`",
        "a`\\u`",
        "function a(){return}",
        "function*a(){yield;yield a;yield*b}",
        "class a extends b{constructor(){super();super.c}static d=1;#e;get f(){return this.#e}static{}}",
        "class a{'constructor'(){}static async*b(){}get(){}set(){}static(){}async(){}}",
        "class a{#b;c(){return #b in this}}",
        "a:for(;;){continue a;break a}",
        "a:b:while(1)continue a",
        "for(var a in b);",
        "for(let a of b);",
        "for(const[a,b]of c);",
        "for(a.b in c);",
        "for([a]of b);",
        "for(let a=0,b=1;a<b;a++);",
        "for(var a=1 in b);",
        "try{}catch{}",
        "try{}catch(a){var a}finally{}",
        "switch(a){case 1:case 2:break;default:}",
        "do a;while(b)c",
        "a\n++b",
        "a++\nb",
        "new a",
        "new a.b(c).d",
        "new new a(b)(c)",
        "a?.b?.[c]?.(d)",
        "a?.5:1",
        "a??b",
        "(a||b)??c",
        "a**b**c",
        "(-a)**b",
        "typeof a in b",
        "var yield,let,static,async,of,get,set,await",
        "let\na",
        "var{a,b:c,...d}=e",
        "function a(b,b){}",
        "{function a(){}function a(){}}",
        "a={get b(){},set b(c){},async d(){},*e(){},async*f(){},[g]:1,'h':2,3:4}",
        "a={get:1,set,async,await:2,if:3,new(){}}",
        "a.if.class",
        "'use strict';a",
        "0x1f;0b1;0o7;1_000;.5;5.;1e3;1n;017",
        "import('a')",
        "a.\u{91c}\u{928}\u{94d}\u{92e}",
        "class a{#b;c(){delete this.#b.d}}",
        "a:function b(){}",
        "while(1){a:function b(){}}",
        "class a{#b;c(){class d extends this.#b{}}}",
        "<!-- a\nb\n--> c",
        "if(a)function b(){}",
        "var a;var a;function a(){}",
        "\\u0061=1",
        "function a(){new.target;()=>new.target}",
        "a={__proto__:1,'b':2}",
        "x=async function(){}",
        "for(async of=>1;;);",
        "let of=1",
        "for(let of of a);",
        "a=b\n/c/d",
        "a={}/1",
        "(function(){})()",
        "!function(){}()",
        "a=function b(){}",
        "return_",
        "a=yield=>1",
        "a=>{}\nb",
        "\"\\0\"",
        "a\u{2028}b",
        "x={a:1}.b",
        "a<b>c",
        "if(a);else;",
        "var a=b=>c,d",
        "(a={b:1})",
        "((a))=1",
        "delete a",
        "delete a.b",
        "a=b?(c,d):e=>f",
        "a?(b):c=>d",
        "x=async.b;async[1];async=1;(async);f(async,1)",
        "a={async};var{async:b}=a",
        "function a({b=1,c:[d,...e]},...{length:f}){}",
        "function*a(){const b=yield*c,d=yield;yield[b]=d}",
        "async function*a(){for await(const b of c)yield await b}",
        "class a extends(b,c){static#d=1;static get e(){return a.#d}'f'=2;3=4;[g]=5}",
        "class a{constructor(){this.b=()=>super.c}get d(){return super['e']}}",
        "class a{static{var b=1;{let c=b}}static async=1;static static(){}}",
        "for(const a in b)for(var c of d)continue;",
        "for(var a=0,b;;)if(a)break;else continue",
        "a:{b:for(;;){if(c)continue b;else break a}}",
        "switch(a){case b:{let c}default:let c;case d:function e(){}}",
        "try{a()}catch({b,c:[d]}){let e=b}finally{f}",
        "x=a?.[b].c?.(d)?.e",
        "x=a??(b||c&&d)",
        "({[a]:b,[c]:d.e,1:f,2:g[h],'i':j=k,'l':[m]}=n)",
        "x=`a${b?`c${d}`:''}e`.f",
        "x=/[/]\\/(?<a>b)/giu.test(c)",
        "x=a/b/c+/d/.e",
        "x=void typeof!-+~a--",
        "x=new(a.b())(c),new a.b.c`d`(e)",
        "if(a)b\nelse c",
        "do;while(a)b",
        "x={'a':1,2:3,[b]:4,...c,d(){},get e(){return 1},set e(f){},async*g(){},async h(){},*i(){}}",
        "var a=function b(c){return c?b(c-1):arguments.length}",
        "(async()=>{await a;for await(const b of c);})()",
        "(a,b)=>({c:a,...b})",
        "a=async(b,{c}={},...d)=>{await b}",
        "function a(b=()=>{},c=class{d(){}}){'x';'y'}",
        "function a(){'use strict';return this}",
        "new async(a)",
        "a||=b;a&&=c;a??=d;a**=e;a>>>=f",
        "[a,,b=1,[c]=[],{d,e:f=2}]=g",
        "({a:b.c,[d]:e[f],g=1,...h.i}=j)",
        "var{a=1,b:{c}={},...d}=e,[f,,g=1,...h]=i",
        "class a{'c\\u006fnstructo'=1;'constructor\\n'=1;'x\\\ny'=2}",
        "a={'\\u00e9':1,'\\x41':2,'\\\n':3,'\\n':4}",
        "class a extends b{constructor(){new super.c;new super.d()}}",
        "class a extends b{constructor(){super(),this.c}}",
        "if(a)b;\nelse c",
        "if(a)b\n;c",
        "do a;\nwhile(b)\n;c",
        "'use strict'\na\n;b",
        "a((b)=>{c})/d",
        "(a=>b)/c",
        "[a]/b",
        "(()=>{},a)/b",
        "switch(a){case b=>1:c}",
        "let c;switch(a){case b=>1:let d}",
        "function f(){let b;switch(a){case b=>1:}}",
        "()=>{let b;switch(a){case b=>1:}}",
        "let b;function f(){switch(a){case b=>1:}}",
        "let b;()=>{switch(a){case b=>1:}}",
        "let b;switch(a){case 1:c(b=>1)}",
        "let b;switch(b=>1){}",
        "function b(){}switch(a){case b=>1:}",
        "switch(a){case b:let c}",
        "class a{static arguments(){}}",
        "class a{static{function b(){}function c(){}var d}}",
        "class a{#a;m(){#a in b&&c in d;#a in b==c}}",
        "({[a]:b})=>1",
        "function f({[a]:b=1,1:[c]}){}",
        "({'a':b=1,c:[d]})=>1",
        "(a,b=({[c]:d})=>1)=>{}",
        "class a{get #b(){}set #b(c){}static #c;m(){class d{#b;e(){this.#b;this.#c}}this.#b}}",
        "class a{m(){this.#b}#b}",
        "a:b:c:for(;;){continue a;continue b}",
        "class of{}",
        "a.using;a={using:1}",
        "\\u0061b:for(;;)break \\u0061b",
        "let a=1\n,b=2",
        "function a(){const b=1\n,c=2}",
        "switch(a){case b=>1:let b}",
        "switch(a){case{c(b){}}:let b}",
        "let b;switch(a){case b=>1:}",
        "for(let b of a)switch(a){case b=>1:}",
        "{switch(a){case b=>1:}let b}",
        "try{}catch([b]){switch(a){case b=>1:}}",
        "{function b(){}switch(a){case b=>1:}}",
        "class c{static{function b(){}switch(a){case b=>1:}}}",
        "{let b;switch(a){case function(){var b}:}}",
        "{let b;switch(a){case function(){function b(){}}:}}",
        "{let b;switch(a){case()=>{c=>{};switch(a){case b=>1:}}:}}",
    ];

    /// Right, and Boa's parser refuses them, but the check takes them. In a function that waits the error
    /// comes at the call. Without the check the whole script fails. No such script is known.
    const PARSER_REFUSES: &[&str] = &[];

    /// Right, and Boa's parser refuses them. The check refuses them too.
    const NOT_TAKEN: &[&str] = &[];

    /// Right, and the check refuses them although the parser takes them. Rare, and it costs only time.
    const TOO_CAREFUL: &[&str] = &[
        "a()=1",
        "a()+=1",
        "a()++",
        "++a()",
        "for(a() of b);",
        "for(a() in b);",
        "for(l\\u0065t of b);",
        "x=of=>1",
        "[(a)]=1",
        "[...(a)]=1",
        "[(a.b)]=1",
        "({a:(b)}=1)",
        "({...(a)}=1)",
        "for([(a)]of b);",
        "await/1",
        "x=function let(){}",
        "async let=>1",
        "({__proto__:a,__proto__:b})=>1",
        "[{__proto__:a,__proto__:b}]=1",
        "({a:{__proto__:a,__proto__:b}}=1)",
        "class a extends b{'c\\u006fnstructor'(){super()}}",
        "class a{'c\\u006fnstructor'(){}}",
        "let=1;let.a",
        "x=let",
        "for(let in a);",
        "({__proto__:a,__proto__:b}=c)",
        "a.\\u0069f",
        "class a{b=await}",
        "class a{arguments=1}",
        "using",
        "using=1",
        "using(a)",
        "using[a]",
        "using\na",
        "for(using of a);",
        "for(using of of);",
        "for(using x of y);",
        "for(using of=null;;)break",
        "async function f(){for(await using x of y);}",
        "async function f(){for await(using x of y);}",
        "async function f(){for await(await using of of y);}",
        "async function f(){await using[a]}",
        "x=function using(){}",
        "async",
        "async/1",
        "x=async=>1",
        "of:a",
        "async:a",
        "async async=>1",
        "class a{static async\nb(){}}",
        "class a{async\nb(){}}",
        "({[a]:[b]}=c)",
        "({[a]:{b}}=c)",
        "({[a]:b=1}=c)",
        "({1:[b]}=c)",
        "({1:b=1}=c)",
        "class a{arguments=()=>{}}",
        "class a{'arguments'=()=>{}}",
        "class a{static{function b(){}function b(){}}}",
        "class a{static{var b;function b(){}}}",
        "class a{static{function b(){}var b}}",
        "class a extends b{constructor(){super().c}}",
        "class a extends b{constructor(){super()()}}",
        "class a extends b{constructor(){super()`a`}}",
        "class a extends b{constructor(){super()[c]}}",
        "x=class of{}",
        "x=class async{}",
        "function*f(){yield/=/}",
        "class a{#a;m(){#a in b in c}}",
        "class a{#a;m(){#a in b<c}}",
        "class a{#a;m(){#a in b instanceof c}}",
        "({[a]:b=1})=>1",
        "({[a]:[b]})=>1",
        "({1:b=1})=>1",
        "l\\u0065t:a",
        "\\u0061sync:a",
        "\\u0061sync/a",
        "class a{st\\u0061tic\nb}",
        "class a{\\u0061sync\nb(){}}",
        "async function f(){class a{b=await}}",
        "async function f(){class a{b=\\u0061wait}}",
        "-->a",
        "#!a\n-->b",
    ];

    const WRONG: &[&str] = &[
        "([(a)])=>1",
        "([(a)=1])=>1",
        "({a:(b)=1})=>1",
        "((a)=1)=>1",
        "async(a)\n=>1",
        "async(...a,)=>1",
        "async(await)=>1",
        "async(w+=1)=>1",
        "(w+=1)=>1",
        "({__proto__:1,__proto__:2})",
        "x=function let(){'use strict'}",
        "let=>{'use strict'}",
        "({async a(){yield 1}})",
        "class A{async a(){yield}}",
        "for(using a=null,b;;)break",
        "for(using x in y);",
        "for(using x of y,z);",
        "for(using x=1 of y);",
        "for(using x,y of z);",
        "for(using x;;);",
        "for(using{a}of y);",
        "for(using of of y);",
        "for(using x of y){var x}",
        "for(using let of y);",
        "for(using\nx of y);",
        "for(await using x of y);",
        "async function f(){for(await using x in y);}",
        "async function f(){for(await\nusing x of y);}",
        "async function f(){for(await using a=null,b;;)break}",
        "using a=null",
        "function f(){using a=null}",
        "()=>{using a=null}",
        "class a{static{using b=null}}",
        "async function f(){await using a=null}",
        "'a'\n;'use strict';017",
        "'a'\n;'use strict'\n;with(a)b",
        "if(a)b\n;;else c",
        "do a\n;;while(b)",
        "()=>{}/a",
        "()=>{}/a/b",
        "[()=>{}/a]",
        "(",
        ")",
        "a b",
        "{",
        "}",
        "a=",
        "1=2",
        "a+b=c",
        "({a=1})",
        "({a=1}).b",
        "[{a=1}]",
        "f({a=1})",
        "()",
        "(a,)",
        "(...a)",
        "()+1",
        "a+()=>1",
        "a||b=>c",
        "(a)\n=>b",
        "({a})=1",
        "([a])=1",
        "({a:1})=1",
        "[...a,b]=c",
        "(a,a)=>1",
        "(a.b)=>1",
        "((a))=>1",
        "let a;let a",
        "let a;var a",
        "var a;let a",
        "let a;{var a}",
        "{var a}let a",
        "function a(b){let b}",
        "try{}catch(a){let a}",
        "try{}catch([a]){var a}",
        "const a",
        "let[a]",
        "let let",
        "return",
        "break",
        "continue",
        "a:break b",
        "a:{continue a}",
        "a:a:1",
        "function a(){break}",
        "while(1)function a(){}",
        "if(a)let b",
        "if(a)class b{}",
        "for(let a,b of c);",
        "for(a=1 of b);",
        "for(let a=1 of b);",
        "for(let of a);",
        "for(async of a);",
        "for(;;",
        "try{}",
        "switch(a){default:default:}",
        "throw\na",
        "a\n?.`b`",
        "a?.b=1",
        "new a?.b",
        "a??b||c",
        "a&&b??c",
        "a??(b||c)&&d",
        "-a**b",
        "a++++",
        "++a++",
        "a++b",
        "'a",
        "'a\nb'",
        "`a",
        "/a",
        "/a/gg",
        "/a/x",
        "0x",
        "1__0",
        "1_",
        "3a",
        "08n",
        "'\\x1'",
        "'\\u{110000}'",
        "`\\1`",
        "'use strict';017",
        "'use strict';'\\1'",
        "'use strict';with(a);",
        "'use strict';eval=1",
        "'use strict';var public",
        "'use strict';delete a",
        "'use strict';function a(b,b){}",
        "function a(b,b){'use strict'}",
        "function eval(){'use strict'}",
        "function a(b=1){'use strict'}",
        "function a(b,b=1){}",
        "'use strict';if(a)function b(){}",
        "'use strict';{function a(){}function a(){}}",
        "super.a",
        "super()",
        "function a(){super.b}",
        "class a{constructor(){super()}}",
        "new.target",
        "class a{constructor(){}constructor(){}}",
        "class a{get constructor(){}}",
        "class a{static prototype(){}}",
        "class a{b(){this.#c}}",
        "class a{#b;#b}",
        "a.#b",
        "class a{#constructor}",
        "class{}",
        "class a{b=arguments}",
        "function*a(){yield=1}",
        "function*a(b=yield){}",
        "async function a(){await=1}",
        "async(a=await b)=>1",
        "function*a(){function yield(){}var yield}",
        "a={get b(c){}}",
        "a={set b(){}}",
        "a={b c}",
        "a={if}",
        "a={__proto__:1,'__proto__':2}",
        "a={get b:1}",
        "import a from 'b'",
        "export default a",
        "enum a",
        "var if",
        "a={}}",
        "@",
        "a?b",
        "a?b:",
        "do a while(b)",
        "async function*a(){for await(b in c);}",
        "/*",
        "v\\u0061r a",
        "while(1)a:function b(){}",
        "if(1)a:b:function c(){}",
        "with(a)b:function c(){}",
        "class a{#b;c(){delete this.#b}}",
        "class a{#b;c(){delete((this?.a.#b))}}",
        "'use strict';delete((a))",
        "class a extends b.#c{#c}",
        "/(/",
        "/(?<a/u",
        "/a\u{2028}/",
        "\u{200C}a",
        "\\u200Da",
        "a\u{180E}b",
        "class a extends b,c{}",
        "x=>{}()",
        "x=>{}||1",
        "`${a",
        "`${a b}`",
        "a=>{}=1",
        "for(var a of b,c);",
        "class a{#1}",
        "class a{#\u{a0}=1}",
        "\\x0061=1",
        "\u{85}a",
        "/a\\\n/",
        "/a/uv",
        "/a/\\u0067",
        "if(a)function*b(){}",
        "a={set b(...c){}}",
        "'use strict';a={017:1}",
        "a?.b`c`",
        "a={g\\u0065t b(){}}",
        "new import(a)",
        "class a{'c\\u006fnstructor'=1}",
        "class a{'c\\x6fnstructor'=1}",
        "class a{'con\\\nstructor'=1}",
        "class a{'\\constructor'=1}",
        "class a{'c\\u{6f}nstructor'(){}constructor(){}}",
        "class a{static 'pr\\u006ftotype'(){}}",
        "({__proto__:1,'__pr\\u006fto__':2})",
        "({'__prot\\\no__':1,\"__proto__\":2})",
        "class a extends b{constructor(){new super()}}",
        "class a extends b{constructor(){new super().c}}",
        "class a extends b{constructor(){()=>new super()}}",
        "({set a(b,){}})",
        "class a{set b(c,){}}",
        "class a{get #b(){}get #b(){}}",
        "class a{get #b(){}static set #b(c){}}",
        "class a{get #b(){}set #b(c){}#b}",
        "class a{m(){class c{#b}this.#b}}",
        "((a=1))=>1",
        "async((a=1))=>1",
        "(a+=1)=>1",
        "({a}=1, (b))=>1",
        "([a+=1])=>1",
        "for(([a]) of b);",
        "for(([a])of b);",
        "for(({a}) of b);",
        "for(([a]) in b);",
        "for((([a])) of b);",
        "async function f(){for await(([a]) of b);}",
        "'use strict';[eval]=[]",
        "'use strict';({a:eval}=1)",
        "'use strict';[...eval]=[]",
        "'use strict';({...arguments}=1)",
        "'use strict';({arguments}=1)",
        "'use strict';for([eval] of x);",
        "'use strict';for({a:arguments} in x);",
        "'use strict';[[eval]]=[]",
        "'use strict';({a:arguments})=>1",
        "class c{[[eval]=[]]=1}",
        "'use strict';({a:arguments}=1)",
        "function let(){'use strict'}",
        "a=async\nfunction let(){'use strict'}",
        "function static(){'use strict'}",
        "function yield(){'use strict'}",
        "async function let(){'use strict'}",
        "function* let(){'use strict'}",
        "function f(let){'use strict'}",
        "function f(static){'use strict'}",
        "function f(yield){'use strict'}",
        "x=function(let){'use strict'}",
        "x=async function(static){'use strict'}",
        "x=function*(package){'use strict'}",
        "async function* f(static){'use strict'}",
        "x=async function*(interface){'use strict'}",
        "(let)=>{'use strict'}",
        "(eval)=>{'use strict'}",
        "(yield)=>{'use strict'}",
        "(static)=>{'use strict'}",
        "(a,implements)=>{'use strict'}",
        "x={m(let){'use strict'}}",
        "x={set a(static){'use strict'}}",
        "x={*m(let){'use strict'}}",
        "x={async m(let){'use strict'}}",
        "x={async*m(let){'use strict'}}",
        "'use strict'\n010",
        "'use strict'\n09",
        "'use strict'//c\n010",
        "'use strict'\n'\\1'",
        "function f(){'use strict'\n010}",
        "function f(){'use strict'\n'\\01'}",
        "function f(){'use strict'\n'\\8'}",
        "function f(){'a'\n'use strict'\n010}",
        "x=()=>{'use strict'\n010}",
        "x={m(){'use strict'\n010}}",
        "'use strict';class c{010(){}}",
        "'use strict';class c{'\\1'(){}}",
        "'use strict';class c{static 010=1}",
        "'use strict';class c{09(){}}",
        "function f(){'use strict';x=class{010(){}}}",
        "'use strict';class c extends (010){}",
        "for(v\\u0061r a;;);",
        "for(v\\u0061r a of b);",
        "for(v\\u0061r a in b);",
        "for(v\\u0061r [a] of b);",
        "for(let.a of b);",
        "for(let.b of a);",
        "for(let().a of b);",
        "for(let.a of\nb);",
        "async function f(){for await(let.a of b);}",
        "function*g(){async(a=yield)=>1}",
        "function*g(){async([a=yield])=>1}",
        "async function*g(){async(a=yield)=>1}",
        "class c{static y=await}",
        "x=class{static y=await}",
        "async(x=class{static y=await})",
        "class c{static y=await+1}",
        "class c{static y={await}}",
        "class c{static y=(await)=>1}",
        "class c{static y=await=>1}",
        "class c{static #a=await}",
        "class c{static y=[await]}",
        "async function f(){class c{static y=await}}",
        "class c{static y=function(){}; static z=await}",
        "let\n/a/.x",
        "let\n/a/",
        "new a?.()",
        "new a?.b()",
    ];

    fn parser_takes(text: &str) -> bool {
        parser_takes_as(SCRIPT, text)
    }

    fn parser_takes_as(goal: Goal, text: &str) -> bool {
        let mut parser = Parser::new(Source::from_bytes(text));
        let interner = &mut Interner::default();
        let scope = Scope::new_global();
        match goal {
            Goal::Script { .. } => parser.parse_script(&scope, interner).is_ok(),
            Goal::Module => parser.parse_module(&scope, interner).is_ok(),
            Goal::Body {
                generator,
                asynchronous,
            } => parser
                .parse_function_body(interner, generator, asynchronous)
                .is_ok(),
        }
    }

    const BODY: Goal = Goal::Body {
        generator: false,
        asynchronous: false,
    };

    #[test]
    fn modules_and_bodies_are_accepted_and_errors_in_them_are_found() {
        let mut wrong = Vec::new();
        for (goal, wanted, list) in [
            (Goal::Module, true, RIGHT_MODULES),
            (Goal::Module, false, WRONG_MODULES),
            (BODY, true, RIGHT_BODIES),
            (BODY, false, WRONG_BODIES),
        ] {
            for text in list {
                let check = Checker::new(text.as_bytes()).check(goal).is_ok();
                // `super` and private names in the body of a function are looked for by `Function` itself.
                let parser = if text.contains("super") || text.contains("this.#a") {
                    wanted
                } else {
                    parser_takes_as(goal, text)
                };
                if (check, parser) != (wanted, wanted) {
                    wrong.push(format!("{goal:?} {text:?}: check {check}, parser {parser}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// `yield` and `await` are operators in the body of a generator or an async function, and names or
    /// errors in others.
    #[test]
    fn the_kind_of_a_body_counts() {
        for (text, plain, generating, waiting) in [
            ("yield a", false, true, false),
            ("await a", false, false, true),
            ("var yield", true, false, true),
            ("var await", true, true, false),
            ("for await(a of b);", false, false, true),
        ] {
            for (generator, asynchronous, wanted) in [
                (false, false, plain),
                (true, false, generating),
                (false, true, waiting),
            ] {
                let goal = Goal::Body {
                    generator,
                    asynchronous,
                };
                let check = Checker::new(text.as_bytes()).check(goal).is_ok();
                let parser = parser_takes_as(goal, text);
                assert_eq!((check, parser), (wanted, wanted), "{goal:?} {text}");
            }
        }
    }

    /// An `eval` in the body itself can add variables to it, so the functions in it do not wait.
    #[test]
    fn an_eval_in_a_body_counts_for_all_functions_in_it() {
        for (text, wanted) in [
            ("eval(a);return()=>{b}", false),
            ("return()=>{b}", true),
            ("'use strict';eval(a);return()=>{b}", true),
            ("function f(){eval(a)}return()=>{b}", true),
        ] {
            let units: Vec<u16> = text.encode_utf16().collect();
            let table = super::functions(&units, BODY, 0).expect(text);
            let last = table.functions().last().expect(text);
            assert_eq!(last.can_wait(), wanted, "{text}");
        }
    }

    #[test]
    fn utf8_is_what_the_standard_library_makes() {
        let mut texts = vec![Vec::new()];
        for before in 0..=130 {
            for middle in [
                &[][..],
                &[0x7F],
                &[0x80],
                &[0xE9],
                &[0x2028],
                &[0xD83D, 0xDE00],
                &[0xD83D],
                &[0xDE00],
                &[0xD83D, 0xD83D, 0xDE00],
                &[0xD83D, 0xDE00, 0xDE00],
            ] {
                for after in [0, 1, 70] {
                    texts.push([&vec![0x61; before][..], middle, &vec![0x62; after]].concat());
                }
            }
        }
        for text in &texts {
            assert_eq!(
                super::utf8(text),
                String::from_utf16(text).ok(),
                "{text:x?}"
            );
        }
    }

    #[test]
    fn scripts_are_accepted() {
        fn wrong<'a>(list: &[&'a str], wanted: (bool, bool)) -> Vec<(&'a str, bool, bool)> {
            list.iter()
                .map(|text| (*text, good(text), parser_takes(text)))
                .filter(|(_, check, parser)| (*check, *parser) != wanted)
                .collect()
        }
        // Each entry: the script, whether the check takes it, whether the parser does.
        assert_eq!(wrong(RIGHT, (true, true)), []);
        assert_eq!(wrong(PARSER_REFUSES, (true, false)), []);
        assert_eq!(wrong(NOT_TAKEN, (false, false)), []);
        assert_eq!(wrong(TOO_CAREFUL, (false, true)), []);
    }

    #[test]
    fn errors_are_found() {
        for text in WRONG {
            assert!(!good(text), "{text}");
            assert!(!parser_takes(text), "{text}");
        }
    }

    /// What the check accepts the parser accepts too: otherwise an error would come at a call and not
    /// before the script runs. A script of `PARSER_REFUSES` would be right, and is not in here. Every script of
    /// the other lists, with one piece removed, doubled or replaced.
    #[test]
    fn the_parser_accepts_what_the_check_accepts() {
        const OTHERS: &[&str] = &[
            "a",
            "(",
            ")",
            "{",
            "}",
            "[",
            "]",
            ",",
            ";",
            ":",
            "=",
            "=>",
            "+",
            "**",
            "??",
            "?.",
            "...",
            "/",
            "`",
            "1",
            "'b'",
            "\n",
            " in ",
            " of ",
            " async ",
            " await ",
            " yield ",
            " let ",
            " var ",
            " const ",
            " function ",
            " class ",
            " new ",
            " super ",
            " this ",
            " eval ",
            " arguments ",
            " static ",
            " get ",
            " delete ",
            " typeof ",
            " return ",
            " break ",
            " if(a) ",
            " else ",
            "'use strict';",
            "#b",
            "{a=1}",
            "\n;",
            " using ",
            " set ",
            " extends ",
            " super()",
            "-->",
            "()=>{}",
            "l\\u0065t ",
            "\\u0061sync ",
            "\\u0061wait ",
            "st\\u0061tic ",
            "'c\\u006fnstructor'",
            "'pr\\u006ftotype'",
            "'__pr\\u006fto__'",
            "__proto__",
        ];
        const MODULE_WORDS: &[&str] = &[
            "import ",
            "export ",
            "default ",
            "import a from 'b';",
            "export{a};",
            "export default ",
            " from 'a'",
            " as b",
            "import.meta",
            "with{a:'b'}",
            "*",
            "<!--",
        ];
        let mut wrong = Vec::new();
        let mut accepted = 0;
        let scripts = [RIGHT, NOT_TAKEN, TOO_CAREFUL, WRONG]
            .into_iter()
            .flatten()
            .map(|text| (SCRIPT, text));
        let modules = [RIGHT_MODULES, WRONG_MODULES, RIGHT]
            .into_iter()
            .flatten()
            .map(|text| (Goal::Module, text));
        let bodies = [RIGHT_BODIES, WRONG_BODIES]
            .into_iter()
            .flatten()
            .filter(|text| !text.contains("super") && !text.contains('#'))
            .map(|text| (BODY, text));
        for (goal, text) in scripts.chain(modules).chain(bodies) {
            let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '#' | '\\');
            let mut pieces: Vec<&str> = Vec::new();
            let mut start = 0;
            for (at, c) in text.char_indices().skip(1) {
                if !(word(c) && text[start..at].ends_with(word)) {
                    pieces.push(&text[start..at]);
                    start = at;
                }
            }
            pieces.push(&text[start..]);
            for at in 0..pieces.len() {
                let (before, after) = (pieces[..at].concat(), pieces[at + 1..].concat());
                let doubled = format!("{0} {0}", pieces[at]);
                let more = if goal == Goal::Module {
                    MODULE_WORDS
                } else {
                    &[]
                };
                for piece in ["", &doubled].iter().chain(OTHERS).chain(more) {
                    // Looked for by `Function` itself.
                    if goal == BODY && (piece.contains("super") || piece.contains('#')) {
                        continue;
                    }
                    let changed = format!("{before}{piece}{after}");
                    if Checker::new(changed.as_bytes()).check(goal).is_ok() {
                        accepted += 1;
                        if !parser_takes_as(goal, &changed) {
                            wrong.push(format!("{goal:?} {changed:?}"));
                        }
                    }
                }
            }
        }
        wrong.sort();
        wrong.dedup();
        assert!(accepted > 1000, "only {accepted} scripts were compared");
        assert!(
            wrong.is_empty(),
            "the parser refuses {}:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    /// No script can end the process by its nesting: the check gives up, on a small stack too.
    #[test]
    fn deep_nesting_is_refused() {
        let check = || {
            for (open, middle, close) in [
                ("(", "a", ")"),
                ("[", "", "]"),
                ("{", "", "}"),
                ("a={b:", "1", "}"),
                ("!", "a", ""),
                ("- ", "a", ""),
                ("a**", "a", ""),
                ("a=>", "a", ""),
                ("a=", "a", ""),
                ("a?b:", "c", ""),
                ("a?", "b", ":c"),
                ("new ", "a", ""),
                ("a(", "", ")"),
                ("a[", "b", "]"),
                ("`${", "a", "}`"),
                ("if(a)", "b", ""),
                ("if(a);else ", "b", ""),
                ("while(a)", "b", ""),
                ("do ", "a", ";while(b)"),
                ("with(a)", "b", ""),
                ("try{", "", "}finally{}"),
                ("switch(a){case b:", "", "}"),
                ("function a(){", "", "}"),
                ("()=>{", "", "}"),
                ("(function(){", "", "})()"),
                ("class a{b(){", "", "}}"),
                ("class a{static{", "", "}}"),
                ("(class extends ", "a", "{})"),
                ("class a extends class b extends ", "c", "{}{}"),
                ("a={b(){", "", "}}"),
                ("(a=", "1", ")=>1"),
                ("async(a=", "1", ")=>1"),
            ] {
                let text = |levels| open.repeat(levels) + middle + &close.repeat(levels);
                assert!(good(&text(4)), "{}", text(4));
                assert!(!good(&text(20_000)), "{open}");
            }
            let text = |levels| format!("function*a(){{{}b}}", "yield ".repeat(levels));
            assert!(good(&text(4)));
            assert!(!good(&text(500_000)), "yield");
            for (open, close) in [("[", "]"), ("{b:", "}")] {
                let text = |n| format!("var {}a{}=c", open.repeat(n), close.repeat(n));
                assert!(good(&text(4)), "{}", text(4));
                assert!(!good(&text(20_000)), "{open}");
            }
        };
        // Calls `f` with no more than `most` bytes of the stack left. A thread of that size would not
        // do: it may be given the larger stack of a thread that has ended.
        fn with_left(most: usize, f: &dyn Fn()) {
            let used = std::hint::black_box([0_u8; 4096]);
            if boa_ast::stack::remaining().is_some_and(|left| left > most) {
                with_left(most, f);
            } else {
                f();
            }
            std::hint::black_box(used);
        }
        // The second time less is left than the check may take.
        for most in [usize::MAX, 384 * 1024] {
            std::thread::Builder::new()
                .stack_size(1024 * 1024)
                .spawn(move || with_left(most, &check))
                .expect("a thread")
                .join()
                .expect("no error");
        }
    }

    /// A long list of alternatives is as deep as it is long in `regress`.
    #[test]
    fn a_large_pattern_is_checked_on_a_stack_of_its_own() {
        std::thread::Builder::new()
            .stack_size(1024 * 1024)
            .spawn(|| {
                assert!(good(&format!("/{}/", "a|".repeat(100_000))));
                assert!(!good(&format!("/{}/", "|".repeat(1 << 19))));
            })
            .expect("a thread")
            .join()
            .expect("no error");
    }

    /// An arrow function in the parameters of an arrow function is read twice, and what is in it four times.
    #[test]
    fn reading_again_has_a_limit() {
        for start in ["(a=", "async(a="] {
            let text = |levels| start.repeat(levels) + "1" + &")=>1".repeat(levels);
            assert!(good(&text(4)));
            let text = text(30);
            let mut checker = Checker::new(text.as_bytes());
            assert!(checker.check(SCRIPT).is_err());
            assert!(checker.again < 50 * text.len(), "{}", checker.again);
        }
        // A long function in brackets, as every bundle has it, is no reason to refuse.
        let calls = "a(b,(c)=>{d});".repeat(1000);
        assert!(good(&format!("(()=>{{{calls}}})()")));
    }

    /// Inputs that a page can make long, and that a simple search would go through again for each name.
    #[test]
    fn searches_have_a_limit() {
        let steps = |text: &str, wanted: bool| {
            let mut checker = Checker::new(text.as_bytes());
            assert_eq!(checker.check(SCRIPT).is_ok(), wanted, "{:.80}", text);
            assert!(
                checker.steps < 3 * text.len() + 2000,
                "{} steps",
                checker.steps
            );
            checker.steps
        };
        let letter = |n: usize| char::from_u32(0x5000 + n as u32).expect("a letter");
        let many = |one: &dyn Fn(usize) -> String| (0..10_000).map(one).collect::<String>();
        // Names outside ASCII, plain and with an escape, are as far apart as others.
        let far = steps(
            &many(&|n| format!("{}{}a;", letter(n % 100), letter(n / 100))),
            true,
        );
        assert!(far < 20_000, "{far}");
        let far = steps(
            &many(&|n| format!("{}\\u{{{:x}}}a;", letter(n % 100), 0x5000 + n / 100)),
            true,
        );
        assert!(far < 20_000, "{far}");
        steps(
            &format!("class a{{{}}}", many(&|n| format!("#p{n};"))),
            true,
        );
        // Read ahead once. Boa's parser would need a level of the stack for each, and so does the check.
        steps(&(many(&|n| format!("l{n}:")) + ";"), false);
        let row = (0..100).map(|n| format!("l{n}:")).collect::<String>();
        assert!(steps(&(row + ";"), true) < 1000);
        // Names after a `case`, and blocks that end after them.
        steps(
            &format!(
                "switch(a){{case({})=>1:}}{}",
                many(&|n| format!("v{n},")),
                "{}".repeat(10_000)
            ),
            true,
        );
        let text = format!(
            "switch(a){{case function(){{{}{}{}}}:}}",
            "{".repeat(50),
            many(&|n| format!("var v{n};")),
            "}".repeat(50)
        );
        steps(&text, true);
        let uses = many(&|n| format!("this.#p{n};"));
        let declared = many(&|n| format!("#p{n};"));
        steps(
            &format!(
                "class a{{{}{uses}{}{declared}}}",
                "m(){class b{".repeat(50) + "m(){",
                "}".to_owned() + &"}}".repeat(50)
            ),
            false,
        );
    }

    /// Every name of up to four letters from a small set, and longer ones that differ in one place, are
    /// different names, and each is found again.
    #[test]
    fn different_names_have_different_numbers() {
        let mut names = vec![String::new()];
        let mut from = 0;
        for _ in 0..4 {
            let to = names.len();
            for index in from..to {
                for letter in ["a", "b", "$", "\u{e9}"] {
                    names.push(format!("{}{letter}", names[index]));
                }
            }
            from = to;
        }
        for size in 5..=40 {
            for place in 0..size {
                names.push(format!(
                    "{}b{}",
                    "a".repeat(place),
                    "a".repeat(size - place - 1)
                ));
            }
            names.push("a".repeat(size));
        }
        names.remove(0);
        let text = names.join(" ");
        let text = format!("{text} {text}");
        let mut checker = Checker::new(text.as_bytes());
        for round in 0..2 {
            for (index, name) in names.iter().enumerate() {
                checker.next();
                assert!(checker.t.tok == super::Tok::Name);
                assert_eq!(checker.t.id, index as u32, "{name}, round {round}");
                let known = &checker.names[index];
                assert_eq!(checker.name_text(known), name.as_bytes());
            }
        }
        // The same name with an escape has the same number.
        let mut checker = Checker::new(br"abcdefghij \u0061bcdefghij \u0062 b \u{61}bcdefghik");
        let ids = [0; 5].map(|_| {
            checker.next();
            checker.t.id
        });
        assert_eq!(ids, [0, 0, 1, 1, 2]);
        // One letter, with something after it that belongs to the name or does not.
        let mut checker = Checker::new(b"a #a \\u0061 a\\u0062 ab a1 a.a");
        let ids = [0; 9].map(|_| {
            checker.next();
            (checker.t.tok == super::Tok::Private, checker.t.id)
        });
        let names = [
            (false, 0),
            (true, 0),
            (false, 0),
            (false, 1),
            (false, 1),
            (false, 2),
            (false, 0),
        ];
        assert_eq!(ids[..7], names);
        assert_eq!(ids[8], (false, 0));
    }

    /// Names that differ in one place only, wherever it is, do not fall on few places of the table.
    #[test]
    fn like_names_have_different_places() {
        for size in [3, 4, 7, 8, 9, 12, 16, 17, 30] {
            for place in 0..size - 2 {
                let mut text = String::new();
                for number in 0..1000_u16 {
                    let other: String = [number / 100, number / 10 % 10, number % 10]
                        .iter()
                        .map(|digit| char::from(b'k' + *digit as u8))
                        .collect();
                    text += &format!(
                        "{}{other}{} ",
                        "a".repeat(place),
                        "a".repeat(size - place - 3)
                    );
                }
                let mut checker = Checker::new(text.as_bytes());
                while checker.at + 1 < text.len() {
                    checker.next();
                }
                assert!(
                    checker.steps < 2000,
                    "{} steps for names of {size} with the difference at {place}",
                    checker.steps
                );
            }
        }
    }

    /// A word of the grammar is one each time it comes, and a name that only starts like one is not.
    #[test]
    fn words_are_known_each_time() {
        use super::Word;
        let mut checker =
            Checker::new(b"constructor let constructor constructo let lets #let instanceof");
        let words = [0; 8].map(|_| {
            checker.next();
            checker.t.word
        });
        assert_eq!(
            words,
            [
                Word::Constructor,
                Word::Let,
                Word::Constructor,
                Word::Plain,
                Word::Let,
                Word::Plain,
                Word::Let,
                Word::Instanceof,
            ]
        );
    }

    /// From its second use on, a name of one letter is found by the letter. A longer name that starts with it is
    /// another one.
    #[test]
    fn a_letter_is_one_name_each_time() {
        for longer in [
            "ab",
            "a1",
            "a$",
            "a\u{e9}",
            "a\u{200d}",
            r"a\u0062",
            r"a\u{62}",
        ] {
            let text = format!("a a {longer} a");
            let mut checker = Checker::new(text.as_bytes());
            let names = [0; 4].map(|_| {
                checker.next();
                (checker.t.id, checker.t.end)
            });
            let (first, other) = (names[0].0, names[2].0);
            let end = 4 + longer.len();
            assert_ne!(first, other, "{longer}");
            assert_eq!(
                names,
                [(first, 1), (first, 3), (other, end), (first, end + 2)],
                "{longer}"
            );
        }
    }

    /// Different names with one key, as somebody who knows how it is made can write them.
    #[test]
    fn names_with_one_key_are_refused() {
        // It is simpler to fill the table by hand than to look for such names.
        let text = "a;".repeat(2000);
        let mut checker = Checker::new(text.as_bytes());
        for start in 0..1000 {
            // Each is a longer part of the text than the one before, with the same key.
            checker.intern(7, 0, start + 1, false);
        }
        assert!(checker.steps > text.len() * 2 + 1000);
        assert!(checker.check(SCRIPT).is_err());
        // Names of one size with one key are still different names.
        let mut checker = Checker::new(b"abcdefghijkl");
        assert_ne!(
            checker.intern(7, 0, 9, false),
            checker.intern(7, 1, 9, false)
        );
        assert_eq!(checker.names.len(), 2);
        // The same where every name has an escape.
        let text = "\\u0061;".repeat(2000);
        let mut checker = Checker::new(text.as_bytes());
        checker.steps = text.len() * 2 + 1001;
        assert!(checker.check(SCRIPT).is_err());
    }

    /// Strings with an escape that are names the grammar knows.
    #[test]
    fn the_value_of_a_string_counts() {
        for (string, wanted) in [
            ("'ab'", true),
            (r"'a\u0062'", true),
            (r"'\u{61}b'", true),
            (r"'\x61\x62'", true),
            ("'a\\\nb'", true),
            ("'a\\\r\nb'", true),
            ("'a\\\u{2028}b'", true),
            (r"'\ab'", true),
            ("'a'", false),
            (r"'\x61'", false),
            (r"'a\x62c'", false),
            (r"'a\b'", false),
            (r"'a\n'", false),
            // An octal escape is not looked at.
            (r"'a\142'", true),
            (r"'c\142'", false),
        ] {
            let mut checker = Checker::new(string.as_bytes());
            checker.next();
            let (token, at) = (checker.t, checker.at);
            assert_eq!(checker.is_text(token, b"ab"), wanted, "{string}");
            assert_eq!(checker.at, at, "{string}");
        }
    }

    /// A name that is used forty functions deep is in forty lists.
    #[test]
    fn the_lists_of_names_have_a_limit() {
        let text = |names: usize| {
            let names: String = (0..names).map(|name| format!("n{name};")).collect();
            "function f(){".repeat(40) + &names + &"}".repeat(40)
        };
        assert!(good(&text(10)));
        assert!(!good(&text(400)));
    }

    /// The functions with what they take from outside, `!` for one that cannot wait.
    fn table(text: &str) -> String {
        let units: Vec<u16> = text.encode_utf16().collect();
        let table = super::functions(&units, SCRIPT, 0).expect(text);
        let list: Vec<String> = (0..table.functions().len())
            .map(|index| {
                let function = table.function(index);
                assert_eq!(units[function.open as usize], u16::from(b'{'), "{text}");
                assert_eq!(units[function.end as usize - 1], u16::from(b'}'), "{text}");
                let mut names: Vec<_> = table
                    .names_from_outside(index)
                    .map(|name| name.to_std_string_escaped())
                    .collect();
                names.sort();
                format!(
                    "{}{}",
                    if function.can_wait() { "" } else { "!" },
                    names.join(" ")
                )
            })
            .collect();
        list.join("|")
    }

    #[test]
    fn what_is_in_a_function_is_noted() {
        use super::LateFlags as Is;
        let none = Is::empty();
        for (text, wanted) in [
            ("function f(){this}", vec![Is::THIS]),
            ("function f(){()=>{this}}", vec![Is::THIS, Is::THIS]),
            ("function f(){(a=this)=>{}}", vec![Is::THIS, Is::THIS]),
            ("function f(){function g(){this}}", vec![none, Is::THIS]),
            (
                "function f(){()=>{new.target}}",
                vec![Is::NEW_TARGET, Is::NEW_TARGET],
            ),
            ("class A{m(){super.a}}", vec![Is::SUPER_PROPERTY]),
            (
                "class A extends B{constructor(){()=>{super()}}}",
                vec![Is::SUPER_CALL | Is::CONSTRUCTOR, Is::SUPER_CALL],
            ),
            // Only the function with the directive.
            (
                "function f(){'use strict';function g(){}}",
                vec![Is::STRICT, none],
            ),
        ] {
            let units: Vec<u16> = text.encode_utf16().collect();
            let table = super::functions(&units, SCRIPT, 0).expect(text);
            let found: Vec<_> = table.functions().iter().map(|one| one.flags).collect();
            assert_eq!(found, wanted, "{text}");
        }
    }

    #[test]
    fn strictness_from_outside_and_the_least_length_count() {
        let check = |text: &str, strict, least| {
            let units: Vec<u16> = text.encode_utf16().collect();
            super::functions(&units, Goal::Script { strict }, least)
                .map(|table| table.functions().len())
        };
        assert_eq!(check("with(a);", false, 0), Some(0));
        assert_eq!(check("with(a);", true, 0), None);
        let text = "function f(){}function g(){a;b;c}";
        assert_eq!(check(text, false, 0), Some(2));
        // The braces count.
        assert_eq!(check(text, false, 7), Some(1));
        assert_eq!(check(text, false, 8), Some(0));
    }

    #[test]
    fn functions_name_what_they_take_from_outside() {
        let mut wrong = Vec::new();
        for (text, wanted) in [
            ("function f(a){return a+b}", "b"),
            ("function f(){var a;a;{let b;b}b;c.d;({e,f:g})}", "b c e g"),
            ("function f(){function g(){x;y}var x}", "y|x y"),
            ("function f(a,b=()=>{a;c}){}", "a c|c"),
            // The parameter means the `x` outside, not the one of the body.
            ("function f(a=x){var x;x}", "x"),
            ("function f(a=()=>{x}){var x;()=>{x}}", "x|x|x"),
            ("x=function f(){f;g}", "g"),
            ("x=function f(){()=>{f}}", "|f"),
            ("function f(){arguments;()=>{arguments}}", "|arguments"),
            ("x=()=>{arguments}", "arguments"),
            ("function f(){try{}catch(e){e;h}e}", "e h"),
            ("function f(){for(let i of j)i;i}", "i j"),
            ("function f(){{var v}v;w}", "w"),
            ("function f(){{function g(){}g}g}", "g|"),
            ("class A{m(){A;b}}", "A b"),
            // Read as a value first and as parameters then.
            ("function f(){(a,b)=>{a;c};(a)}", "a c|c"),
            ("function f(){(a,b=function(){d})=>{a;c}}", "c d|d|c d"),
            // One name too many, `async`, only makes the variable of that name slower to reach.
            ("function f(){async(a)=>{a;c};a=>{a;d}}", "async c d|c|d"),
            ("function f(){(a,...b)=>{a;b;c}}", "c|c"),
            // A label is read as a name first.
            ("function f(){a:for(;;)break a}", "a"),
            ("function f(){return typeof g}", "g"),
            (
                "\u{e9}='\u{1F600}';function f(){\u{e9};'\u{1F600}'}function g(){h}",
                "\u{e9}|h",
            ),
            // Cannot wait.
            ("(function(){a})()", "!a"),
            ("(function(){a}).call(b)", "!a"),
            ("!function(){a}()", "!a"),
            ("(()=>{a})()", "!a"),
            ("(()=>{b=>{c};(()=>{d})})()", "!c d|c|!d"),
            ("(a=>{a})()", "!"),
            ("f(()=>{a},function(){b})", "a|b"),
            ("class A{constructor(){a}b(){c}}", "!a|c"),
            (
                "function f(){eval('a')}function g(){(0,eval)('a')}",
                "!eval|eval",
            ),
            ("function f(){(eval)('a')}", "!eval"),
            ("function f(){return{m(){return eval('a')}}}", "!eval|!eval"),
            ("function f(){class A{b=eval('a')}}", "!eval"),
            ("function f(){class A{static{eval('a')}}}", "!eval"),
            ("function f(){()=>eval('a')}", "!eval"),
            // The `eval` can add an `a` to `f`, and not to `h`.
            (
                "function f(){eval('var a');()=>{()=>{a}}}function h(){a}",
                "!a eval|!a|!a|a",
            ),
            ("function f(){()=>{a};eval?.('var a')}", "!a eval|!a"),
            ("function f(b=()=>{a},c=eval('var a')){}", "!a|!a eval"),
            ("x=>[()=>{a},eval('var a'),()=>{a}];()=>{a}", "!a|!a|a"),
            (
                "(b=()=>{a},c=eval('var a'))=>{()=>{a}};()=>{a}",
                "!a|!a eval|!a|a",
            ),
            (
                "function f(){function g(){eval('a')}function h(){a}}",
                "!a eval|!eval|a",
            ),
            (
                "function f(){{function g(){eval('a');()=>{a}}}eval('a');()=>{a}}",
                "!a eval|!a eval|!a|!a",
            ),
            // For the first function only the outer `eval` counts.
            (
                "function f(){()=>{a};function g(){eval('a');()=>{a}}eval('a')}",
                "!a eval|!a|!a eval|!a",
            ),
            // It can add nothing in strict code, and in a script only to the global object.
            (
                "function f(){'use strict';eval('var a');()=>{a}}",
                "!a eval|a",
            ),
            ("eval('var a');function f(){a}", "a"),
            // Read as a value first.
            ("((a,b)=>{eval('c');()=>{c}},()=>{c})", "!c eval|!c|c"),
        ] {
            let found = table(text);
            if found != wanted {
                wrong.push(format!("{text}: {found}, not {wanted}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
