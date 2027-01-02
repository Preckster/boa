//! The numeric date of `Intl.DateTimeFormat`: year, month and day, or two of them, all as numbers.
//!
//! ICU4X formats a date from the date patterns of the locale (`dateFormats` of CLDR: short, medium,
//! long, full), and has no skeletons. For the numeric date the short pattern is the nearest, and it is
//! not the same text as SpiderMonkey's and V8's, which ask ICU for the skeleton `yMd`: `1/15/20`
//! for `en-US` against `1/15/2020`, `15.01.20` for `de-DE` against `15.1.2020`, `15-01-2020` for `nl-NL`
//! against `15-1-2020`. The patterns of those skeletons (`availableFormats` of CLDR) are in
//! `numeric_patterns.rs`; this file picks one and formats the date with it, in place of the date that
//! ICU4X formatted.

use icu_calendar::Gregorian;
use icu_datetime::{
    DateTimeFormatter, DateTimeFormatterPreferences,
    fieldsets::{YMD, enums::CompositeFieldSet},
    input::ZonedDateTime,
    pattern::{DateTimePattern, FixedCalendarDateTimeNames},
};
use icu_locale::{LanguageIdentifier, LocaleExpander};
use icu_provider::buf::BufferProvider;
use icu_time::{TimeZoneInfo, zone::models::AtTime};
use std::sync::Arc;
use writeable::{TryWriteable, Writeable};

use super::numeric_patterns::PATTERNS;
use crate::builtins::intl::parts::PartsBuffer;

/// Which fields a numeric date has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NumericSkeleton {
    /// `yMd`
    YearMonthDay,
    /// `yM`
    YearMonth,
    /// `Md`
    MonthDay,
}

/// How wide the script asked for the fields: `false` is `"numeric"` (the pattern's own width),
/// `true` is `"2-digit"`.
#[derive(Debug, Clone, Copy)]
pub(super) struct NumericWidths {
    pub(super) year_two_digit: bool,
    pub(super) month_two_digit: bool,
    pub(super) day_two_digit: bool,
}

/// What formats the date of a `DateTimeFormat` that has a numeric date.
#[derive(Debug, Clone)]
pub(crate) struct NumericDate {
    pattern: Arc<DateTimePattern>,
    names: FixedCalendarDateTimeNames<Gregorian, YMD>,
    /// ICU4X's formatter of the date alone, to find the date in the text of date and time; `None`
    /// when the text is the date alone.
    icu_date: Option<DateTimeFormatter<CompositeFieldSet>>,
}

impl NumericDate {
    /// The numeric date with the pattern of [`pattern_for`], or `None` if there is none (the text
    /// then stays what ICU4X made).
    pub(super) fn try_new(
        pattern: &str,
        preferences: DateTimeFormatterPreferences,
        provider: &(impl BufferProvider + ?Sized),
        icu_date: Option<DateTimeFormatter<CompositeFieldSet>>,
    ) -> Option<Self> {
        let pattern: DateTimePattern = pattern.parse().ok()?;
        let names = FixedCalendarDateTimeNames::<Gregorian, YMD>::try_new_with_buffer_provider(
            provider,
            preferences,
        )
        .ok()?;
        Some(Self {
            pattern: Arc::new(pattern),
            names,
            icu_date,
        })
    }

    /// Puts the date of the text in `buffer` (the text that ICU4X made for `zdt`) in the form of the
    /// numeric date.
    pub(super) fn apply(
        &self,
        buffer: &mut PartsBuffer,
        zdt: &ZonedDateTime<icu_calendar::Iso, TimeZoneInfo<AtTime>>,
    ) {
        let date = zdt.date.to_calendar(Gregorian);
        let mut own = PartsBuffer::default();
        let formatted = self
            .names
            .with_pattern_unchecked(&self.pattern)
            .format(&date);
        if !matches!(formatted.try_write_to_parts(&mut own), Ok(Ok(()))) {
            return;
        }
        let range = match &self.icu_date {
            // The date alone is the whole text.
            None => 0..buffer.text.len(),
            Some(icu_date) => {
                let mut text = PartsBuffer::default();
                if icu_date.format(zdt).write_to_parts(&mut text).is_err() || text.text.is_empty() {
                    return;
                }
                let Some(start) = buffer.text.find(&text.text) else {
                    return;
                };
                start..start + text.text.len()
            }
        };
        buffer.replace_range(range.start, range.end, own);
    }
}

/// The patterns of the `iso8601` calendar, the same in every locale, in the order of `PATTERNS`.
const ISO8601_PATTERNS: [&str; 3] = ["y-MM-dd", "y-MM", "MM-dd"];

/// The pattern for the skeleton in the locale, with the widths that the script asked for.
pub(super) fn pattern_for(
    id: &LanguageIdentifier,
    expander: &LocaleExpander,
    iso8601: bool,
    skeleton: NumericSkeleton,
    widths: NumericWidths,
) -> Option<String> {
    let mut candidates = vec![id.to_string()];
    let mut maximal = id.clone();
    expander.maximize(&mut maximal);
    candidates.push(maximal.to_string());
    maximal.region = None;
    candidates.push(maximal.to_string());
    if id.region.is_some() {
        let mut language_region = LanguageIdentifier::UNKNOWN;
        language_region.language = id.language;
        language_region.region = id.region;
        candidates.push(language_region.to_string());
    }
    candidates.push(id.language.to_string());
    candidates.push("und".to_owned());

    let patterns = if iso8601 {
        &ISO8601_PATTERNS
    } else {
        candidates.iter().find_map(|candidate| {
            PATTERNS
                .binary_search_by_key(&candidate.as_str(), |(locale, _)| locale)
                .ok()
                .map(|index| &PATTERNS[index].1)
        })?
    };
    let pattern = match skeleton {
        NumericSkeleton::YearMonthDay => patterns[0],
        NumericSkeleton::YearMonth => patterns[1],
        NumericSkeleton::MonthDay => patterns[2],
    };
    widen(pattern, widths)
}

/// The pattern with the fields as wide as the script asked: `"2-digit"` makes `y` `yy`, `M` `MM` and
/// `d` `dd`; `"numeric"` leaves the width that the pattern has. `None` if the pattern has a field
/// that is not a number.
fn widen(pattern: &str, widths: NumericWidths) -> Option<String> {
    let mut result = String::with_capacity(pattern.len() + 3);
    let mut quoted = false;
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' {
            quoted = !quoted;
            result.push(c);
            continue;
        }
        if quoted || !c.is_ascii_alphabetic() {
            result.push(c);
            continue;
        }
        let mut run = 1;
        while chars.next_if_eq(&c).is_some() {
            run += 1;
        }
        let (letter, two_digit) = match c {
            'y' => ('y', widths.year_two_digit),
            'M' | 'L' => (c, widths.month_two_digit),
            'd' => ('d', widths.day_two_digit),
            _ => return None,
        };
        if letter == 'y' && two_digit {
            run = 2;
        } else if letter != 'y' && two_digit {
            run = run.max(2);
        }
        for _ in 0..run {
            result.push(letter);
        }
    }
    Some(result)
}
