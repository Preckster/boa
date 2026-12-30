use super::ReadChar;
use std::io;

/// Input for UTF-16 encoded sources.
#[derive(Debug)]
pub struct UTF16Input<'a> {
    input: &'a [u16],
    index: usize,
}

impl<'a> UTF16Input<'a> {
    /// Creates a new `UTF16Input` from a UTF-16 encoded slice e.g. <code>[&\[u16\]][slice]</code>.
    ///
    /// [slice]: std::slice
    #[must_use]
    pub const fn new(input: &'a [u16]) -> Self {
        Self { input, index: 0 }
    }

    // use `#[cold]` to hint to branch predictor that surrogate pairs are rare
    #[cold]
    fn handle_surrogate_pair(&mut self, u1: u16) -> u32 {
        let Some(u2) = self.input.get(self.index).copied() else {
            return u1.into();
        };

        // If the code unit is not a low surrogate, it is not a surrogate pair.
        if !is_low_surrogate(u2) {
            return u1.into();
        }

        self.index += 1;

        code_point_from_surrogates(u1, u2)
    }
}

impl ReadChar for UTF16Input<'_> {
    /// Retrieves the next unchecked char in u32 code point.
    fn next_char(&mut self) -> io::Result<Option<u32>> {
        let Some(u1) = self.input.get(self.index).copied() else {
            return Ok(None);
        };

        self.index += 1;

        // If the code unit is not a high surrogate, it is not the start of a surrogate pair.
        if !is_high_surrogate(u1) {
            return Ok(Some(u1.into()));
        }

        Ok(Some(self.handle_surrogate_pair(u1)))
    }

    fn units_left(&self) -> Option<usize> {
        Some(self.input.len() - self.index)
    }

    fn take_units(&mut self, count: usize) -> Option<&[u16]> {
        let rest = &self.input[self.index..];
        let mut units = &rest[..count.min(rest.len())];
        if let [before @ .., last] = units
            && (*last == 0xD || is_high_surrogate(*last))
        {
            units = before;
        }
        self.index += units.len();
        Some(units)
    }

    #[inline]
    fn take_run(&mut self, wanted: impl Fn(u16) -> bool) -> &[u16] {
        let rest = &self.input[self.index..];
        let count = rest
            .iter()
            .position(|&unit| !wanted(unit))
            .unwrap_or(rest.len());
        self.index += count;
        &rest[..count]
    }

    #[inline]
    fn units_ahead(&self, behind: usize) -> &[u16] {
        &self.input[self.index - behind..]
    }

    #[inline]
    fn advance(&mut self, count: usize) {
        self.index += count;
    }

    fn read_rest(&mut self, units: &mut Vec<u16>) -> io::Result<()> {
        units.extend_from_slice(&self.input[self.index..]);
        self.index = self.input.len();
        Ok(())
    }
}

const SURROGATE_HIGH_START: u16 = 0xD800;
const SURROGATE_HIGH_END: u16 = 0xDBFF;
const SURROGATE_LOW_START: u16 = 0xDC00;
const SURROGATE_LOW_END: u16 = 0xDFFF;

pub(crate) fn is_high_surrogate(b: u16) -> bool {
    (SURROGATE_HIGH_START..=SURROGATE_HIGH_END).contains(&b)
}

pub(crate) fn is_low_surrogate(b: u16) -> bool {
    (SURROGATE_LOW_START..=SURROGATE_LOW_END).contains(&b)
}

fn code_point_from_surrogates(high: u16, low: u16) -> u32 {
    (((u32::from(high & 0x3ff)) << 10) | u32::from(low & 0x3ff)) + 0x1_0000
}
