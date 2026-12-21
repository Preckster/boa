//! A sink for ICU4X's `Writeable` output that keeps the text and the annotated parts.
//!
//! `Intl.DateTimeFormat` formats into it, so that the numeric date of `numeric_date.rs` can take the
//! place of the date that ICU4X wrote, parts and all.

use core::fmt;

use writeable::{Part, PartsWrite};

/// One annotated range of the text, in bytes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Span {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) part: Part,
}

/// The text written to it and the parts that ICU4X annotated. A part is recorded when it ends, so
/// a part that holds others comes after them.
#[derive(Debug, Clone, Default)]
pub(crate) struct PartsBuffer {
    pub(crate) text: String,
    pub(crate) spans: Vec<Span>,
}

impl fmt::Write for PartsBuffer {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        // CLDR 42 put U+202F, a narrow no-break space, before AM and PM. SpiderMonkey and V8 give an
        // ordinary space again, because pages split and match the text on it, so the same line
        // gives the same text here.
        if s.contains('\u{202f}') {
            self.text
                .push_str(&cow_utils::CowUtils::cow_replace(s, '\u{202f}', " "));
        } else {
            self.text.push_str(s);
        }
        Ok(())
    }
}

impl PartsWrite for PartsBuffer {
    type SubPartsWrite = Self;

    fn with_part(
        &mut self,
        part: Part,
        mut f: impl FnMut(&mut Self::SubPartsWrite) -> fmt::Result,
    ) -> fmt::Result {
        let start = self.text.len();
        f(self)?;
        let end = self.text.len();
        self.spans.push(Span { start, end, part });
        Ok(())
    }
}

impl PartsBuffer {
    /// Puts `other` in place of the bytes `start..end` of the text, with its parts, and moves the
    /// parts after the range. The parts that were inside the range are dropped.
    pub(crate) fn replace_range(&mut self, start: usize, end: usize, other: Self) {
        let new_len = other.text.len();
        self.text.replace_range(start..end, &other.text);
        let mut spans = Vec::with_capacity(self.spans.len() + other.spans.len());
        for span in self.spans.drain(..) {
            if span.start >= start && span.end <= end {
                continue;
            }
            let shift = |at: usize| {
                if at >= end {
                    at - (end - start) + new_len
                } else {
                    at
                }
            };
            spans.push(Span {
                start: shift(span.start),
                end: shift(span.end),
                part: span.part,
            });
        }
        for span in other.spans {
            spans.push(Span {
                start: span.start + start,
                end: span.end + start,
                part: span.part,
            });
        }
        self.spans = spans;
    }
}
