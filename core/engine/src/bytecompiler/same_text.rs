//! The finished code of a function is kept by its text, and copied when a function with the same text is
//! called for the first time somewhere else.
//!
//! This file belongs to the topic `same-text` of the Preckster fork of Boa (see `PRECK.md`). It is not
//! part of Boa 0.22.0.
//!
//! The frames of a page run the same scripts, and different scripts of a page hold the same functions.
//! What the compiler makes of a function follows from its text, from how the code around it is read
//! (strict, in a module, ...) and from what the names mean that it takes from outside. If all of that is
//! the same, the code differs only in where things are: the places in the source, the numbers of the
//! functions in it, and the scopes. A copy with these put right is much cheaper than to parse, analyse and
//! compile the text again.
//!
//! What is kept is such a copy itself: nothing that runs shares it, so it holds no cache, no shape, no
//! function that was compiled later, and none of the scopes around the function.
//!
//! In a build with debug assertions every copy is held against what the compiler makes.

use super::{FunctionCompiler, LateFunction};
use crate::{
    SpannedSourceText,
    environments::GlobalNameCache,
    optimizer::OptimizerOptions,
    read_before::ReaderGroup,
    spanned_source_text::{SourceId, SourceText},
    vm::{
        CodeBlock, Constant, Handler, InlineCache, OperatorBody,
        source_info::{Entry, SourceInfo, SourceMap, SourcePath},
    },
};
use boa_ast::{
    LinearPosition, LinearSpan, Position,
    function::{FormalParameter, FunctionTable, LateBody},
    scope::{BindingLocator, NameOutside, ScopeCopies},
    stack,
};
use boa_gc::{Gc, GcRefCell};
use boa_string::JsString;
use rustc_hash::FxHasher;
use std::{
    cell::Cell,
    hash::{Hash, Hasher},
    rc::Rc,
};

/// Who may take the code, the hash of the text of a function and its length. The last two only find the code:
/// the text decides.
pub(crate) type Key = (ReaderGroup, u64, usize);

/// The key of a function, if its code can be kept or copied at all.
pub(super) fn key(function: &LateFunction, group: ReaderGroup) -> Option<Key> {
    let text = text(&function.compiler, &function.body)?;
    let mut hasher = FxHasher::default();
    text.hash(&mut hasher);
    Some((group, hasher.finish(), text.len()))
}

/// The whole text of a function, with its parameters.
fn text<'a>(compiler: &'a FunctionCompiler, body: &LateBody) -> Option<&'a [u16]> {
    let span = compiler.spanned_source_text.span()?;
    let place = body.function();
    // The places in the source are moved by how far the `{` is from the other one, so that has to be at the
    // same place in the text.
    let whole = span.start().pos() <= place.open as usize && span.end().pos() == place.end as usize;
    whole
        .then(|| compiler.spanned_source_text.to_code_points())
        .flatten()
}

/// The code of a function, and all that has to be the same for a function that takes a copy.
#[derive(Debug)]
pub(crate) struct KeptCode {
    code: Gc<CodeBlock>,
    /// The function that was compiled.
    compiler: FunctionCompiler,
    body: LateBody,
    options: OptimizerOptions,
    /// The names that it takes from outside, and what the compiler knew of them.
    names: Box<[(JsString, Option<NameOutside>)]>,
    /// The scopes of the function have the unique IDs after the first of these, up to the second.
    ids: (u32, u32),
    bytes: usize,
}

impl KeptCode {
    /// `code` is what the compiler made of `function`, whose scopes got the unique IDs `ids`. `source` is the
    /// source of the function as `ReadBefore` holds it. `None` if no other function may take the code.
    pub(super) fn new(
        code: &CodeBlock,
        function: &LateFunction,
        options: OptimizerOptions,
        ids: (u32, u32),
        source: SourceText,
    ) -> Option<Self> {
        let body = &function.body;
        let scope = body.scope()?;
        let text = text(&function.compiler, body)?;
        let head = text.len() - (body.function().end - body.function().open) as usize;
        // A tagged template has a number that is its own in one reading of the text. The caller has looked
        // for one in the body. In the parameters any template will do.
        if text[..head].contains(&u16::from(b'`'))
            || body.has_open_names()
            || scope.is_below_direct_eval()
        {
            return None;
        }
        let names: Box<[_]> = body
            .table
            .names_from_outside(body.index)
            .map(|name| (name.clone(), scope.name_outside(name)))
            .collect();
        let source = function.compiler.spanned_source_text.in_source(source);
        // The function that takes the code has a path of its own.
        let path = SourcePath::None;
        let mut copier = Copier {
            scopes: ScopeCopies::detached(scope.clone(), ids.0, ids.1),
            from: body,
            to: body,
            source: &source,
            path: &path,
        };
        let code = copier.code(code, function.compiler.function_name())?;
        let bytes = size_of::<Self>()
            + size_of_val(&*names)
            + names.iter().map(|(name, _)| name.heap_size()).sum::<usize>()
            + bytes(&code)
            + copier.scopes.heap_size();
        let around = copier.scopes.around().clone();
        Some(Self {
            code,
            compiler: function
                .compiler
                .moved(source.clone(), SourcePath::None)?,
            body: body.moved(body.table.clone(), body.index, body.start, around),
            options,
            names,
            ids,
            bytes,
        })
    }

    /// The source that the function is in. All of it stays as long as the code is kept.
    pub(crate) fn source(&self) -> SourceText {
        self.compiler.spanned_source_text.source_text()
    }

    /// The same, only to compare.
    pub(crate) fn source_id(&self) -> SourceId {
        self.source().id()
    }

    /// The functions of that source, which stay too.
    pub(crate) fn table(&self) -> &FunctionTable {
        &self.body.table
    }

    /// About how many bytes this holds, without the source and its table.
    pub(crate) const fn bytes(&self) -> usize {
        self.bytes
    }

    /// The code for `function`, whose key is the same.
    pub(super) fn copy_for(
        &self,
        function: &LateFunction,
        options: OptimizerOptions,
    ) -> Option<Gc<CodeBlock>> {
        let (from, to) = (&self.body, &function.body);
        let (scope_from, scope_to) = (from.scope()?, to.scope()?);
        if self.options != options
            || !from.is_read_like(to)
            || !self.compiler.is_like(&function.compiler)
            || text(&self.compiler, from)? != text(&function.compiler, to)?
            || scope_to.is_below_direct_eval()
            || self
                .names
                .iter()
                .any(|(name, known)| scope_to.name_outside(name) != *known)
        {
            return None;
        }
        let mut copier = Copier {
            scopes: ScopeCopies::new(scope_from.clone(), scope_to.clone(), self.ids.0, self.ids.1),
            from,
            to,
            source: &function.compiler.spanned_source_text,
            path: function.compiler.path(),
        };
        copier.code(&self.code, function.compiler.function_name())
    }
}

/// Puts right what depends on the place of a function.
struct Copier<'a> {
    scopes: ScopeCopies,
    from: &'a LateBody,
    to: &'a LateBody,
    /// Any part of the text that the other function is in.
    source: &'a SpannedSourceText,
    path: &'a SourcePath,
}

impl Copier<'_> {
    /// Whether the two are one function of one text, read again in another realm.
    fn is_same_place(&self) -> bool {
        Rc::ptr_eq(&self.from.table, &self.to.table) && self.from.index == self.to.index
    }

    /// The number of a function inside this one, whose number is `index`.
    fn index(&self, index: usize) -> usize {
        index
            .wrapping_sub(self.from.index)
            .wrapping_add(self.to.index)
    }

    fn linear(&self, position: LinearPosition) -> LinearPosition {
        let (from, to) = (self.from.function().open, self.to.function().open);
        LinearPosition::new(
            position
                .pos()
                .wrapping_sub(from as usize)
                .wrapping_add(to as usize),
        )
    }

    /// A column says how far it is to the start of the line. So it is moved only in the line of the `{`. In a
    /// line before that one it cannot be said by how much.
    fn position(&self, position: Position) -> Option<Position> {
        // The `{` can be at the same line and column though what is before it has moved.
        if self.is_same_place() {
            return Some(position);
        }
        let (from, to) = (self.from.start, self.to.start);
        if position.line_number() < from.line_number() {
            return None;
        }
        let line = position.line_number() - from.line_number() + to.line_number();
        let column = if position.line_number() == from.line_number() {
            (position.column_number() + to.column_number()).checked_sub(from.column_number())?
        } else {
            position.column_number()
        };
        (column > 0).then(|| Position::new(line, column))
    }

    fn text(&self, text: &SpannedSourceText) -> SpannedSourceText {
        match text.span() {
            Some(span) => self.source.with_span(LinearSpan::new(
                self.linear(span.start()),
                self.linear(span.end()),
            )),
            None => self.source.clone_only_source(),
        }
    }

    fn code(&mut self, code: &CodeBlock, name: &JsString) -> Option<Gc<CodeBlock>> {
        // A function in a function comes back here.
        stack::with_room(|| self.code_unchecked(code, name))
    }

    fn code_unchecked(&mut self, code: &CodeBlock, name: &JsString) -> Option<Gc<CodeBlock>> {
        let constants = code
            .constants
            .iter()
            .map(|constant| {
                Some(match constant {
                    Constant::String(text) => Constant::String(text.clone()),
                    Constant::BigInt(number) => Constant::BigInt(number.clone()),
                    Constant::Function(code) => Constant::Function(self.code(code, code.name())?),
                    Constant::Scope(scope) => Constant::Scope(self.scopes.scope(scope)?),
                    Constant::Keys(keys) => Constant::Keys(Box::new(keys.without_shape())),
                })
            })
            .collect::<Option<_>>()?;
        let late = match &code.late {
            Some(late) => Some(Box::new(self.late(late)?)),
            None => None,
        };
        let entries = code
            .source_info
            .map()
            .entries()
            .iter()
            .map(|entry| {
                let position = match entry.position() {
                    Some(position) => Some(self.position(position)?),
                    None => None,
                };
                Some(Entry {
                    pc: entry.pc(),
                    position,
                })
            })
            .collect::<Option<_>>()?;
        let bindings = code
            .bindings
            .iter()
            .map(|locator| self.scopes.locator(locator))
            .collect::<Option<_>>()?;
        Some(Gc::new(CodeBlock {
            flags: Cell::new(code.flags.get()),
            length: code.length,
            parameter_length: code.parameter_length,
            register_count: code.register_count,
            this_mode: code.this_mode.clone(),
            mapped_arguments_binding_indices: code.mapped_arguments_binding_indices.clone(),
            bytecode: code.bytecode.clone(),
            constants,
            bindings,
            global_names: vec![GlobalNameCache::default(); code.global_names.len()]
                .into_boxed_slice(),
            handlers: code.handlers.clone(),
            ic: code
                .ic
                .iter()
                .map(|cache| InlineCache::new(cache.name.clone()))
                .collect(),
            source_info: SourceInfo::new(
                SourceMap::new(entries, self.path.clone()),
                name.clone(),
                self.text(code.source_info.text_spanned()),
            ),
            global_lexs: code.global_lexs.clone(),
            global_fns: code.global_fns.clone(),
            global_vars: code.global_vars.clone(),
            global_block_fns: code.global_block_fns.clone(),
            debug_id: CodeBlock::get_next_codeblock_id(),
            late,
            operator_body: code.operator_body.clone(),
            #[cfg(feature = "trace")]
            traced: Cell::new(false),
        }))
    }

    /// A function in the function that was not called when it was compiled.
    fn late(&mut self, late: &LateFunction) -> Option<LateFunction> {
        // The tree of its parameters has places in it that cannot be moved, but plain names need none.
        if !(late.parameters.is_simple() || self.is_same_place()) {
            return None;
        }
        let index = self.index(late.body.index);
        let table: &Rc<FunctionTable> = &self.to.table;
        let (from, to) = (late.body.function(), table.functions().get(index)?);
        let is_there = |from: u32, to: u32| {
            self.linear(LinearPosition::new(from as usize)) == LinearPosition::new(to as usize)
        };
        if !is_there(from.open, to.open) || !is_there(from.end, to.end) || from.flags != to.flags {
            return None;
        }
        let start = self.position(late.body.start)?;
        let scope = self.scopes.scope(late.body.scope()?)?;
        let text = self.text(&late.compiler.spanned_source_text);
        Some(LateFunction {
            compiler: late.compiler.moved(text, self.path.clone())?,
            parameters: late.parameters.clone(),
            body: late.body.moved(table.clone(), index, start, scope.clone()),
            // The compiler sets both to a scope of the function before it looks at them.
            variable_scope: scope.clone(),
            lexical_scope: scope,
            compiled: GcRefCell::new(None),
        })
    }
}

/// About how many bytes a code block that is kept holds, without its scopes, its source and the table of that.
/// A name that several code blocks share is counted in each.
fn bytes(code: &CodeBlock) -> usize {
    /// What the collector and the counts of the shared parts take.
    const HEADS: usize = 64;
    /// A tree of parameters that are more than names takes up to this for each code unit of their text.
    const TREE: usize = 64;

    let constants: usize = code
        .constants
        .iter()
        .map(|constant| match constant {
            Constant::String(text) => text.heap_size(),
            Constant::BigInt(number) => {
                usize::try_from(number.as_inner().bits() / 8).unwrap_or(usize::MAX / 2) + HEADS
            },
            Constant::Function(code) => stack::with_room(|| bytes(code)),
            // Counted where they were copied.
            Constant::Scope(_) => 0,
            Constant::Keys(keys) => {
                size_of_val(&**keys)
                    + size_of_val(keys.names())
                    + keys.names().iter().map(JsString::heap_size).sum::<usize>()
            }
        })
        .sum();
    let late = code.late.as_ref().map_or(0, |late| {
        let parameters = late.parameters.as_ref();
        let head = if late.parameters.is_simple() {
            0
        } else {
            let start = late.compiler.spanned_source_text.span();
            let start = start.map_or(0, |span| span.start().pos());
            (late.body.function().open as usize).saturating_sub(start)
        };
        size_of::<LateFunction>() + parameters.len() * size_of::<FormalParameter>() + head * TREE
    });
    size_of::<CodeBlock>()
        + HEADS
        + size_of::<SourceInfo>()
        + size_of::<SourceMap>()
        + size_of::<SpannedSourceText>()
        + code.name().heap_size()
        + size_of_val(code.source_info.map().entries())
        + code.bytecode.bytes.len()
        + code.constants.len() * size_of::<Constant>()
        + constants
        + code.bindings.len() * size_of::<BindingLocator>()
        + code
            .bindings
            .iter()
            .map(|locator| locator.name().heap_size())
            .sum::<usize>()
        + code.global_names.len() * size_of::<GlobalNameCache>()
        + code.handlers.len() * size_of::<Handler>()
        + code.ic.len() * size_of::<InlineCache>()
        + code
            .ic
            .iter()
            .map(|cache| cache.name.heap_size())
            .sum::<usize>()
        + code.mapped_arguments_binding_indices.len() * size_of::<Option<u32>>()
        + code
            .operator_body
            .as_ref()
            .map_or(0, |_| size_of::<OperatorBody>())
        + late
}

/// Stops if a copy is not what the compiler makes.
#[cfg(debug_assertions)]
pub(super) fn assert_same(copy: &CodeBlock, made: &CodeBlock) {
    if let Some(what) = stack::with_room(|| difference(copy, made)) {
        panic!(
            "the copied code of `{}` has other {what}:\n{copy}\n{made}",
            made.name().to_std_string_escaped()
        );
    }
}

/// What differs between two code blocks.
#[cfg(debug_assertions)]
fn difference(a: &CodeBlock, b: &CodeBlock) -> Option<&'static str> {
    let locators = |code: &CodeBlock| -> Vec<_> {
        code.bindings
            .iter()
            .map(|locator| {
                (
                    locator.name().clone(),
                    locator.scope(),
                    locator.binding_index(),
                )
            })
            .collect()
    };
    let handlers = |code: &CodeBlock| -> Vec<_> {
        code.handlers
            .iter()
            .map(|handler| (handler.start, handler.end, handler.environment_count))
            .collect()
    };
    let numbers = |code: &CodeBlock| {
        (
            code.length,
            code.parameter_length,
            code.register_count,
            code.global_names.len(),
            code.global_vars.len(),
            code.flags.get().bits(),
        )
    };
    let (text_a, text_b) = (a.source_info.text_spanned(), b.source_info.text_spanned());
    let found = [
        ("numbers", numbers(a) != numbers(b)),
        ("`this`", a.this_mode != b.this_mode),
        (
            "arguments",
            a.mapped_arguments_binding_indices != b.mapped_arguments_binding_indices,
        ),
        ("instructions", a.bytecode.bytes != b.bytecode.bytes),
        ("bindings", locators(a) != locators(b)),
        ("handlers", handlers(a) != handlers(b)),
        (
            "caches",
            !a.ic
                .iter()
                .map(|c| &c.name)
                .eq(b.ic.iter().map(|c| &c.name)),
        ),
        (
            "places",
            a.source_info.map().entries() != b.source_info.map().entries(),
        ),
        ("path", a.path() != b.path()),
        ("name", a.name() != b.name()),
        (
            "text",
            text_a.span().map(|span| (span.start(), span.end()))
                != text_b.span().map(|span| (span.start(), span.end()))
                || !text_a.has_source_of(text_b),
        ),
        (
            "operator",
            format!("{:?}", a.operator_body) != format!("{:?}", b.operator_body),
        ),
        ("constants", a.constants.len() != b.constants.len()),
    ];
    if let Some((what, _)) = found.into_iter().find(|(_, differs)| *differs) {
        return Some(what);
    }
    for constants in a.constants.iter().zip(&b.constants) {
        match constants {
            (Constant::String(a), Constant::String(b)) if a == b => {}
            (Constant::BigInt(a), Constant::BigInt(b)) if a == b => {}
            (Constant::Scope(a), Constant::Scope(b)) if a.is_like(b) => {}
            (Constant::Keys(a), Constant::Keys(b)) if a.names() == b.names() => {}
            (Constant::Function(a), Constant::Function(b)) => {
                if let Some(what) = stack::with_room(|| difference(a, b)) {
                    return Some(what);
                }
            }
            _ => return Some("constant"),
        }
    }
    match (&a.late, &b.late) {
        (None, None) => None,
        (Some(a), Some(b)) => {
            let same = Rc::ptr_eq(&a.body.table, &b.body.table)
                && a.body.index == b.body.index
                && a.body.start == b.body.start
                && a.body.is_read_like(&b.body)
                && a.compiler.is_like(&b.compiler)
                && a.compiler.function_name() == b.compiler.function_name()
                && a.compiler.path() == b.compiler.path()
                && match (a.body.scope(), b.body.scope()) {
                    (Some(a), Some(b)) => a.is_like(b),
                    _ => false,
                };
            (!same).then_some("late function")
        }
        _ => Some("late function"),
    }
}
