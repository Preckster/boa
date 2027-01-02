//! `formatRange` and `formatRangeToParts`, and what they and the accounting sign take from
//! `patterns.rs`.
//!
//! ICU4X has no number ranges. Both ends are formatted by themselves, and the range is put together
//! the way ICU does it, so that the text is that of SpiderMonkey and V8: a currency, unit or sign
//! that both ends have is written once where it is longer than one character (`3 - 5 €`, but
//! `$3 – $5`), and there are spaces around the separator where something is written twice.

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

/// The parts from the first to the last that belong to the number itself; what is before and after
/// them is the sign, the currency, the unit or the percent sign.
fn number_of(formatted: &FormattedNumber) -> std::ops::Range<usize> {
    let is_number = |kind: &str| {
        matches!(
            kind,
            "integer"
                | "group"
                | "decimal"
                | "fraction"
                | "infinity"
                | "compact"
                | "exponentSeparator"
                | "exponentMinusSign"
                | "exponentInteger"
        )
    };
    let len = formatted.parts.len();
    let start = formatted.parts.iter().position(|part| is_number(part.kind));
    let end = formatted
        .parts
        .iter()
        .rposition(|part| is_number(part.kind));
    match (start, end) {
        (Some(start), Some(end)) => start..end + 1,
        _ => 0..len,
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

        if x.text == y.text {
            let sign = patterns.approximately.trim_end();
            range.push(sign, "approximatelySign", "shared");
            range.push(&patterns.approximately[sign.len()..], "literal", "shared");
            range.extend(&x, 0..x.parts.len(), "shared");
            return range;
        }

        let (of_x, of_y) = (number_of(&x), number_of(&y));
        let has_affix = |number: &FormattedNumber, of: &std::ops::Range<usize>| {
            of.start > 0 || of.end < number.parts.len()
        };
        let same_affixes = pieces(&x, 0..of_x.start).eq(pieces(&y, 0..of_y.start))
            && pieces(&x, of_x.end..x.parts.len()).eq(pieces(&y, of_y.end..y.parts.len()));
        let affix_length: usize = pieces(&x, 0..of_x.start)
            .chain(pieces(&x, of_x.end..x.parts.len()))
            .map(|(_, text)| text.chars().count())
            .sum();
        let collapse = same_affixes && affix_length > 1;

        let mut separator = patterns.separator.to_owned();
        if !collapse
            && (has_affix(&x, &of_x) || has_affix(&y, &of_y))
            && !separator.starts_with(char::is_whitespace)
        {
            separator = format!(" {separator} ");
        }

        if collapse {
            range.extend(&x, 0..of_x.start, "shared");
            range.extend(&x, of_x.clone(), "startRange");
            range.push(&separator, "literal", "shared");
            range.extend(&y, of_y.clone(), "endRange");
            range.extend(&x, of_x.end..x.parts.len(), "shared");
        } else {
            range.extend(&x, 0..x.parts.len(), "startRange");
            range.push(&separator, "literal", "shared");
            range.extend(&y, 0..y.parts.len(), "endRange");
        }
        range
    }
}
