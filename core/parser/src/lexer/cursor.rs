//! Boa's lexer cursor that manages the input byte stream.

use crate::source::{ReadChar, UTF8Input, is_high_surrogate, is_low_surrogate};
use boa_ast::{LinearPosition, Position, PositionGroup, SourceText};
use std::io::{self, Error, ErrorKind};

/// Cursor over the source code.
#[derive(Debug)]
pub(super) struct Cursor<R> {
    iter: R,
    pos: Position,
    module: bool,
    strict: bool,
    strict_around: bool,
    legacy_number: Option<Position>,
    peeked: [Option<u32>; 4],
    source_collector: SourceText,
    /// The memory for the name of an identifier, used again for the next one.
    name_buffer: String,
    /// The memory for the characters of a string literal, used again for the next one.
    string_buffer: Vec<u16>,
}

impl<R> Cursor<R> {
    /// Gets the current position of the cursor in the source code.
    #[inline]
    pub(super) fn pos_group(&self) -> PositionGroup {
        PositionGroup::new(self.pos, self.linear_pos())
    }

    /// Gets the current position of the cursor in the source code.
    #[inline]
    pub(super) const fn pos(&self) -> Position {
        self.pos
    }

    /// Gets the current linear position of the cursor in the source code.
    #[inline]
    pub(super) fn linear_pos(&self) -> LinearPosition {
        self.source_collector.cur_linear_position()
    }

    pub(super) fn take_source(&mut self) -> SourceText {
        let replace_with = SourceText::with_capacity(0);
        std::mem::replace(&mut self.source_collector, replace_with)
    }

    /// Takes the memory for a name. It is empty. [`Self::return_name_buffer`] gives it back.
    pub(super) fn take_name_buffer(&mut self) -> String {
        std::mem::take(&mut self.name_buffer)
    }

    pub(super) fn return_name_buffer(&mut self, mut buffer: String) {
        buffer.clear();
        self.name_buffer = buffer;
    }

    /// Takes the memory for a string. It is empty. [`Self::return_string_buffer`] gives it back.
    pub(super) fn take_string_buffer(&mut self) -> Vec<u16> {
        std::mem::take(&mut self.string_buffer)
    }

    pub(super) fn return_string_buffer(&mut self, mut buffer: Vec<u16>) {
        // One long string (a bundle can hold megabytes in one) does not keep its memory.
        if buffer.capacity() <= 4096 {
            buffer.clear();
            self.string_buffer = buffer;
        }
    }

    /// Advances the position to the next column.
    fn next_column(&mut self) {
        let current_line = self.pos.line_number();
        let next_column = self.pos.column_number() + 1;
        self.pos = Position::new(current_line, next_column);
    }

    /// Advances the position to the next line.
    fn next_line(&mut self) {
        let next_line = self.pos.line_number() + 1;
        self.pos = Position::new(next_line, 1);
    }

    /// Returns if strict mode is currently active.
    pub(super) const fn strict(&self) -> bool {
        self.strict
    }

    /// Whether a legacy octal literal or escape is an error: in strict code, and in all of a class
    /// in strict code, whose names are read with strict mode off. V8 takes such a name in a class
    /// in sloppy code, and so does Boa.
    pub(super) const fn strict_literals(&self) -> bool {
        self.strict || self.strict_around
    }

    /// Keeps literals strict if the code here is strict. Gives what to put back with
    /// [`Self::set_strict_around`].
    pub(super) const fn keep_strict_around(&mut self) -> bool {
        let strict = self.strict_literals();
        std::mem::replace(&mut self.strict_around, strict)
    }

    pub(super) const fn set_strict_around(&mut self, strict_around: bool) {
        self.strict_around = strict_around;
    }

    /// Where the last number with a leading zero starts that was read in sloppy code.
    pub(super) const fn legacy_number(&self) -> Option<Position> {
        self.legacy_number
    }

    pub(super) const fn note_legacy_number(&mut self, start: Position) {
        self.legacy_number = Some(start);
    }

    /// Sets the current strict mode.
    pub(super) fn set_strict(&mut self, strict: bool) {
        self.strict = strict;
    }

    /// Returns if the module mode is currently active.
    pub(super) const fn module(&self) -> bool {
        self.module
    }

    /// Sets the current goal symbol to module.
    pub(super) fn set_module(&mut self, module: bool) {
        self.module = module;
        self.strict = module;
    }
}

impl<R: ReadChar> Cursor<R> {
    /// Creates a new Lexer cursor.
    pub(super) fn new(inner: R) -> Self {
        let source_collector = inner
            .units_left()
            .map_or_else(SourceText::default, SourceText::with_capacity);
        Self {
            iter: inner,
            pos: Position::new(1, 1),
            strict: false,
            strict_around: false,
            legacy_number: None,
            module: false,
            peeked: [None; 4],
            source_collector,
            name_buffer: String::new(),
            string_buffer: Vec::new(),
        }
    }

    /// The text is the part of a script that starts here.
    pub(super) fn set_start(&mut self, start: PositionGroup, length: usize) {
        self.pos = start.position();
        self.source_collector = SourceText::new_part(start.linear_position(), length);
    }

    /// Reads on until this place and makes no tokens of what is between.
    pub(super) fn skip_to(&mut self, target: LinearPosition) -> io::Result<()> {
        while self.peeked[0].is_some() && self.linear_pos() < target {
            self.next_char()?;
        }
        let count = target.pos().saturating_sub(self.linear_pos().pos());
        if count > 0
            && let Some(units) = self.iter.take_units(count)
        {
            self.source_collector.collect_code_units(units);
            self.pos = position_after(self.pos, units);
        }
        // What is left if the input does not give its units, or not all of them.
        while self.linear_pos() < target && self.next_char()?.is_some() {}
        Ok(())
    }

    /// Takes the characters that come next at once, up to the first for which `wanted` is false. May take
    /// fewer or none: the caller reads on with [`Self::next_char`].
    ///
    /// `wanted` has to be false for the halves of surrogate pairs and for line terminators.
    #[inline]
    pub(super) fn take_run(&mut self, wanted: impl Fn(u16) -> bool) -> &[u16] {
        if self.peeked[0].is_some() {
            return &[];
        }
        let units = self.iter.take_run(wanted);
        self.source_collector.collect_code_units(units);
        let count = u32::try_from(units.len()).expect("a script is shorter than 4 GiB");
        self.pos = Position::new(self.pos.line_number(), self.pos.column_number() + count);
        units
    }

    /// How many code units were read to be peeked at. `None` if one of them is a pair.
    #[inline]
    fn peeked_units(&self) -> Option<usize> {
        let mut count = 0;
        for unit in self.peeked.iter().map_while(|&peeked| peeked) {
            if unit > 0xFFFF {
                return None;
            }
            count += 1;
        }
        Some(count)
    }

    /// The code units that come next, without taking them. Empty if the input cannot show them.
    #[inline]
    pub(super) fn ahead(&self) -> &[u16] {
        self.peeked_units()
            .map_or(&[], |peeked| self.iter.units_ahead(peeked))
    }

    /// Takes the first `count` units of [`Self::ahead`]. There is no line terminator and no half of a
    /// surrogate pair among them.
    #[inline]
    pub(super) fn pass(&mut self, count: usize) {
        if count == 0 {
            return;
        }
        let peeked = self.peeked_units().expect("`ahead` showed units");
        self.source_collector
            .collect_code_units(&self.iter.units_ahead(peeked)[..count]);
        let columns = u32::try_from(count).expect("a script is shorter than 4 GiB");
        self.pos = Position::new(self.pos.line_number(), self.pos.column_number() + columns);
        self.forget(count, peeked);
    }

    /// Takes the line feed that [`Self::ahead`] shows first.
    #[inline]
    pub(super) fn pass_line_feed(&mut self) {
        let peeked = self.peeked_units().expect("`ahead` showed units");
        self.source_collector.collect_code_point(0xA);
        self.next_line();
        self.forget(1, peeked);
    }

    /// Goes on after `count` units, of which the first `peeked` were read already.
    #[inline]
    fn forget(&mut self, count: usize, peeked: usize) {
        if count >= peeked {
            self.peeked = [None; 4];
            self.iter.advance(count - peeked);
        } else {
            self.peeked.rotate_left(count);
            self.peeked[4 - count..].fill(None);
        }
    }

    /// Peeks the next n bytes, the maximum number of peeked bytes is 4 (n <= 4).
    pub(super) fn peek_n(&mut self, n: u8) -> Result<&[Option<u32>; 4], Error> {
        let peeked = self.peeked.iter().filter(|c| c.is_some()).count();
        let needs_peek = n as usize - peeked;

        for i in 0..needs_peek {
            let next = self.iter.next_char()?;
            self.peeked[i + peeked] = next;
        }

        Ok(&self.peeked)
    }

    /// Peeks the next UTF-8 character in u32 code point.
    pub(super) fn peek_char(&mut self) -> Result<Option<u32>, Error> {
        if let Some(c) = self.peeked[0] {
            return Ok(Some(c));
        }

        let next = self.iter.next_char()?;
        self.peeked[0] = next;
        Ok(next)
    }

    pub(super) fn next_if(&mut self, c: u32) -> io::Result<bool> {
        if self.peek_char()? == Some(c) {
            self.next_char()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Applies the predicate to the next character and returns the result.
    /// Returns false if the next character is not a valid ascii or there is no next character.
    /// Otherwise returns the result from the predicate on the ascii in char
    ///
    /// The buffer is not incremented.
    pub(super) fn next_is_ascii_pred<F>(&mut self, pred: &F) -> io::Result<bool>
    where
        F: Fn(char) -> bool,
    {
        Ok(match self.peek_char()? {
            Some(byte) if (0..=0x7F).contains(&byte) =>
            {
                #[allow(clippy::cast_possible_truncation)]
                pred(char::from(byte as u8))
            }
            Some(_) | None => false,
        })
    }

    /// Fills the buffer with all bytes until the stop byte is found.
    /// Returns error when reaching the end of the buffer.
    ///
    /// Note that all bytes up until the stop byte are added to the buffer, including the byte right before.
    pub(super) fn take_until(&mut self, stop: u32, buf: &mut Vec<u32>) -> io::Result<()> {
        loop {
            if self.next_if(stop)? {
                return Ok(());
            } else if let Some(c) = self.next_char()? {
                buf.push(c);
            } else {
                return Err(Error::new(
                    ErrorKind::UnexpectedEof,
                    format!("Unexpected end of file when looking for character {stop}"),
                ));
            }
        }
    }

    /// Fills a mutable slice up to the ends while characters are alphabetic. Returns
    /// the number of characters read, or `N+1` if the buffer was filled but there were
    /// still characters after.
    pub(super) fn take_array_alphabetic<const N: usize>(
        &mut self,
        arr: &mut [u32; N],
    ) -> io::Result<usize> {
        for (i, out) in arr.iter_mut().enumerate() {
            match self.peek_char()? {
                // A..Z | a..z
                Some(0x41..=0x5A | 0x61..=0x7A) => {
                    *out = self.next_char()?.expect("Already checked.");
                }
                _ => return Ok(i),
            }
        }
        // Check the next character and return N+1 if it's alphabetic.
        match self.peek_char() {
            // A..Z | a..z
            Ok(Some(0x41..=0x5A | 0x61..=0x7A)) => Ok(N + 1),
            _ => Ok(N),
        }
    }

    /// Retrieves the next UTF-8 character.
    pub(crate) fn next_char(&mut self) -> Result<Option<u32>, Error> {
        let ch = if let Some(c) = self.peeked[0].take() {
            // Seldom is more than one character peeked.
            if self.peeked[1].is_some() {
                self.peeked.rotate_left(1);
            }
            Some(c)
        } else {
            self.iter.next_char()?
        };

        if let Some(ch) = ch {
            self.source_collector.collect_code_point(ch);
        }

        match ch {
            Some(0xD) => {
                // Try to take a newline if it's next, for windows "\r\n" newlines
                // Otherwise, treat as a Mac OS9 bare '\r' newline
                if self.peek_char()? == Some(0xA) {
                    self.peeked[0] = None;
                    self.peeked.rotate_left(1);
                    self.source_collector.collect_code_point(0xA);
                }
                self.next_line();
            }
            // '\n' | '\u{2028}' | '\u{2029}'
            Some(0xA | 0x2028 | 0x2029) => self.next_line(),
            Some(_) => self.next_column(),
            _ => {}
        }

        Ok(ch)
    }
}

/// Where `units` end that start at `start`. They do not end within a `\r\n` or a surrogate pair.
fn position_after(start: Position, units: &[u16]) -> Position {
    fn count(units: &[u16], wanted: impl Fn(u16) -> bool) -> usize {
        // Small sums in `u16` let the compiler look at eight units at once.
        units
            .chunks(1 << 12)
            .map(|part| {
                usize::from(
                    part.iter()
                        .map(|&unit| u16::from(wanted(unit)))
                        .sum::<u16>(),
                )
            })
            .sum()
    }
    fn pairs(units: &[u16], first: impl Fn(u16) -> bool, second: impl Fn(u16) -> bool) -> usize {
        if count(units, &first) == 0 {
            return 0;
        }
        units
            .windows(2)
            .filter(|pair| first(pair[0]) && second(pair[1]))
            .count()
    }
    let ends_line = |unit| matches!(unit, 0xA | 0xD | 0x2028 | 0x2029);
    let to_u32 = |count| u32::try_from(count).expect("a script is shorter than 4 GiB");

    let ends = count(units, ends_line);
    let (line, column, rest) = if ends == 0 {
        (start.line_number(), start.column_number(), units)
    } else {
        let lines = ends - pairs(units, |unit| unit == 0xD, |unit| unit == 0xA);
        let last = units
            .iter()
            .rposition(|&unit| ends_line(unit))
            .expect("there is one");
        (start.line_number() + to_u32(lines), 1, &units[last + 1..])
    };
    // A surrogate pair is one column.
    let columns = rest.len() - pairs(rest, is_high_surrogate, is_low_surrogate);
    Position::new(line, column + to_u32(columns))
}

impl<'a> From<&'a [u8]> for Cursor<UTF8Input<&'a [u8]>> {
    fn from(input: &'a [u8]) -> Self {
        Self::new(UTF8Input::new(input))
    }
}
