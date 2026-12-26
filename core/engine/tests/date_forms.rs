//! The texts that `Date.parse` reads, and the name of the time zone in the text of a `Date`.
#![allow(unused_crate_dependencies, missing_docs)]

use boa_engine::{Context, Source, context::HostHooks};
use std::rc::Rc;

/// The offset of Berlin in 2026, winter time in every other year.
struct Berlin;

impl HostHooks for Berlin {
    fn local_timezone_offset_seconds(&self, unix_time_seconds: i64) -> i32 {
        // 29 March and 25 October 2026, 01:00 UTC.
        if (1_774_746_000..1_792_890_000).contains(&unix_time_seconds) {
            7200
        } else {
            3600
        }
    }
}

fn berlin() -> Context {
    let builder = Context::builder().host_hooks(Rc::new(Berlin));
    #[cfg(feature = "intl")]
    let builder = builder
        .default_locale("en-US")
        .default_time_zone("Europe/Berlin");
    builder.build().expect("a context")
}

fn text_of(context: &mut Context, code: &str) -> String {
    context
        .eval(Source::from_bytes(code))
        .expect("the script runs")
        .to_string(context)
        .expect("a text")
        .to_std_string_escaped()
}

/// Each text, and the same time in the format of the specification (without a zone: local time).
const READ: &[(&str, &str)] = &[
    // The issue's.
    ("2026/12/26", "2026-12-26T00:00:00"),
    ("2026/12/26 10:00:00-05:00", "2026-12-26T15:00:00Z"),
    ("12/26/2026", "2026-12-26T00:00:00"),
    ("December 26, 2026 10:00:00", "2026-12-26T10:00:00"),
    ("2026-12-26 10:00:00", "2026-12-26T10:00:00"),
    ("2026-12-26T10:00:00-0500", "2026-12-26T15:00:00Z"),
    ("2026-12-26T10:00+0000", "2026-12-26T10:00:00Z"),
    // A name of a month and dashes, in each order, with a year in full and without.
    ("26-Dec-2026", "2026-12-26T00:00:00"),
    ("26-december-2026", "2026-12-26T00:00:00"),
    ("26-Dec-26", "2026-12-26T00:00:00"),
    ("26-Dec-026", "2026-12-26T00:00:00"),
    ("26-Dec-00026", "2026-12-26T00:00:00"),
    ("Dec-26-2026", "2026-12-26T00:00:00"),
    ("DECEMBER-26-26", "2026-12-26T00:00:00"),
    ("2026-Dec-26", "2026-12-26T00:00:00"),
    ("36-Dec-26", "2036-12-26T00:00:00"),
    ("026-Dec-26", "2026-12-26T00:00:00"),
    ("26-Dec-10000", "+010000-12-26T00:00:00"),
    ("26-Dec-2026 (Sat) 10:11:12", "2026-12-26T10:11:12"),
    ("26-Dec-2026(Sat)10:11:12", "2026-12-26T10:11:12"),
    ("26-Dec-2026,10:11:12", "2026-12-26T10:11:12"),
    ("26-Dec-2026.10:11:12", "2026-12-26T10:11:12"),
    ("26-Dec-2026/10:11:12", "2026-12-26T10:11:12"),
    ("26-Dec-2026-10:11:12", "2026-12-26T10:11:12"),
    ("26-Dec-2026-04:30", "2026-12-26T04:30:00"),
    ("26-Dec-2026(10:11:12", "2026-12-26T00:00:00"),
    ("26-Dec-2026 10:11:12 +04", "2026-12-26T06:11:12Z"),
    ("26-Dec-2026 10:11:12 -04:30", "2026-12-26T14:41:12Z"),
    ("26-Dec-2026GMT", "2026-12-26T00:00:00Z"),
    ("26-Dec-2026GMT-04:30", "2026-12-26T04:30:00Z"),
    ("26-Dec-2026/GMT", "2026-12-26T00:00:00Z"),
    ("26-Dec- 2026", "2026-12-26T00:00:00"),
    ("26-Dec-/2026", "2026-12-26T00:00:00"),
    // A dash before a year of four digits is its sign, if the date is not one word.
    ("26-Dec -2026", "-002026-12-26T00:00:00"),
    ("26 -Dec-2026", "-002026-12-26T00:00:00"),
    ("026-Dec-2026", "-002026-12-26T00:00:00"),
    // Numbers and dashes.
    ("2026-12-6", "2026-12-06T00:00:00"),
    ("2026-2-06", "2026-02-06T00:00:00"),
    ("12026-12-26", "+012026-12-26T00:00:00"),
    ("12-26-2026", "2026-12-26T00:00:00"),
    ("1-9-26", "2026-01-09T00:00:00"),
    ("32-9-12", "2032-09-12T00:00:00"),
    ("49-09-12", "2049-09-12T00:00:00"),
    ("50-09-12", "1950-09-12T00:00:00"),
    ("0-9-12", "2000-09-12T00:00:00"),
    ("999-09-12", "0999-09-12T00:00:00"),
    ("2026-12-26 10:00:00 GMT-0800", "2026-12-26T18:00:00Z"),
    ("2026-12-26 12:34:56 AM +00:00", "2026-12-26T00:34:56Z"),
    ("2026-12-26 :00:01", "2026-12-26T00:01:00"),
    ("2026-02-30", "2026-03-02T00:00:00Z"),
    ("20266-9-1MST", "+020266-09-01T07:00:00Z"),
    // Slashes and dots.
    ("2026/2/6", "2026-02-06T00:00:00"),
    ("2/6/26", "2026-02-06T00:00:00"),
    ("2/6/50", "1950-02-06T00:00:00"),
    ("12/26/2026, 10:11:12 PM", "2026-12-26T22:11:12"),
    ("12/26/2026 10:00Z", "2026-12-26T10:00:00Z"),
    ("2026.12.26", "2026-12-26T00:00:00"),
    ("2026.12.26.10:11:12", "2026-12-26T10:11:12"),
    ("26.Dec.2026", "2026-12-26T00:00:00"),
    ("2026./12/26 00:00:00", "2026-12-26T00:00:00"),
    // A day of the week, or any word, in front.
    ("Saturday, December 26, 2026", "2026-12-26T00:00:00"),
    ("sat. Dec 26 2026", "2026-12-26T00:00:00"),
    ("foo bar 26 Dec 2026", "2026-12-26T00:00:00"),
    ("S,2026-12-26", "2026-12-26T00:00:00"),
    (" 2026-12-26", "2026-12-26T00:00:00"),
    ("-26-Dec-2026", "2026-12-26T00:00:00"),
    // Names of months.
    ("Jan 02 2026", "2026-01-02T00:00:00"),
    ("Feb 02 2026", "2026-02-02T00:00:00"),
    ("Mar 02 2026", "2026-03-02T00:00:00"),
    ("Apr 02 2026", "2026-04-02T00:00:00"),
    ("May 02 2026", "2026-05-02T00:00:00"),
    ("Jun 02 2026", "2026-06-02T00:00:00"),
    ("Jul 02 2026", "2026-07-02T00:00:00"),
    ("Aug 02 2026", "2026-08-02T00:00:00"),
    ("Sept 02 2026", "2026-09-02T00:00:00"),
    ("Oct 02 2026", "2026-10-02T00:00:00"),
    ("Nov 02 2026", "2026-11-02T00:00:00"),
    ("Decfoo 02 2026", "2026-12-02T00:00:00"),
    ("26DEC2026", "2026-12-26T00:00:00"),
    ("Dec26 2026", "2026-12-26T00:00:00"),
    ("2026 Dec 26", "2026-12-26T00:00:00"),
    ("Dec foo-bar 26 2026", "2026-12-26T00:00:00"),
    ("Dec 26 dec 2026", "2026-12-26T00:00:00"),
    ("Jan 26 2026 dec", "2026-12-26T00:00:00"),
    // Times.
    ("Dec 26 2026 10:00am", "2026-12-26T10:00:00"),
    ("Dec 26 2026 10:00 pm", "2026-12-26T22:00:00"),
    ("Dec 26 2026 10:00\u{202F}PM", "2026-12-26T22:00:00"),
    ("Dec 26 2026 12:00 am.", "2026-12-26T00:00:00"),
    ("Dec 26 2026 12:30 PM", "2026-12-26T12:30:00"),
    ("Dec 26 2026 10:11:12.7", "2026-12-26T10:11:12.700"),
    ("Dec 26 2026 10:11:12.78", "2026-12-26T10:11:12.780"),
    ("Dec 26 2026 10:11:12.7899", "2026-12-26T10:11:12.789"),
    ("Dec 26 2026 10:11:12.0009", "2026-12-26T10:11:12.000"),
    ("Dec 26 2026 10:11:12.789-0500", "2026-12-26T15:11:12.789Z"),
    ("Dec 26 2026 10:11:12.789.", "2026-12-26T10:11:12.789"),
    ("Dec 26, 10:11 126", "0126-12-26T10:11:00"),
    (
        "Dec 26, 10:11(a (nested) comment) 126",
        "0126-12-26T10:11:00",
    ),
    // Zones.
    ("Dec 26 2026 ut", "2026-12-26T00:00:00Z"),
    ("Dec 26 2026 UTC", "2026-12-26T00:00:00Z"),
    ("Dec 26 2026 GMT.", "2026-12-26T00:00:00Z"),
    ("Dec 26 2026 10:00 Z", "2026-12-26T10:00:00Z"),
    ("Dec 26 2026 EST", "2026-12-26T05:00:00Z"),
    ("Dec 26 2026 EDT", "2026-12-26T04:00:00Z"),
    ("Dec 26 2026 CST", "2026-12-26T06:00:00Z"),
    ("Dec 26 2026 CDT", "2026-12-26T05:00:00Z"),
    ("Dec 26 2026 MST", "2026-12-26T07:00:00Z"),
    ("Dec 26 2026 MDT", "2026-12-26T06:00:00Z"),
    ("Dec 26 2026 PST", "2026-12-26T08:00:00Z"),
    ("Dec 26 2026 PDT", "2026-12-26T07:00:00Z"),
    ("Dec 26 2026 00:00 z+0530", "2026-12-25T18:30:00Z"),
    ("Dec 26 2026 00:00+05:30", "2026-12-25T18:30:00Z"),
    ("Dec 26 2026 00:00+00:30", "2026-12-25T23:30:00Z"),
    ("Dec 26 2026 00:00 GMT+0010", "2026-12-25T23:50:00Z"),
    ("Dec 26 2026 GMT-3", "2026-12-26T03:00:00Z"),
    ("Dec 26 2026-04:30", "2026-12-26T04:30:00"),
    ("Sat Dec 26 10:00:00 GMT-0800 2026", "2026-12-26T18:00:00Z"),
    ("26-Dec GMT-0800 -2026", "-002026-12-26T08:00:00Z"),
    // What `toString`, `toUTCString` and `toLocaleString` write.
    (
        "Sat Dec 26 2026 10:11:12 GMT+0100 (Central European Standard Time)",
        "2026-12-26T09:11:12Z",
    ),
    (
        "Sat Dec 26 2026 10:11:12 GMT+0100 (\u{4E2D}\u{6B27}\u{6807}\u{51C6}\u{65F6}\u{95F4})",
        "2026-12-26T09:11:12Z",
    ),
    ("Sat, 26 Dec 2026 10:11:12 GMT", "2026-12-26T10:11:12Z"),
    ("Sat, 26 Dec -0217 10:11:12 GMT", "-000217-12-26T10:11:12Z"),
    // One number.
    ("0", "2000-01-01T00:00:00"),
    ("1", "2001-01-01T00:00:00"),
    ("12", "2001-12-01T00:00:00"),
    ("32", "2032-01-01T00:00:00"),
    ("50", "1950-01-01T00:00:00"),
    ("999", "0999-01-01T00:00:00"),
    ("2026", "2026-01-01T00:00:00Z"),
    ("2026-", "2026-01-01T00:00:00"),
    ("20266", "+020266-01-01T00:00:00"),
    // The format of the specification, with one digit of a second or many.
    ("2026-12-26T10:11:12.7Z", "2026-12-26T10:11:12.700Z"),
    ("2026-12-26T10:11:12.78999Z", "2026-12-26T10:11:12.789Z"),
];

const REFUSED: &[&str] = &[
    "",
    " ",
    "nope",
    "Dec",
    "13",
    "31",
    "5C",
    "S22",
    "0/zx",
    "4294967303",
    "99999999999999999999",
    // A zone's hours alone, or a space, in the format of the specification.
    "2026-12-26T10:00+05",
    "2026-12-26T10:00 +0500",
    "2026-12-26T10:00:00.",
    "2026-12-26T10:00:00.Z",
    "2026-13-26",
    "2026-12-32",
    "2026-12-26T24:01",
    "2026-12-26T1:00",
    "2026-12-26T10:00+2400",
    "2026-12-26T10:00+0060",
    // Digits that could be a day or a year.
    "13-09-12",
    "31-09-2026",
    "32-01-32",
    "32-09-2026",
    "13/13/2026",
    "2026/13/12",
    // What may stand behind a date with dashes.
    "26-Dec-2026T10:11:12",
    "26-Dec-2026:10:11:12",
    "26-Dec-2026+10:11:12",
    "26-Dec-2026^10:11:12",
    "2026-9-1T10:00",
    "2026-Dec-26 12/12/12",
    // Words in the wrong place.
    "26-Dec-2026 Sat 10:11:12",
    "Dec 26 foo 2026",
    "Dec 26 2026 foo",
    "Dec 26 2026 10:00 Sat",
    "2026 foo Dec 26",
    "foo2 Dec 26 2026",
    "foo_12",
    "Saturday_Dec 26 2026",
    "De 26 2026",
    "Dex 26 2026",
    "26Dec2026Sat",
    // Halves of the words that are read.
    "Dec 26 2026 G",
    "Dec 26 2026 ES",
    "Dec 26 2026 10:00 a",
    "Dec 26 2026 pm",
    "Dec 26 2026 13:00 pm",
    // Offsets.
    "Dec 26 2026 -05",
    "Dec 26 2026-05",
    "Dec 26 2026 +04:30",
    "2026-12-26 -04:30",
    "2026-12-26+05",
    "Dec 26 2026 10:00 EST-0500",
    "2026/12/26 10:11:12+0900+",
    "2026/12/26 10:11:12 +09:30-",
    "2026/12/26 10:11:12PST",
    "2026/12/26 10:11:12GMT+0900",
    // Times.
    "Dec 26 2026 10:11:12.",
    "Dec 26 2026 10:11:12..789",
    "Dec 26 2026 10:11:12:789",
    "2026/12/26 00:00:00.GMT",
    // Signs and other characters.
    "2026+/12/26",
    "2026/12+/26",
    "\u{FF20}2026-12-26",
    "Sat\u{202F}Dec 26 2026",
    "Dec 26 2026 \u{E9}",
    "2026\u{5E74}12\u{6708}26\u{65E5}",
    // Too late. The last two are in the format of the specification, so nothing else reads them.
    "13-Sep-275760 00:00:01 GMT",
    "+275761-01-01",
    "-275760",
];

#[test]
fn the_forms_that_other_browsers_read() {
    let context = &mut berlin();
    let mut wrong = Vec::new();
    for (text, same) in READ {
        let code =
            format!("[Date.parse({text:?}), new Date({text:?}).getTime(), Date.parse({same:?})]");
        let values = text_of(context, &format!("{code}.join()"));
        let values: Vec<_> = values.split(',').collect();
        if values[2] == "NaN" || values[0] != values[2] || values[1] != values[2] {
            wrong.push((text, same, values.join(" ")));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn what_other_browsers_refuse() {
    let context = &mut berlin();
    let wrong: Vec<_> = REFUSED
        .iter()
        .map(|text| (text, text_of(context, &format!("Date.parse({text:?})"))))
        .filter(|(_, value)| value != "NaN")
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The table above has the format of the specification on its right side, so that has to be right.
#[test]
fn the_format_of_the_specification() {
    let context = &mut berlin();
    for (text, time) in [
        ("2026-12-26T10:00:00", "Date.UTC(2026, 11, 26, 9)"),
        ("2026-07-26T10:00:00", "Date.UTC(2026, 6, 26, 8)"),
        ("2026-12-26T10:00:00Z", "Date.UTC(2026, 11, 26, 10)"),
        ("2026-12-26", "Date.UTC(2026, 11, 26)"),
        ("+012026-12-26", "Date.UTC(12026, 11, 26)"),
    ] {
        let code = format!("Date.parse({text:?}) === {time}");
        assert_eq!(text_of(context, &code), "true", "{text}");
    }
}

#[test]
fn a_date_reads_its_own_text() {
    let context = &mut berlin();
    for time in ["0", "1798275600000", "1785000000000", "-70000000000000"] {
        let code = format!(
            "(() => {{ const d = new Date({time}); \
             return [d.toString(), d.toUTCString(), d.toISOString()].every(t => Date.parse(t) === {time}); }})()"
        );
        assert_eq!(text_of(context, &code), "true", "{time}");
    }
}

#[cfg(feature = "intl")]
#[test]
fn the_name_of_the_time_zone() {
    let name = |locale: &str, zone: &str, code: &str| {
        let context = &mut Context::builder()
            .host_hooks(Rc::new(Berlin))
            .default_locale(locale)
            .default_time_zone(zone)
            .build()
            .expect("a context");
        text_of(context, code)
    };
    for (locale, zone, code, text) in [
        (
            "en-US",
            "Europe/Berlin",
            "new Date(2026, 11, 26, 10).toString()",
            "Sat Dec 26 2026 10:00:00 GMT+0100 (Central European Standard Time)",
        ),
        (
            "en-US",
            "Europe/Berlin",
            "new Date(2026, 6, 26, 10).toString()",
            "Sun Jul 26 2026 10:00:00 GMT+0200 (Central European Summer Time)",
        ),
        (
            "en-US",
            "Europe/Berlin",
            "new Date(2026, 6, 26, 10).toTimeString()",
            "10:00:00 GMT+0200 (Central European Summer Time)",
        ),
        (
            "de",
            "Europe/Berlin",
            "new Date(2026, 6, 26, 10).toString()",
            "Sun Jul 26 2026 10:00:00 GMT+0200 (Mitteleurop\u{E4}ische Sommerzeit)",
        ),
        // The last second of summer time and the first of winter time: the offset is that of the
        // time itself, and not of the local time taken for UTC.
        (
            "en-US",
            "Europe/Berlin",
            "new Date(1792889999000).toString()",
            "Sun Oct 25 2026 02:59:59 GMT+0200 (Central European Summer Time)",
        ),
        (
            "en-US",
            "Europe/Berlin",
            "new Date(1792890000000).toString()",
            "Sun Oct 25 2026 02:00:00 GMT+0100 (Central European Standard Time)",
        ),
        // The hooks and the zone do not agree: there is no name that is right.
        (
            "en-US",
            "UTC",
            "new Date(2026, 11, 26, 10).toString()",
            "Sat Dec 26 2026 10:00:00 GMT+0100",
        ),
        (
            "en-US",
            "Europe/Berlin",
            "new Date(NaN).toString()",
            "Invalid Date",
        ),
    ] {
        assert_eq!(name(locale, zone, code), text, "{locale} {zone} {code}");
    }
}

#[cfg(feature = "intl")]
#[test]
fn the_name_of_utc() {
    struct Utc;
    impl HostHooks for Utc {
        fn local_timezone_offset_seconds(&self, _: i64) -> i32 {
            0
        }
    }
    let context = &mut Context::builder()
        .host_hooks(Rc::new(Utc))
        .default_locale("en-US")
        .build()
        .expect("a context");
    assert_eq!(
        text_of(context, "new Date(0).toString()"),
        "Thu Jan 01 1970 00:00:00 GMT+0000 (Coordinated Universal Time)"
    );
}
