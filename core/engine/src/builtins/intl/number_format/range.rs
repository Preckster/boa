//! `formatRange` and `formatRangeToParts`, and what they and the accounting sign take from
//! `patterns.rs`.
//!
//! ICU4X has no number ranges. Both ends are formatted by themselves, and the range is put together
//! the way ICU does it (`numrange_impl.cpp`), so that the text is that of SpiderMonkey and V8: the
//! name of a unit is written once; a currency, sign or compact name that both ends have is written
//! once where it is longer than one character (`3 - 5 €`, but `$3 – $5`), an exponent never; and
//! there are spaces around the separator where something is written twice.

use icu_locale::Locale;

use super::{FormattedNumber, IntlMathematicalValue, NumberFormat, patterns::PATTERNS};

/// What CLDR says of a locale's numbers and ICU4X does not.
#[derive(Debug, Clone, Copy)]
pub(super) struct Patterns {
    /// Whether the accounting format puts a negative amount in parentheses, with Latin digits.
    pub(super) latin_parentheses: bool,
    /// The same with the digits of the locale's own numbering system.
    pub(super) native_parentheses: bool,
    separator: &'static str,
    approximately: &'static str,
}

pub(super) fn patterns(locale: &Locale) -> Patterns {
    let id = locale.id.to_string();
    let mut name = id.as_str();
    loop {
        if let Ok(at) = PATTERNS.binary_search_by_key(&name, |entry| entry.0) {
            let (_, latin_parentheses, native_parentheses, separator, approximately) = PATTERNS[at];
            return Patterns {
                latin_parentheses,
                native_parentheses,
                separator,
                approximately,
            };
        }
        let Some((shorter, _)) = name.rsplit_once('-') else {
            return Patterns {
                latin_parentheses: false,
                native_parentheses: false,
                separator: "\u{2013}",
                approximately: "~",
            };
        };
        name = shorter;
    }
}

/// The text of a range, its parts, and the `source` of each part.
#[derive(Debug, Default)]
pub(super) struct FormattedRange {
    pub(super) number: FormattedNumber,
    pub(super) sources: Vec<&'static str>,
}

impl FormattedRange {
    fn push(&mut self, text: &str, kind: &'static str, source: &'static str) {
        if !text.is_empty() {
            self.number.extend(&FormattedNumber::symbol(text, kind));
            self.sources.push(source);
        }
    }

    /// Appends the parts `parts` of `number`.
    fn extend(
        &mut self,
        number: &FormattedNumber,
        parts: std::ops::Range<usize>,
        source: &'static str,
    ) {
        for part in &number.parts[parts] {
            self.push(&number.text[part.start..part.end], part.kind, source);
        }
    }
}

/// Where the layers of a formatted number are, as ICU has them. From the outside in: the name of a
/// unit with its space, before `outer_end` and from `outer_start` on; the sign, parentheses,
/// currency, percent sign and compact name, between that and `number`; the exponent, which ends
/// `number`.
struct Layers {
    outer_end: usize,
    number: std::ops::Range<usize>,
    outer_start: usize,
    exponent: bool,
    /// Whether the digits were found; without them the whole text counts as the number.
    has_digits: bool,
}

fn layers(formatted: &FormattedNumber) -> Layers {
    let is_digits = |kind: &str| {
        matches!(
            kind,
            "integer" | "group" | "decimal" | "fraction" | "infinity"
        )
    };
    let parts = &formatted.parts;
    let len = parts.len();
    let first = parts.iter().position(|part| is_digits(part.kind));
    let last = parts.iter().rposition(|part| is_digits(part.kind));
    let (Some(start), Some(last)) = (first, last) else {
        return Layers {
            outer_end: 0,
            number: 0..len,
            outer_start: len,
            exponent: false,
            has_digits: false,
        };
    };
    let end = parts
        .iter()
        .rposition(|part| part.kind.starts_with("exponent"))
        .map_or(last + 1, |at| at + 1);

    let mut outer_end = 0;
    if let Some(unit) = parts[..start].iter().rposition(|part| part.kind == "unit") {
        outer_end = unit + 1;
        while outer_end < start && parts[outer_end].kind == "literal" {
            outer_end += 1;
        }
    }
    let mut outer_start = len;
    if let Some(unit) = parts[end..].iter().position(|part| part.kind == "unit") {
        outer_start = end + unit;
        while outer_start > end && parts[outer_start - 1].kind == "literal" {
            outer_start -= 1;
        }
    }

    Layers {
        outer_end,
        number: start..end,
        outer_start,
        exponent: end > last + 1,
        has_digits: true,
    }
}

/// The types and texts of the parts.
fn pieces(
    formatted: &FormattedNumber,
    parts: std::ops::Range<usize>,
) -> impl Iterator<Item = (&str, &str)> {
    formatted.parts[parts]
        .iter()
        .map(|part| (part.kind, &formatted.text[part.start..part.end]))
}

impl NumberFormat {
    /// [`PartitionNumberRangePattern ( numberFormat, x, y )`][spec]; neither value is `NaN`.
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-partitionnumberrangepattern
    pub(super) fn format_range_of(
        &self,
        x: &mut IntlMathematicalValue,
        y: &mut IntlMathematicalValue,
    ) -> FormattedRange {
        let x = self.format(x);
        let y = self.format(y);
        let patterns = patterns(&self.locale);
        let mut range = FormattedRange::default();

        let (a, b) = (layers(&x), layers(&y));

        if x.text == y.text {
            // The sign stands inside the name of a unit.
            range.extend(&x, 0..a.outer_end, "shared");
            range.push(patterns.approximately, "approximatelySign", "shared");
            range.extend(&x, a.outer_end..x.parts.len(), "shared");
            return range;
        }

        // The middle layer is written once where both ends have the same and it is longer than one
        // character.
        let has_digits = a.has_digits && b.has_digits;
        let same_middle = pieces(&x, a.outer_end..a.number.start)
            .eq(pieces(&y, b.outer_end..b.number.start))
            && pieces(&x, a.number.end..a.outer_start).eq(pieces(&y, b.number.end..b.outer_start));
        let middle_length: usize = pieces(&x, a.outer_end..a.number.start)
            .chain(pieces(&x, a.number.end..a.outer_start))
            .map(|(_, text)| text.chars().count())
            .sum();
        let collapse = has_digits && same_middle && middle_length > 1;

        // Spaces where something that the first end has is written twice, as an exponent always is.
        let spaces = !has_digits || a.exponent || (!collapse && middle_length > 0);
        let mut separator = patterns.separator.to_owned();
        if spaces && !separator.starts_with(char::is_whitespace) {
            separator = format!(" {separator} ");
        }

        // The name of a unit is written once, with the plural of the second end.
        range.extend(&y, 0..b.outer_end, "shared");
        if collapse {
            range.extend(&x, a.outer_end..a.number.start, "shared");
            range.extend(&x, a.number.clone(), "startRange");
            range.push(&separator, "literal", "shared");
            range.extend(&y, b.number.clone(), "endRange");
            range.extend(&x, a.number.end..a.outer_start, "shared");
        } else {
            range.extend(&x, a.outer_end..a.outer_start, "startRange");
            range.push(&separator, "literal", "shared");
            range.extend(&y, b.outer_end..b.outer_start, "endRange");
        }
        range.extend(&y, b.outer_start..y.parts.len(), "shared");
        range
    }
}
