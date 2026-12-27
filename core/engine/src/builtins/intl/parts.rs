//! A sink for ICU4X's `Writeable` output that keeps the text and the annotated parts.
//!
//! `Intl.DateTimeFormat` formats into it, so that the numeric date of `numeric_date.rs` can take the
//! place of the date that ICU4X wrote, parts and all; `Intl.NumberFormat` formats into it to give
//! `formatToParts` the parts of the number.

use core::fmt;
use smallvec::smallvec;

use writeable::{Part, PartsWrite};

use crate::{
    Context, JsExpect, JsResult, JsValue,
    builtins::{Array, OrdinaryObject},
    js_string,
};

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
    /// Keep U+202F as it is: it is the group separator of French numbers, which SpiderMonkey and V8
    /// keep, and not only the space before AM and PM.
    pub(crate) keep_narrow_spaces: bool,
}

impl fmt::Write for PartsBuffer {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        // CLDR 42 put U+202F, a narrow no-break space, before AM and PM. SpiderMonkey and V8 give an
        // ordinary space again, because pages split and match the text on it, so the same line
        // gives the same text here.
        if s.contains('\u{202f}') && !self.keep_narrow_spaces {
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

    /// The text cut at every place where a span of the `categories` or the gap between two begins
    /// or ends: `(start, end, part)` of each piece, with `None` for text that no span of those
    /// categories covers. Where spans are nested, the innermost one that is in `categories` gives
    /// the part.
    pub(crate) fn pieces(&self, categories: &[&str]) -> Vec<(usize, usize, Option<Part>)> {
        // The index of the innermost span that covers each byte; spans are in the order they end,
        // so an inner span comes before the one around it and the first one written to a byte stays.
        let mut owner: Vec<Option<usize>> = vec![None; self.text.len()];
        for (index, span) in self.spans.iter().enumerate() {
            if !categories.contains(&span.part.category) {
                continue;
            }
            for slot in &mut owner[span.start..span.end] {
                if slot.is_none() {
                    *slot = Some(index);
                }
            }
        }
        let mut pieces = Vec::new();
        let mut start = 0;
        for at in 1..=owner.len() {
            if at == owner.len() || owner[at] != owner[start] {
                pieces.push((start, at, owner[start].map(|index| self.spans[index].part)));
                start = at;
            }
        }
        pieces
    }
}

/// One element of what `formatToParts` returns: the type, the text, and a property that some
/// of the parts have besides (`source` of `formatRangeToParts`, `unit` of `Intl.RelativeTimeFormat`).
pub(crate) struct ArrayPart<'a> {
    pub(crate) kind: &'a str,
    pub(crate) value: &'a str,
    pub(crate) extra: Option<(&'static str, &'a str)>,
}

impl<'a> ArrayPart<'a> {
    pub(crate) const fn new(kind: &'a str, value: &'a str) -> Self {
        Self {
            kind,
            value,
            extra: None,
        }
    }
}

/// The array that `formatToParts` returns: one object `{ type, value }` for each of `parts`.
pub(crate) fn parts_to_array<'a>(
    parts: impl IntoIterator<Item = ArrayPart<'a>>,
    context: &mut Context,
) -> JsResult<JsValue> {
    let result = Array::array_create(0, None, context)
        .js_expect("creating an empty array with default proto must not fail")?;
    for (n, part) in parts.into_iter().enumerate() {
        let object = context
            .intrinsics()
            .templates()
            .ordinary_object()
            .create(OrdinaryObject, smallvec![]);
        object
            .create_data_property_or_throw(js_string!("type"), js_string!(part.kind), context)
            .js_expect("operation must not fail per the spec")?;
        object
            .create_data_property_or_throw(js_string!("value"), js_string!(part.value), context)
            .js_expect("operation must not fail per the spec")?;
        if let Some((name, value)) = part.extra {
            object
                .create_data_property_or_throw(js_string!(name), js_string!(value), context)
                .js_expect("operation must not fail per the spec")?;
        }
        result
            .create_data_property_or_throw(n, object, context)
            .js_expect("operation must not fail per the spec")?;
    }
    Ok(result.into())
}
