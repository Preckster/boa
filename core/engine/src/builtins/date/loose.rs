//! The date texts that the specification leaves to the implementation.
//!
//! `Date.parse` has to read the [Date Time String Format][spec-format] and what `toString` and
//! `toUTCString` write. Pages give it much more (`2026/12/26`, `December 26, 2026 10:00 PM`,
//! `26-Dec-26`, `2026-12-26 10:00:00 -0500`), and browsers agree on most of it. [`parse`] reads those
//! texts with the values that `SpiderMonkey` gives, and refuses what it refuses.
//!
//! The text is read once from left to right. Every number goes into the first field that is still
//! empty and that the characters next to it allow; what the first of three numbers was, a month, a
//! day or a year, is settled at the end ([`Reader::finish`]).
//!
//! [spec-format]: https://tc39.es/ecma262/#sec-date-time-string-format

use super::utils::{MS_PER_MINUTE, make_date, make_day, make_time, time_clip, utc_t};
use crate::{JsStr, context::HostHooks};

const MONTHS: [&[u8; 3]; 12] = [
    b"jan", b"feb", b"mar", b"apr", b"may", b"jun", b"jul", b"aug", b"sep", b"oct", b"nov", b"dec",
];

/// The time zones that have a name, with the minutes to add to their time to get UTC.
const ZONES: [(&[u8], i32); 12] = [
    (b"gmt", 0),
    (b"utc", 0),
    (b"ut", 0),
    (b"z", 0),
    (b"edt", 4 * 60),
    (b"est", 5 * 60),
    (b"cdt", 5 * 60),
    (b"cst", 6 * 60),
    (b"mdt", 6 * 60),
    (b"mst", 7 * 60),
    (b"pdt", 7 * 60),
    (b"pst", 8 * 60),
];

/// Parses a text that is not in the Date Time String Format. Gives the time value (`NaN` for a date
/// that is too far away), or `None` for a text that is no date.
pub(super) fn parse(text: JsStr<'_>, hooks: &dyn HostHooks) -> Option<f64> {
    let mut reader = Reader {
        text,
        at: 0,
        date: Fields::default(),
        before: None,
        named_month: false,
        utc_named: false,
        offset_sign: None,
    };
    reader.leading_words()?;
    let dashed = reader.dashed_date();
    if dashed && matches!(reader.peek(), Some(b'T' | b':' | b'+')) {
        return None;
    }
    while reader.at < text.len() {
        reader.step()?;
    }
    reader.finish(dashed, hooks)
}

/// A year without its century: 0 to 49 are in this one, 50 to 99 in the last.
fn full_year(year: i32) -> i32 {
    match year {
        0..50 => year + 2000,
        50..100 => year + 1900,
        _ => year,
    }
}

/// A run of digits.
#[derive(Clone, Copy)]
struct Number {
    value: i32,
    digits: usize,
}

#[derive(Default)]
struct Fields {
    /// 1 to 12, or, until [`Reader::finish`], whatever the first number was.
    month: Option<i32>,
    day: Option<i32>,
    year: Option<i32>,
    /// The year has four digits or more, so it is no day.
    year_in_full: bool,
    year_negative: bool,
    hour: Option<i32>,
    minute: Option<i32>,
    second: Option<i32>,
    millisecond: i32,
    /// Minutes to add to get UTC. `None` is local time.
    zone: Option<i32>,
}

struct Reader<'a> {
    text: JsStr<'a>,
    at: usize,
    date: Fields,
    /// The `/`, `:`, `+` or `-` that stands before the next number.
    before: Option<u8>,
    named_month: bool,
    /// `GMT`, `UTC`, `UT` or `Z` was read: an offset may follow.
    utc_named: bool,
    /// An offset with a sign was read, and this is what one minute of it adds: its minutes may
    /// follow as a number of their own (`+05:30`).
    offset_sign: Option<i32>,
}

impl Reader<'_> {
    /// The character at `index`. One that is not ASCII is `0xFF`, which is part of no date, but for
    /// the narrow space that `toLocaleString` may write before AM and PM.
    fn char_at(&self, index: usize) -> Option<u8> {
        match self.text.get(index)? {
            0x202F => Some(b' '),
            c => Some(u8::try_from(c).ok().filter(u8::is_ascii).unwrap_or(0xFF)),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.char_at(self.at)
    }

    fn eat(&mut self, expected: u8) -> Option<()> {
        (self.peek()? == expected).then(|| self.at += 1)
    }

    /// The number here, if there is one with at most `max` digits before the next character is
    /// looked at (more digits stay unread). A number that does not fit is `None`.
    fn number(&mut self, max: usize) -> Option<Number> {
        let start = self.at;
        let mut value = 0_i32;
        while self.at - start < max
            && let Some(digit @ b'0'..=b'9') = self.peek()
        {
            value = value
                .checked_mul(10)?
                .checked_add(i32::from(digit - b'0'))?;
            self.at += 1;
        }
        let digits = self.at - start;
        (digits > 0).then_some(Number { value, digits })
    }

    /// Goes to the end of the letters here, and gives where they began.
    fn word(&mut self) -> usize {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.at += 1;
        }
        start
    }

    /// If the letters from `start` to here are `lower`, in any case.
    fn is_word(&self, start: usize, lower: &[u8]) -> bool {
        self.at - start == lower.len() && self.begins_with(start, lower)
    }

    fn begins_with(&self, start: usize, lower: &[u8]) -> bool {
        lower
            .iter()
            .enumerate()
            .all(|(i, c)| self.char_at(start + i).map(|c| c.to_ascii_lowercase()) == Some(*c))
    }

    /// The month whose name the letters from `start` to here begin with: three letters are enough,
    /// and what follows them does not matter.
    fn month(&self, start: usize) -> Option<i32> {
        if self.at - start < 3 {
            return None;
        }
        (1..)
            .zip(MONTHS)
            .find_map(|(number, name)| self.begins_with(start, name).then_some(number))
    }

    /// If one of the characters that may stand between the words in front of a date is here. The
    /// narrow space is not one of them.
    fn at_separator(&self) -> bool {
        self.text.get(self.at) != Some(0x202F)
            && matches!(self.peek(), Some(b' ' | b',' | b'.' | b'-' | b'/'))
    }

    /// Everything before the first number: a day of the week, which may be any word, and a month.
    fn leading_words(&mut self) -> Option<()> {
        while let Some(c) = self.peek() {
            if self.at_separator() {
                self.at += 1;
                continue;
            }
            if !c.is_ascii_alphabetic() {
                break;
            }
            let start = self.word();
            // A text of words alone is no date.
            let after = self.peek()?;
            if let Some(month) = self.month(start) {
                self.date.month = Some(month);
                self.named_month = true;
                if after.is_ascii_digit() {
                    break;
                }
            } else if !self.at_separator() {
                // `foo_1` and `foo1` are no dates.
                return None;
            }
            self.at += 1;
        }
        Some(())
    }

    /// A date with dashes and no spaces in it. If there is none here, nothing is read.
    fn dashed_date(&mut self) -> bool {
        let start = self.at;
        let found = self.dashed_with_name().or_else(|| {
            self.at = start;
            self.dashed_numbers()
        });
        let Some((year, month, day)) = found else {
            self.at = start;
            return false;
        };
        self.date.year = Some(full_year(year));
        self.date.month = Some(month);
        self.date.day = Some(day);
        true
    }

    /// `26-Dec-2026`, `2026-Dec-26`, and `26-2026` after the name of a month.
    fn dashed_with_name(&mut self) -> Option<(i32, i32, i32)> {
        let first = self.number(6)?;
        self.eat(b'-')?;
        let month = if let Some(month) = self.date.month {
            month
        } else {
            let start = self.word();
            let month = self.month(start)?;
            self.eat(b'-')?;
            month
        };
        let last = self.number(6)?;
        if self.peek().is_some_and(|c| c.is_ascii_digit()) {
            return None;
        }
        // The day comes first, if the first number can be one or the last one is a year in full.
        let year_first = first.value > 31 && last.value <= 31 && last.digits < 4;
        let (day, year) = if year_first {
            (last, first)
        } else {
            (first, last)
        };
        (day.value <= 31 && day.digits <= 2).then_some((year.value, month, day.value))
    }

    /// `2026-12-26` or `12-26-2026` with fewer digits than the Date Time String Format wants, or
    /// with something behind it that the format does not have.
    fn dashed_numbers(&mut self) -> Option<(i32, i32, i32)> {
        let first = self.number(6)?.value;
        self.eat(b'-')?;
        let second = self.number(2)?.value;
        self.eat(b'-')?;
        let third = self.number(6)?.value;
        let (year, month, day) = match first {
            1..=12 => (third, first, second),
            // It could be a day or a year.
            13..=31 => return None,
            _ => (first, second, third),
        };
        ((1..=12).contains(&month) && (1..=31).contains(&day)).then_some((year, month, day))
    }

    /// Reads one character, comment, number or word.
    fn step(&mut self) -> Option<()> {
        let c = self.peek()?;
        match c {
            b'0'..=b'9' => return self.read_number(),
            b'a'..=b'z' | b'A'..=b'Z' => return self.read_word(),
            b'(' => self.skip_comment(),
            b'+' | b'-' => self.read_sign(c)?,
            b'/' | b':' => {
                self.before = Some(c);
                self.at += 1;
            }
            0..=b' ' | b'.' | b',' => self.at += 1,
            _ => return None,
        }
        Some(())
    }

    /// Parentheses, with any others in them. The last may be missing.
    fn skip_comment(&mut self) {
        let mut depth = 0_usize;
        while let Some(c) = self.peek() {
            self.at += 1;
            match c {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                break;
            }
        }
    }

    fn read_sign(&mut self, sign: u8) -> Option<()> {
        if self.date.year.is_some() {
            // One offset is enough.
            if self.offset_sign.is_some() {
                return None;
            }
            // `2026-12-26 -05:00` could be an offset or a time. Right after the date it is a time.
            let after_digit = self.at > 0
                && self
                    .char_at(self.at - 1)
                    .is_some_and(|c| c.is_ascii_digit());
            if self.date.hour.is_none() && !self.utc_named && !after_digit {
                return None;
            }
        }
        self.at += 1;
        // A dash with no number behind it says nothing.
        if sign == b'+' || self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.before = Some(sign);
        }
        Some(())
    }

    fn read_word(&mut self) -> Option<()> {
        self.before = None;
        let start = self.word();
        if let Some(month) = self.month(start) {
            return self.read_month_name(month);
        }
        let pm = self.is_word(start, b"pm");
        if pm || self.is_word(start, b"am") {
            let hour = self.date.hour.filter(|hour| *hour <= 12)?;
            self.date.hour = Some(hour % 12 + if pm { 12 } else { 0 });
            return Some(());
        }
        let (_, offset) = ZONES.iter().find(|(name, _)| self.is_word(start, name))?;
        self.date.zone = Some(*offset);
        self.utc_named |= *offset == 0;
        Some(())
    }

    fn read_month_name(&mut self, month: i32) -> Option<()> {
        let date = &mut self.date;
        // The numbers so far were taken for the month and the day; with a name they are the day
        // and the year. A second name takes the place of the first.
        if !self.named_month
            && let Some(first) = date.month
        {
            if let Some(second) = date.day {
                if date.year.is_some() {
                    return None;
                }
                date.year = Some(second);
            }
            date.day = Some(first);
        }
        date.month = Some(month);
        self.named_month = true;
        Some(())
    }

    fn read_number(&mut self) -> Option<()> {
        let number = self.number(usize::MAX)?;
        let Number { value, digits } = number;
        let before = self.before.take();
        let after = self.peek();
        let signed = matches!(before, Some(b'+' | b'-'));
        let date = &mut self.date;

        // `GMT-0800 -1997`: a year with a sign.
        if before == Some(b'-')
            && digits >= 4
            && date.year.is_none()
            && (date.zone != Some(0) || self.offset_sign.is_some())
        {
            date.year = Some(value);
            date.year_in_full = true;
            date.year_negative = true;
            return Some(());
        }
        if signed && (self.utc_named || date.hour.is_some()) {
            return self.read_offset(before == Some(b'+'), number);
        }
        if before == Some(b'/') && date.month.is_some() && date.day.is_some() && date.year.is_none()
        {
            date.year = Some(value);
            return matches!(after, None | Some(0..=b' ' | b',' | b'/')).then_some(());
        }
        let empty = match after {
            Some(b':') => [&mut date.hour, &mut date.minute],
            Some(b'/') => [&mut date.month, &mut date.day],
            _ => return self.read_free_number(before, number),
        };
        *empty.into_iter().find(|field| field.is_none())? = Some(value);
        Some(())
    }

    /// An offset from UTC: `+5`, `-05`, `+0530`, and the hours of `+05:30`.
    fn read_offset(&mut self, east: bool, number: Number) -> Option<()> {
        // `EST-0500` would be two offsets.
        if self.date.zone.is_some_and(|zone| zone != 0) {
            return None;
        }
        let Number { value, digits } = number;
        let minutes = if value < 24 && digits <= 2 {
            value * 60
        } else {
            value % 100 + value / 100 * 60
        };
        let sign = if east { -1 } else { 1 };
        self.offset_sign = Some(sign);
        self.date.zone = Some(sign * minutes);
        Some(())
    }

    /// If what stands here may follow a number that is no part of `10:00` or `12/26`.
    fn ends_number(&self) -> bool {
        let Some(c) = self.peek() else {
            return true;
        };
        match c {
            0..=b' ' | b',' | b'-' | b'(' => true,
            // Until the seconds, `.` is a separator (`26.Dec.2026`).
            b'.' => self.date.second.is_none(),
            b'Z' | b'z' | b'+' if self.date.hour.is_some() => true,
            // `26Dec2026` and `10:00pm`.
            _ if c.is_ascii_alphabetic() => {
                self.date.month.is_none()
                    || matches!(c, b'A' | b'a' | b'P' | b'p')
                        && matches!(self.char_at(self.at + 1), Some(b'M' | b'm'))
            }
            _ => false,
        }
    }

    fn read_free_number(&mut self, before: Option<u8>, number: Number) -> Option<()> {
        if !self.ends_number() {
            return None;
        }
        let Number { value, digits } = number;
        let date = &mut self.date;
        if let Some(sign) = self.offset_sign
            && value < 60
        {
            // `+00:30` has no sign in its hours.
            let zone = date.zone.unwrap_or(0);
            let sign = if zone == 0 { sign } else { zone.signum() };
            date.zone = Some(zone + sign * value);
        } else if date.hour.is_some() && date.minute.is_none() {
            date.minute = Some(value);
        } else if before == Some(b':') && date.minute.is_some() && date.second.is_none() {
            date.second = Some(value);
            if self.peek() == Some(b'.') {
                self.at += 1;
                self.date.millisecond = self.fraction()?;
            }
        } else if date.month.is_none() {
            date.month = Some(value);
        } else if date.day.is_none() {
            date.day = Some(value);
        } else if date.year.is_none() {
            date.year = Some(value);
            date.year_in_full = digits >= 4;
        } else {
            return None;
        }
        Some(())
    }

    /// The milliseconds of a fraction; digits after the third are dropped.
    fn fraction(&mut self) -> Option<i32> {
        let Number { value, digits } = self.number(3)?;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        Some(match digits {
            1 => value * 100,
            2 => value * 10,
            _ => value,
        })
    }

    /// Settles which number was what, and makes the time value.
    fn finish(self, dashed: bool, hooks: &dyn HostHooks) -> Option<f64> {
        let date = self.date;
        let (year, month, day) = match (date.year, date.month?, date.day) {
            (Some(year), month, Some(day)) => (year, month, day),
            // One number: a month of 2001, or a year.
            (None, month @ 1..=12, None) => (2001, month, 1),
            (None, 13..=31, None) => return None,
            (None, year, None) => (year, 1, 1),
            _ => return None,
        };
        let (mut year, month, day) = if dashed {
            (year, month, day)
        } else if self.named_month {
            // `2026 Dec 26` and `Dec 26 2026`.
            if year > 0 && !(1..=31).contains(&day) && !date.year_in_full {
                (day, month, year)
            } else {
                (year, month, day)
            }
        } else if (1..=12).contains(&month) && (1..=31).contains(&day) {
            (year, month, day)
        } else if month > 31 && day <= 12 && year <= 31 && !date.year_in_full {
            // `2026/12/26`.
            (month, day, year)
        } else {
            return None;
        };
        if !dashed && self.named_month && !(1..=31).contains(&day) {
            return None;
        }
        if !dashed {
            year = full_year(year);
            if date.year_negative {
                year = -year;
            }
        }

        let local = make_date(
            make_day(year.into(), (month - 1).into(), day.into()),
            make_time(
                date.hour.unwrap_or(0).into(),
                date.minute.unwrap_or(0).into(),
                date.second.unwrap_or(0).into(),
                date.millisecond.into(),
            ),
        );
        Some(time_clip(match date.zone {
            Some(offset) => local + f64::from(offset) * MS_PER_MINUTE,
            None => utc_t(local, hooks),
        }))
    }
}
