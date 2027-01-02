//! What ICU4X's field sets cannot say, done on the parts of the text that they give, and the
//! fields that `resolvedOptions` reports.
//!
//! ICU4X has one length for a whole field set, no minutes or seconds without the hour, no flexible
//! day periods and no interval formats.

use icu_datetime::preferences::HourCycle as IcuHourCycle;

use super::options::{DayPeriod, FormatOptions};

/// One part of the text: its `formatToParts` type and its text.
pub(super) type TextPart = (&'static str, String);

/// The width of each field in a pattern: how often its letter stands there, 0 if it does not.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Widths {
    pub(super) year: usize,
    pub(super) month: usize,
    pub(super) day: usize,
    pub(super) hour: usize,
    pub(super) minute: usize,
    pub(super) second: usize,
}

impl Widths {
    /// The widths of the fields of a pattern of CLDR. The text between apostrophes is no field.
    pub(super) fn of_pattern(pattern: &str) -> Self {
        let mut widths = Self::default();
        for c in pattern.split('\'').step_by(2).flat_map(str::chars) {
            let width = match c {
                'y' => &mut widths.year,
                'M' | 'L' => &mut widths.month,
                'd' => &mut widths.day,
                'h' | 'H' | 'K' | 'k' => &mut widths.hour,
                'm' => &mut widths.minute,
                's' => &mut widths.second,
                _ => continue,
            };
            *width += 1;
        }
        widths
    }
}

/// The moment that is formatted, as far as the parts need its numbers.
#[derive(Debug, Clone, Copy)]
pub(super) struct Clock {
    pub(super) month: u8,
    pub(super) day: u8,
    pub(super) hour: u8,
    pub(super) minute: u8,
    pub(super) second: u8,
}

fn is_time_field(kind: &str) -> bool {
    matches!(
        kind,
        "hour" | "minute" | "second" | "fractionalSecond" | "dayPeriod"
    )
}

/// ICU4X writes a time from the hour on. Where no hour is asked for, the run of the time is cut to
/// what goes from the first to the last field that is asked for (`mm:ss`).
pub(super) fn cut_time(parts: &mut Vec<TextPart>, options: &FormatOptions) {
    if options.has_hour() || !options.has_time_defaults() {
        return;
    }
    if options.is_day_period_alone() {
        if parts.iter().any(|(kind, _)| *kind == "dayPeriod") {
            parts.retain(|(kind, _)| *kind == "dayPeriod");
        }
        return;
    }
    let Some(first) = parts.iter().position(|(kind, _)| is_time_field(kind)) else {
        return;
    };
    let last = parts
        .iter()
        .rposition(|(kind, _)| is_time_field(kind))
        .unwrap_or(first);
    let wanted = |kind: &str| match kind {
        "minute" => options.has_minute(),
        "second" => options.has_second(),
        "fractionalSecond" => options.fractional_second_digits().is_some(),
        // A day period without an hour.
        "dayPeriod" => options.day_period().is_some(),
        _ => false,
    };
    let run = &parts[first..=last];
    let (Some(from), Some(to)) = (
        run.iter().position(|(kind, _)| wanted(kind)),
        run.iter().rposition(|(kind, _)| wanted(kind)),
    ) else {
        return;
    };
    let kept = run[from..=to].to_vec();
    parts.splice(first..=last, kept);
}

/// The zero of the numbering system in which `digit` stands for `value`.
fn zero_of(digit: char, value: u8) -> Option<char> {
    // The digits of `hanidec` do not follow each other.
    if "〇一二三四五六七八九".contains(digit) {
        return Some('〇');
    }
    char::from_u32(u32::from(digit).checked_sub(u32::from(value))?)
}

/// Gives the numbers below ten the width that is asked for: `2-digit` has its zero, and a minute or
/// second that stands alone as `numeric` has none.
pub(super) fn set_widths(
    parts: &mut [TextPart],
    options: &FormatOptions,
    clock: Clock,
    hour_cycle: Option<IcuHourCycle>,
    gregorian: bool,
) {
    let alone = !(options.has_hour() || options.has_minute() && options.has_second());
    for (kind, text) in parts {
        let (value, two_digit, bare) = match *kind {
            "month" if gregorian => (clock.month, options.has_two_digit_month(), false),
            "day" if gregorian => (clock.day, options.has_two_digit_day(), false),
            "hour" => {
                let value = match hour_cycle {
                    Some(IcuHourCycle::H11) => clock.hour % 12,
                    Some(IcuHourCycle::H12) => (clock.hour + 11) % 12 + 1,
                    _ => clock.hour,
                };
                (value, options.has_two_digit_hour(), false)
            }
            "minute" => {
                let two_digit = options.has_two_digit_minute();
                (clock.minute, two_digit, alone && !two_digit)
            }
            "second" => {
                let two_digit = options.has_two_digit_second();
                (clock.second, two_digit, alone && !two_digit)
            }
            _ => continue,
        };
        if value >= 10 {
            continue;
        }
        let mut chars = text.chars();
        let (first, second) = (chars.next(), chars.next());
        match (first, second) {
            (Some(digit), None) if two_digit => {
                if let Some(zero) = zero_of(digit, value) {
                    text.insert(0, zero);
                }
            }
            (Some(zero), Some(_)) if bare => {
                text.drain(..zero.len_utf8());
            }
            _ => {}
        }
    }
}

/// The flexible day period of CLDR's English: ICU4X has only AM and PM. Noon is the minute of
/// noon, as far as the text shows the time.
pub(super) fn english_day_period(
    width: DayPeriod,
    clock: Clock,
    options: &FormatOptions,
) -> &'static str {
    let on_the_dot = (!options.has_minute() || clock.minute == 0)
        && (!options.has_second() || clock.second == 0);
    match clock.hour {
        12 if on_the_dot => match width {
            DayPeriod::Narrow => "n",
            _ => "noon",
        },
        6..12 => "in the morning",
        12..18 => "in the afternoon",
        18..21 => "in the evening",
        _ => "at night",
    }
}

/// The shorter range of English dates with a written month (`Jan 3 – 5, 2019`,
/// `Jan 3 – Mar 4, 2019`): where in the parts the two ends differ, if the rest is the same.
/// Where the text names no year, the caller says whether both ends are in one.
pub(super) fn range_segment(
    first: &[TextPart],
    second: &[TextPart],
    weekday: bool,
    same_year: bool,
) -> Option<(usize, usize)> {
    if first.len() != second.len() {
        return None;
    }
    let month_differs = first
        .iter()
        .zip(second)
        .any(|(a, b)| a.0 == "month" && a != b);
    let in_segment = |kind: &str| {
        kind == "day" || ((month_differs || weekday) && matches!(kind, "month" | "weekday"))
    };
    let start = first.iter().position(|(kind, _)| in_segment(kind))?;
    let end = first.iter().rposition(|(kind, _)| in_segment(kind))?;
    let same_outside = first
        .iter()
        .zip(second)
        .enumerate()
        .all(|(i, (a, b))| (start..=end).contains(&i) || a == b);
    let year_inside = first[start..=end].iter().any(|(kind, _)| *kind == "year");
    let year_shown = first.iter().any(|(kind, _)| *kind == "year");
    (same_outside && !year_inside && (year_shown || same_year)).then_some((start, end))
}
