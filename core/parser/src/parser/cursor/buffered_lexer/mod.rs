use crate::{
    Error,
    lexer::{InputElement, Lexer, Token, TokenKind},
    parser::ParseResult,
    source::{ReadChar, UTF8Input},
};
use boa_ast::{LinearPosition, PositionGroup};
use boa_interner::Interner;

#[cfg(test)]
mod tests;

/// The maximum number of tokens which can be peeked ahead.
const MAX_PEEK_SKIP: usize = 3;

/// The fixed size of the buffer used for storing values that are peeked ahead.
///
/// The size is calculated for a worst case scenario, where we want to peek `MAX_PEEK_SKIP` tokens
/// skipping line terminators, and the stream ends just after:
/// ```text
/// [\n, B, \n, C, \n, D, \n, E, \n, F, None]
///   0  0   1  1   2  2   3  3   4  4  5
/// ```
const PEEK_BUF_SIZE: usize = (MAX_PEEK_SKIP + 1) * 2 + 1;

/// The place in the buffer after this one.
#[inline]
const fn after(index: usize) -> usize {
    if index + 1 == PEEK_BUF_SIZE {
        0
    } else {
        index + 1
    }
}

#[derive(Debug)]
pub(super) struct BufferedLexer<R> {
    lexer: Lexer<R>,
    peeked: [Option<Token>; PEEK_BUF_SIZE],
    read_index: usize,
    write_index: usize,
    /// Whether the last token that was lexed is a line terminator.
    after_line_terminator: bool,
    last_linear_pos: LinearPosition,
}

impl<R> From<Lexer<R>> for BufferedLexer<R>
where
    R: ReadChar,
{
    fn from(lexer: Lexer<R>) -> Self {
        Self {
            lexer,
            peeked: [
                None::<Token>,
                None::<Token>,
                None::<Token>,
                None::<Token>,
                None::<Token>,
                None::<Token>,
                None::<Token>,
                None::<Token>,
                None::<Token>,
            ],
            read_index: 0,
            write_index: 0,
            after_line_terminator: false,
            last_linear_pos: LinearPosition::default(),
        }
    }
}

impl<R> From<R> for BufferedLexer<R>
where
    R: ReadChar,
{
    fn from(reader: R) -> Self {
        Lexer::new(reader).into()
    }
}

impl<'a> From<&'a [u8]> for BufferedLexer<UTF8Input<&'a [u8]>> {
    fn from(reader: &'a [u8]) -> Self {
        Lexer::from(reader).into()
    }
}

impl<R> BufferedLexer<R>
where
    R: ReadChar,
{
    /// Sets the goal symbol for the lexer.
    pub(super) fn set_goal(&mut self, elm: InputElement) {
        self.lexer.set_goal(elm);
    }

    /// Lexes the next tokens as a regex assuming that the starting '/' has already been consumed.
    /// If `init_with_eq` is `true`, then assuming that the starting '/=' has already been consumed.
    pub(super) fn lex_regex(
        &mut self,
        start: PositionGroup,
        interner: &mut Interner,
        init_with_eq: bool,
    ) -> ParseResult<Token> {
        self.set_goal(InputElement::RegExp);
        self.lexer
            .lex_slash_token(start, interner, init_with_eq)
            .map_err(Into::into)
    }

    /// Lexes the next tokens as template middle or template tail assuming that the starting
    /// '}' has already been consumed.
    pub(super) fn lex_template(
        &mut self,
        start: PositionGroup,
        interner: &mut Interner,
    ) -> ParseResult<Token> {
        let token = self
            .lexer
            .lex_template(start, interner)
            .map_err(Error::from)?;
        self.last_linear_pos = token.linear_span().end();
        Ok(token)
    }

    pub(super) const fn strict(&self) -> bool {
        self.lexer.strict()
    }

    pub(super) fn set_strict(&mut self, strict: bool) {
        self.lexer.set_strict(strict);
    }

    pub(super) const fn keep_strict_around(&mut self) -> bool {
        self.lexer.keep_strict_around()
    }

    pub(super) const fn set_strict_around(&mut self, strict_around: bool) {
        self.lexer.set_strict_around(strict_around);
    }

    pub(super) const fn legacy_number(&self) -> Option<boa_ast::Position> {
        self.lexer.legacy_number()
    }

    pub(super) const fn module(&self) -> bool {
        self.lexer.module()
    }

    pub(super) fn set_module(&mut self, module: bool) {
        self.lexer.set_module(module);
    }

    /// Fills the peeking buffer with the next token.
    ///
    /// It will not fill two line terminators one after the other.
    fn fill(&mut self, interner: &mut Interner) -> ParseResult<()> {
        debug_assert!(
            self.write_index < PEEK_BUF_SIZE,
            "write index went out of bounds"
        );

        // The token before may have left the buffer already, so this is not read from there.
        if self.after_line_terminator {
            // We don't want to have multiple contiguous line terminators in the buffer, since
            // they have no meaning.
            let next = loop {
                self.lexer.skip_html_close(interner)?;
                let next = self.lexer.next_no_skip(interner)?;
                if let Some(ref token) = next {
                    match token.kind() {
                        TokenKind::LineTerminator => { /* skip */ }
                        TokenKind::Comment => self.lexer.skip_html_close(interner)?,
                        _ => break next,
                    }
                } else {
                    break None;
                }
            };

            self.peeked[self.write_index] = next;
        } else {
            self.peeked[self.write_index] = self.lexer.next(interner)?;
        }

        self.after_line_terminator = self.peeked[self.write_index]
            .as_ref()
            .is_some_and(|token| matches!(token.kind(), TokenKind::LineTerminator));
        self.write_index = after(self.write_index);
        debug_assert_ne!(
            self.read_index, self.write_index,
            "we reached the read index with the write index"
        );
        debug_assert!(
            self.read_index < PEEK_BUF_SIZE,
            "read index went out of bounds"
        );

        Ok(())
    }

    /// Moves the cursor to the next token and returns the token.
    ///
    /// If `skip_line_terminators` is true then line terminators will be discarded.
    ///
    /// This follows iterator semantics in that a `peek(0, false)` followed by a `next(false)` will
    /// return the same value. Note that because a `peek(n, false)` may return a line terminator a
    /// subsequent `next(true)` may not return the same value.
    pub(super) fn next(
        &mut self,
        skip_line_terminators: bool,
        interner: &mut Interner,
    ) -> ParseResult<Option<Token>> {
        if self.read_index == self.write_index {
            self.fill(interner)?;
        }

        if let Some(ref token) = self.peeked[self.read_index] {
            if skip_line_terminators && matches!(token.kind(), TokenKind::LineTerminator) {
                // We only store 1 contiguous line terminator, so if the one at `self.read_index`
                // was a line terminator, we know that the next won't be one.
                self.read_index = after(self.read_index);
                if self.read_index == self.write_index {
                    self.fill(interner)?;
                }
            }
            let tok = self.peeked[self.read_index].take();
            self.read_index = after(self.read_index);

            if let Some(tok) = &tok {
                self.last_linear_pos = tok.linear_span().end();
            }

            Ok(tok)
        } else {
            // We do not update the read index, since we should always return `None` from now on.
            Ok(None)
        }
    }

    /// Moves the cursor past the next token, which is not needed any more. Skips a line terminator before it.
    pub(super) fn advance(&mut self, interner: &mut Interner) -> ParseResult<()> {
        if self.read_index != self.write_index
            && let Some(token) = &self.peeked[self.read_index]
            && !matches!(token.kind(), TokenKind::LineTerminator)
        {
            self.last_linear_pos = token.linear_span().end();
            self.peeked[self.read_index] = None;
            self.read_index = after(self.read_index);
            return Ok(());
        }
        self.next(true, interner).map(drop)
    }

    /// Peeks the `n`th token after the next token.
    ///
    /// **Note:** `n` must be in the range `[0, 3]`.
    /// i.e. if there are tokens `A`, `B`, `C`, `D`, `E` and `peek(0, false)` returns `A` then:
    ///  - `peek(1, false) == peek(1, true) == B`.
    ///  - `peek(2, false)` will return `C`.
    ///    where `A`, `B`, `C`, `D` and `E` are tokens but not line terminators.
    ///
    /// If `skip_line_terminators` is `true` then line terminators will be discarded.
    /// i.e. If there are tokens `A`, `\n`, `B` and `peek(0, false)` is `A` then the following
    /// will hold:
    ///  - `peek(0, true) == A`
    ///  - `peek(0, false) == A`
    ///  - `peek(1, true) == B`
    ///  - `peek(1, false) == \n`
    ///  - `peek(2, true) == None` (End of stream)
    ///  - `peek(2, false) == B`
    // The parser asks for the next token once at each level of the grammar, and it is nearly always here.
    // Within the caller that is a few instructions; as a call it was a sixth of all parsing.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    pub(super) fn peek(
        &mut self,
        skip_n: usize,
        skip_line_terminators: bool,
        interner: &mut Interner,
    ) -> ParseResult<Option<&Token>> {
        if skip_n == 0
            && self.read_index != self.write_index
            && let Some(token) = &self.peeked[self.read_index]
            && !(skip_line_terminators && matches!(token.kind(), TokenKind::LineTerminator))
        {
            return Ok(self.peeked[self.read_index].as_ref());
        }
        // The token after it, if both are here and no line terminator is among them.
        if skip_n == 1 && self.read_index != self.write_index {
            let second = after(self.read_index);
            if second != self.write_index
                && let (Some(one), Some(two)) =
                    (&self.peeked[self.read_index], &self.peeked[second])
                && !matches!(one.kind(), TokenKind::LineTerminator)
                && !matches!(two.kind(), TokenKind::LineTerminator)
            {
                return Ok(self.peeked[second].as_ref());
            }
        }
        self.look_ahead(skip_n, skip_line_terminators, interner)
    }

    /// [`Self::peek`] for a token that is not simply the next one in the buffer.
    #[inline(never)]
    fn look_ahead(
        &mut self,
        skip_n: usize,
        skip_line_terminators: bool,
        interner: &mut Interner,
    ) -> ParseResult<Option<&Token>> {
        assert!(
            skip_n <= MAX_PEEK_SKIP,
            "you cannot skip more than {MAX_PEEK_SKIP} elements",
        );

        let mut read_index = self.read_index;
        let mut count = 0;
        let res_token = loop {
            if read_index == self.write_index {
                self.fill(interner)?;
            }

            if let Some(ref token) = self.peeked[read_index] {
                if skip_line_terminators && matches!(token.kind(), TokenKind::LineTerminator) {
                    read_index = after(read_index);
                    // We only store 1 contiguous line terminator, so if the one at `self.read_index`
                    // was a line terminator, we know that the next won't be one.
                    if read_index == self.write_index {
                        self.fill(interner)?;
                    }
                }
                if count == skip_n {
                    break self.peeked[read_index].as_ref();
                }
            } else {
                break None;
            }
            read_index = after(read_index);
            count += 1;
        };

        Ok(res_token)
    }

    pub(super) fn set_start(&mut self, start: PositionGroup, length: usize) {
        self.lexer.set_start(start, length);
    }

    /// Forgets the tokens that were peeked and goes on at `target`. Gives `false`, and changes nothing,
    /// if the lexer has read more than that.
    pub(super) fn skip_to(&mut self, target: LinearPosition) -> ParseResult<bool> {
        if !self
            .lexer
            .skip_to(target)
            .map_err(|error| Error::from(crate::lexer::Error::from(error)))?
        {
            return Ok(false);
        }
        self.peeked.fill_with(|| None);
        self.read_index = 0;
        self.write_index = 0;
        self.after_line_terminator = false;
        Ok(true)
    }

    /// Gets current linear position in the source code.
    #[inline]
    pub(super) fn linear_pos(&self) -> LinearPosition {
        self.last_linear_pos
    }

    pub(super) fn take_source(&mut self) -> boa_ast::SourceText {
        self.lexer.take_source()
    }
}
