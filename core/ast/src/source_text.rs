use crate::{LinearPosition, LinearSpan};

/// Source text.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Debug)]
pub struct SourceText {
    source_text: Vec<u16>,
    /// Where the text starts in the whole script, if this is a part of it.
    #[cfg_attr(feature = "serde", serde(default))]
    base: usize,
}

impl SourceText {
    /// Constructs a new, empty `SourceText` with at least the specified capacity.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            source_text: Vec::with_capacity(capacity),
            base: 0,
        }
    }

    /// Constructs an empty `SourceText` for the part of a script that starts at `base`.
    #[must_use]
    pub fn new_part(base: LinearPosition, capacity: usize) -> Self {
        Self {
            source_text: Vec::with_capacity(capacity),
            base: base.pos(),
        }
    }

    /// The code units of a text that starts where its script does.
    #[must_use]
    pub fn into_code_units(self) -> Vec<u16> {
        debug_assert_eq!(self.base, 0, "a part of a script is not kept");
        self.source_text
    }

    /// How many bytes the text holds outside of this value.
    #[must_use]
    pub fn heap_size(&self) -> usize {
        self.source_text.capacity() * size_of::<u16>()
    }

    /// Get current `LinearPosition`.
    #[must_use]
    pub fn cur_linear_position(&self) -> LinearPosition {
        LinearPosition::new(self.base + self.source_text.len())
    }

    /// Get code points from `pos` to the current end.
    #[must_use]
    pub fn get_code_points_from_pos(&self, pos: LinearPosition) -> &[u16] {
        &self.source_text[pos.pos() - self.base..]
    }

    /// Get code points within `span`.
    #[must_use]
    pub fn get_code_points_from_span(&self, span: LinearSpan) -> &[u16] {
        &self.source_text[span.start().pos() - self.base..span.end().pos() - self.base]
    }

    /// Remove last code point.
    #[inline]
    pub fn remove_last_code_point(&mut self) {
        self.source_text.pop();
    }

    /// Collect code point.
    ///
    /// # Panics
    ///
    /// On invalid code point.
    #[inline]
    pub fn collect_code_point(&mut self, cp: u32) {
        if let Ok(cu) = cp.try_into() {
            self.push(cu);
            return;
        }
        let cp = cp - 0x10000;
        let cu1 = (cp / 0x400 + 0xD800)
            .try_into()
            .expect("Invalid code point");
        let cu2 = (cp % 0x400 + 0xDC00)
            .try_into()
            .expect("Invalid code point");
        self.push(cu1);
        self.push(cu2);
    }

    /// Collect code units, as they are in the source.
    pub fn collect_code_units(&mut self, units: &[u16]) {
        self.source_text.extend_from_slice(units);
    }

    #[inline]
    fn push(&mut self, cp: u16) {
        self.source_text.push(cp);
    }
}

const DEFAULT_CAPACITY: usize = 4 * 1024;

impl Default for SourceText {
    fn default() -> Self {
        Self::with_capacity(DEFAULT_CAPACITY)
    }
}
