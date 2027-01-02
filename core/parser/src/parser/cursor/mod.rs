//! Cursor implementation for the parser.
mod buffered_lexer;

use crate::{
    Error,
    lexer::{InputElement, Lexer, Token, TokenKind},
    parser::{OrAbrupt, ParseResult},
    source::ReadChar,
};
use boa_ast::{
    LinearPosition, Position, PositionGroup, Punctuator, Spanned,
    function::{FunctionTable, LateBody},
    stack,
};
use boa_interner::Interner;
use buffered_lexer::BufferedLexer;
use std::rc::Rc;

/// The error for a script that is nested too deeply.
fn too_deep() -> Error {
    Error::general("too much recursion", Position::new(1, 1))
}

/// The result of a peek for a semicolon.
#[derive(Debug)]
pub(super) enum SemicolonResult<'s> {
    Found(Option<&'s Token>),
    NotFound(&'s Token),
}

/// Token cursor.
///
/// This internal structure gives basic testable operations to the parser.
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)] // Independent facts about where the parser is.
pub(super) struct Cursor<R> {
    buffered_lexer: BufferedLexer<R>,

    /// Tracks if the cursor is in a arrow function declaration.
    arrow: bool,

    /// Indicate if the cursor is used in `JSON.parse`.
    json_parse: bool,

    /// Some object literal writes `__proto__` twice.
    duplicate_proto: bool,

    /// Where the last argument list with a comma after a spread argument starts, as in `f(...a,)`.
    spread_comma: Option<Position>,

    /// How often `await` was read as a name.
    await_names: usize,

    /// A unique identifier for each parser instance.
    /// This is used to generate unique identifiers tagged template literals.
    identifier: u32,

    /// Tracks the number of tagged templates that are currently being parsed.
    tagged_templates_count: u32,

    /// How many recursive parsers are running, one inside the other.
    depth: usize,

    /// The depth of the deepest node so far inside the innermost of them, an upper bound.
    deepest: usize,

    /// The functions of the script, if they are to be parsed when they are called.
    functions: Option<Rc<FunctionTable>>,

    /// The function that is parsed now because it is called.
    called: Option<LinearPosition>,

    /// Whether a `CoverInitializedName` was parsed, as in `{a = 1}`.
    cover_initialized: bool,
}

impl<R> Cursor<R>
where
    R: ReadChar,
{
    /// Creates a new cursor with the given reader.
    pub(super) fn new(reader: R) -> Self {
        Self {
            buffered_lexer: Lexer::new(reader).into(),
            arrow: false,
            json_parse: false,
            duplicate_proto: false,
            spread_comma: None,
            await_names: 0,
            identifier: 0,
            tagged_templates_count: 0,
            depth: 0,
            deepest: 0,
            functions: None,
            called: None,
            cover_initialized: false,
        }
    }

    /// Runs `parse`, which is one more level of nesting: every parser that can reach itself again
    /// does so through this.
    pub(super) fn nested<T>(
        &mut self,
        parse: impl FnOnce(&mut Self) -> ParseResult<T>,
    ) -> ParseResult<T> {
        if self.depth >= stack::MAX_TREE_DEPTH {
            return Err(too_deep());
        }
        let deepest = self.deepest;
        self.depth += 1;
        self.deepest = self.depth;
        // The usual case hands the result straight on; wrapping it costs time at every level.
        let result = if stack::has_tree_room() {
            parse(self)
        } else {
            self.on_new_stack(parse)
        };
        self.depth -= 1;
        self.deepest = self.deepest.max(deepest);
        result
    }

    /// `nested` where the stack is low.
    #[cold]
    #[inline(never)]
    fn on_new_stack<T>(
        &mut self,
        parse: impl FnOnce(&mut Self) -> ParseResult<T>,
    ) -> ParseResult<T> {
        stack::guard_tree(|| parse(self)).unwrap_or_else(|| Err(too_deep()))
    }

    /// Counts a node that a loop puts above what it has parsed, as in `a+b+c`: such a chain makes a
    /// deep tree without any recursion.
    pub(super) fn chain_link(&mut self) -> ParseResult<()> {
        self.deepest += 1;
        if self.deepest > stack::MAX_TREE_DEPTH {
            return Err(too_deep());
        }
        Ok(())
    }

    /// The height of what was parsed so far on this level, an upper bound.
    pub(super) fn height(&self) -> usize {
        self.deepest - self.depth
    }

    /// Begins to measure the height of the tree that is parsed next. What it gives goes to
    /// [`Self::end_measuring`], also when the parser fails.
    pub(super) fn start_measuring(&mut self) -> usize {
        std::mem::replace(&mut self.deepest, self.depth)
    }

    /// The height of the tree that was parsed since `start_measuring`, an upper bound.
    pub(super) fn end_measuring(&mut self, deepest: usize) -> usize {
        let height = self.deepest - self.depth;
        self.deepest = self.deepest.max(deepest);
        height
    }

    /// Counts a tree of this height, put together here from what was measured.
    pub(super) fn built(&mut self, height: usize) -> ParseResult<()> {
        let bottom = self.depth + height;
        if bottom > stack::MAX_TREE_DEPTH {
            return Err(too_deep());
        }
        self.deepest = self.deepest.max(bottom);
        Ok(())
    }

    /// Notes that a `CoverInitializedName` was parsed.
    pub(super) fn set_cover_initialized(&mut self) {
        self.cover_initialized = true;
    }

    /// Whether the tree can hold a `CoverInitializedName`. Hardly any script has one, and without one nobody
    /// has to look through the tree for it.
    pub(super) const fn cover_initialized(&self) -> bool {
        self.cover_initialized
    }

    /// Leaves the functions in this table that can wait until they are called.
    pub(super) fn set_functions(&mut self, functions: Rc<FunctionTable>) {
        self.functions = Some(functions);
    }

    /// The text is the body of this function, which is called.
    pub(super) fn set_called(&mut self, late: &LateBody) {
        let function = late.function();
        let open = LinearPosition::new(function.open as usize);
        self.buffered_lexer.set_start(
            PositionGroup::new(late.start, open),
            (function.end - function.open) as usize,
        );
        self.functions = Some(late.table.clone());
        self.called = Some(open);
    }

    /// If the function whose `{` is at this place can wait, goes on at its `}`.
    pub(super) fn skip_function(
        &mut self,
        open: LinearPosition,
    ) -> ParseResult<Option<(Rc<FunctionTable>, usize)>> {
        let Some(functions) = &self.functions else {
            return Ok(None);
        };
        if self.called == Some(open) {
            return Ok(None);
        }
        let Some(index) = functions.find(open) else {
            return Ok(None);
        };
        let functions = functions.clone();
        let close = LinearPosition::new(functions.function(index).end as usize - 1);
        Ok(self
            .buffered_lexer
            .skip_to(close)?
            .then_some((functions, index)))
    }

    /// Sets the goal symbol of the cursor to `Module`.
    pub(super) fn set_module(&mut self) {
        self.buffered_lexer.set_module(true);
    }

    /// Returns `true` if the cursor is currently parsing a `Module`.
    pub(super) const fn module(&self) -> bool {
        self.buffered_lexer.module()
    }

    pub(super) fn set_goal(&mut self, elm: InputElement) {
        self.buffered_lexer.set_goal(elm);
    }

    /// Lexes the next tokens as a regex assuming that the starting '/' has already been consumed.
    /// If `init_with_eq` is `true`, then assuming that the starting '/=' has already been consumed.
    pub(super) fn lex_regex(
        &mut self,
        start: PositionGroup,
        interner: &mut Interner,
        init_with_eq: bool,
    ) -> ParseResult<Token> {
        self.buffered_lexer.lex_regex(start, interner, init_with_eq)
    }

    pub(super) fn lex_template(
        &mut self,
        start: PositionGroup,
        interner: &mut Interner,
    ) -> ParseResult<Token> {
        self.buffered_lexer.lex_template(start, interner)
    }

    /// Advances the cursor and returns the next token.
    pub(super) fn next(&mut self, interner: &mut Interner) -> ParseResult<Option<Token>> {
        self.buffered_lexer.next(true, interner)
    }

    /// Advances the cursor without returning the next token.
    ///
    /// # Panics
    ///
    /// This function will panic if there is no further token in the cursor.
    #[track_caller]
    pub(super) fn advance(&mut self, interner: &mut Interner) {
        self.buffered_lexer
            .advance(interner)
            .expect("tried to advance cursor, but the buffer was empty");
    }

    /// Peeks a future token, without consuming it or advancing the cursor.
    /// This peeking **skips** line terminators.
    ///
    /// You can skip some tokens with the `skip_n` option.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    pub(super) fn peek(
        &mut self,
        skip_n: usize,
        interner: &mut Interner,
    ) -> ParseResult<Option<&Token>> {
        self.buffered_lexer.peek(skip_n, true, interner)
    }

    /// Peeks a future token, without consuming it or advancing the cursor.
    /// This peeking **does not skips** line terminators.
    ///
    /// You can skip some tokens with the `skip_n` option.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    pub(super) fn peek_no_skip_line_term(
        &mut self,
        skip_n: usize,
        interner: &mut Interner,
    ) -> ParseResult<Option<&Token>> {
        self.buffered_lexer.peek(skip_n, false, interner)
    }

    /// Gets the current strict mode for the cursor.
    pub(super) const fn strict(&self) -> bool {
        self.buffered_lexer.strict()
    }

    /// Sets the strict mode to strict or non-strict.
    pub(super) fn set_strict(&mut self, strict: bool) {
        self.buffered_lexer.set_strict(strict);
    }

    pub(super) const fn keep_strict_around(&mut self) -> bool {
        self.buffered_lexer.keep_strict_around()
    }

    pub(super) const fn set_strict_around(&mut self, strict_around: bool) {
        self.buffered_lexer.set_strict_around(strict_around);
    }

    pub(super) const fn legacy_number(&self) -> Option<Position> {
        self.buffered_lexer.legacy_number()
    }

    /// Returns if the cursor is currently in an arrow function declaration.
    pub(super) const fn arrow(&self) -> bool {
        self.arrow
    }

    /// Set if the cursor is currently in a arrow function declaration.
    pub(super) fn set_arrow(&mut self, arrow: bool) {
        self.arrow = arrow;
    }

    /// Returns if the cursor is currently used in `JSON.parse`.
    pub(super) const fn json_parse(&self) -> bool {
        self.json_parse
    }

    pub(super) fn set_duplicate_proto(&mut self) {
        self.duplicate_proto = true;
    }

    pub(super) const fn duplicate_proto(&self) -> bool {
        self.duplicate_proto
    }

    pub(super) fn set_spread_comma(&mut self, arguments: Position) {
        self.spread_comma = Some(arguments);
    }

    pub(super) const fn spread_comma(&self) -> Option<Position> {
        self.spread_comma
    }

    /// Parses a part that has its own rule for `await`, such as the body of a function: the names
    /// read there do not count for the arguments around it.
    pub(super) fn with_own_await<T>(&mut self, parse: impl FnOnce(&mut Self) -> T) -> T {
        let outer = self.await_names;
        let parsed = parse(self);
        self.await_names = outer;
        parsed
    }

    pub(super) fn count_await_name(&mut self) {
        self.await_names += 1;
    }

    pub(super) const fn await_names(&self) -> usize {
        self.await_names
    }

    /// Set if the cursor is currently used in `JSON.parse`.
    pub(super) fn set_json_parse(&mut self, json_parse: bool) {
        self.json_parse = json_parse;
    }

    /// Set the identifier of the cursor.
    #[inline]
    pub(super) fn set_identifier(&mut self, identifier: u32) {
        self.identifier = identifier;
    }

    /// Get the identifier for a tagged template.
    #[inline]
    pub(super) fn tagged_template_identifier(&mut self) -> u64 {
        self.tagged_templates_count += 1;

        let identifier = u64::from(self.identifier);
        let count = u64::from(self.tagged_templates_count);

        (count << 32) | identifier
    }

    /// Whether an identifier for a tagged template was given out.
    pub(super) const fn has_tagged_templates(&self) -> bool {
        self.tagged_templates_count != 0
    }

    /// Returns an error if the next token is not of kind `kind`.
    pub(super) fn expect<K>(
        &mut self,
        kind: K,
        context: &'static str,
        interner: &mut Interner,
    ) -> ParseResult<Token>
    where
        K: Into<TokenKind>,
    {
        let next_token = self.next(interner).or_abrupt()?;
        let kind = kind.into();

        if next_token.kind() == &kind {
            Ok(next_token)
        } else {
            Err(Error::expected(
                [kind.to_string(interner)],
                next_token.to_string(interner),
                next_token.span(),
                context,
            ))
        }
    }

    /// It will peek for the next token, to see if it's a semicolon.
    ///
    /// It will automatically insert a semicolon if needed, as specified in the [spec][spec].
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-automatic-semicolon-insertion
    pub(super) fn peek_semicolon(
        &mut self,
        interner: &mut Interner,
    ) -> ParseResult<SemicolonResult<'_>> {
        self.peek_no_skip_line_term(0, interner)?
            .map_or(Ok(SemicolonResult::Found(None)), |tk| match tk.kind() {
                TokenKind::Punctuator(Punctuator::Semicolon | Punctuator::CloseBlock)
                | TokenKind::LineTerminator => Ok(SemicolonResult::Found(Some(tk))),
                _ => Ok(SemicolonResult::NotFound(tk)),
            })
    }

    /// Consumes the next token if it is a semicolon, or returns a `Error` if it's not.
    ///
    /// It will automatically insert a semicolon if needed, as specified in the [spec][spec].
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-automatic-semicolon-insertion
    pub(super) fn expect_semicolon(
        &mut self,
        context: &'static str,
        interner: &mut Interner,
    ) -> ParseResult<()> {
        match self.peek_semicolon(interner)? {
            SemicolonResult::Found(Some(tk)) => match *tk.kind() {
                TokenKind::Punctuator(Punctuator::Semicolon) => {
                    let _next = self.buffered_lexer.next(false, interner)?;
                    Ok(())
                }
                TokenKind::LineTerminator => {
                    let _next = self.buffered_lexer.next(false, interner)?;
                    // A `;` on a later line still ends this statement: none is inserted before it,
                    // so it is not an empty statement of its own (`a \n ; else b`).
                    self.next_if(Punctuator::Semicolon, interner)?;
                    Ok(())
                }
                _ => Ok(()),
            },
            SemicolonResult::Found(None) => Ok(()),
            SemicolonResult::NotFound(tk) => Err(Error::expected(
                [";".to_owned()],
                tk.to_string(interner),
                tk.span(),
                context,
            )),
        }
    }

    /// It will make sure that the peeked token (skipping n tokens) is not a line terminator.
    ///
    /// It expects that the token stream does not end here.
    ///
    /// This is just syntactic sugar for a `.peek(skip_n)` call followed by a check that the result
    /// is not a line terminator or `None`.
    pub(super) fn peek_expect_no_lineterminator(
        &mut self,
        skip_n: usize,
        context: &'static str,
        interner: &mut Interner,
    ) -> ParseResult<&Token> {
        let tok = self.peek_no_skip_line_term(skip_n, interner).or_abrupt()?;

        if tok.kind() == &TokenKind::LineTerminator {
            Err(Error::unexpected(
                tok.to_string(interner),
                tok.span(),
                context,
            ))
        } else {
            Ok(tok)
        }
    }

    /// Check if the peeked token is a line terminator.
    pub(super) fn peek_is_line_terminator(
        &mut self,
        skip_n: usize,
        interner: &mut Interner,
    ) -> ParseResult<Option<bool>> {
        self.peek_no_skip_line_term(skip_n, interner)?
            .map_or(Ok(None), |t| {
                Ok(Some(matches!(t.kind(), TokenKind::LineTerminator)))
            })
    }

    /// Advance the cursor to the next token and retrieve it, only if it's of `kind` type.
    ///
    /// When the next token is a `kind` token, get the token, otherwise return `None`.
    ///
    /// No next token also returns None.
    pub(super) fn next_if<K>(
        &mut self,
        kind: K,
        interner: &mut Interner,
    ) -> ParseResult<Option<Token>>
    where
        K: Into<TokenKind>,
    {
        if let Some(token) = self.peek(0, interner)?
            && token.kind() == &kind.into()
        {
            self.next(interner)
        } else {
            Ok(None)
        }
    }

    /// Gets current linear position in the source code.
    #[inline]
    pub(super) fn linear_pos(&self) -> LinearPosition {
        self.buffered_lexer.linear_pos()
    }

    pub(super) fn take_source(&mut self) -> boa_ast::SourceText {
        self.buffered_lexer.take_source()
    }
}
