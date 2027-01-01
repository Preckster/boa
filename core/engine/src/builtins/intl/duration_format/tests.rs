use indoc::indoc;

use crate::{JsNativeErrorKind, TestAction, js_string, run_test_actions};

const HELPERS: &str = indoc! {r#"
    const full = {
        years: 1, months: 2, weeks: 3, days: 4, hours: 5, minutes: 6, seconds: 7,
        milliseconds: 8, microseconds: 9, nanoseconds: 10,
    };
    function format(duration, options, locale = "en") {
        return new Intl.DurationFormat(locale, options).format(duration);
    }
    function each(durations, options, locale) {
        return durations.map(d => format(d, options, locale)).join(" | ");
    }
"#};

/// The text that SpiderMonkey gives for `actual`.
fn text(actual: &'static str, expected: &str) -> TestAction {
    TestAction::assert_eq(actual, js_string!(expected))
}

#[test]
fn duration_format_styles() {
    run_test_actions([
        TestAction::run(HELPERS),
        text(
            r"format(full)",
            "1 yr, 2 mths, 3 wks, 4 days, 5 hr, 6 min, 7 sec, 8 ms, 9 μs, 10 ns",
        ),
        text(
            r#"format({ hours: 1, minutes: 2, seconds: 3 }, { style: "long" })"#,
            "1 hour, 2 minutes, 3 seconds",
        ),
        text(
            r#"format({ hours: 1, minutes: 2, seconds: 3 }, { style: "narrow" })"#,
            "1h 2m 3s",
        ),
        text(
            r#"format(full, { style: "digital" })"#,
            "1 yr, 2 mths, 3 wks, 4 days, 5:06:07.00800901",
        ),
        text(
            r#"each([{ hours: 0 }, { minutes: 5, seconds: 9 }], { style: "digital" })"#,
            "0:00:00 | 0:05:09",
        ),
        text(
            r#"format({ seconds: 12, milliseconds: 345 }, { style: "digital", fractionalDigits: 2 })"#,
            "0:00:12.34",
        ),
        // Minutes that are zero stay between hours and seconds.
        text(
            r#"format({ hours: 1, seconds: 3 }, { hours: "numeric" })"#,
            "1:00:03",
        ),
        text(
            r#"format({ hours: 1, minutes: 2, seconds: 3 }, { hours: "2-digit" })"#,
            "01:02:03",
        ),
        text(
            r#"format({ milliseconds: 1500 }, { milliseconds: "numeric" })"#,
            "1.5 sec",
        ),
        text(
            r#"format({ hours: 1, minutes: 2, seconds: 3 }, { style: "digital" }, "da")"#,
            "1.02.03",
        ),
        text(
            r#"format({ hours: 1, minutes: 2, seconds: 3 }, { style: "long" }, "de")"#,
            "1 Stunde, 2 Minuten und 3 Sekunden",
        ),
    ]);
}

#[test]
fn duration_format_signs() {
    run_test_actions([
        TestAction::run(HELPERS),
        // The sign is written once, on the first unit, even when that one is zero.
        text(r"format({ hours: -1, minutes: -30 })", "-1 hr, 30 min"),
        text(
            r#"format({ seconds: -5 }, { style: "digital" })"#,
            "-0:00:05",
        ),
        text(r"format({ years: 0 })", ""),
    ]);
}

#[test]
fn duration_format_parts_and_options() {
    run_test_actions([
        text(
            r#"JSON.stringify(new Intl.DurationFormat("en", { style: "digital" }).formatToParts({ hours: -1, minutes: -30 }))"#,
            r#"[{"type":"minusSign","value":"-","unit":"hour"},{"type":"integer","value":"1","unit":"hour"},{"type":"literal","value":":"},{"type":"integer","value":"30","unit":"minute"},{"type":"literal","value":":"},{"type":"integer","value":"00","unit":"second"}]"#,
        ),
        text(
            r#"JSON.stringify(new Intl.DurationFormat("en").formatToParts({ hours: 1, seconds: 2 }))"#,
            r#"[{"type":"integer","value":"1","unit":"hour"},{"type":"literal","value":" ","unit":"hour"},{"type":"unit","value":"hr","unit":"hour"},{"type":"literal","value":", "},{"type":"integer","value":"2","unit":"second"},{"type":"literal","value":" ","unit":"second"},{"type":"unit","value":"sec","unit":"second"}]"#,
        ),
        text(
            r#"JSON.stringify(new Intl.DurationFormat("en", { hours: "2-digit", fractionalDigits: 3 }).resolvedOptions())"#,
            r#"{"locale":"en","numberingSystem":"latn","style":"short","years":"short","yearsDisplay":"auto","months":"short","monthsDisplay":"auto","weeks":"short","weeksDisplay":"auto","days":"short","daysDisplay":"auto","hours":"2-digit","hoursDisplay":"always","minutes":"2-digit","minutesDisplay":"always","seconds":"2-digit","secondsDisplay":"always","milliseconds":"numeric","millisecondsDisplay":"auto","microseconds":"numeric","microsecondsDisplay":"auto","nanoseconds":"numeric","nanosecondsDisplay":"auto","fractionalDigits":3}"#,
        ),
        text(
            r#"Intl.DurationFormat.supportedLocalesOf(["de-AT", "xx", "zh-TW"]).join()"#,
            "de-AT,zh-TW",
        ),
    ]);
}

#[test]
fn duration_format_errors() {
    run_test_actions([
        TestAction::run(HELPERS),
        TestAction::run(indoc! {r#"
            function kind(f) {
                try { f(); return "none"; } catch (e) { return e.name[0]; }
            }
            const durations = [
                undefined, 1, {}, { foo: 1 }, { hours: 1.5 }, { hours: 1, minutes: -1 },
                { years: 4294967296 }, { seconds: 9007199254740992 }, { seconds: NaN },
                { milliseconds: Infinity }, "PT1H",
            ];
            const options = [
                { style: "x" }, { style: "numeric" }, { hours: "x" }, { years: "numeric" },
                { milliseconds: "2-digit" }, { hours: "numeric", minutes: "long" },
                { fractionalDigits: 10 }, { fractionalDigits: -1 },
                { milliseconds: "numeric", microseconds: "long" },
                { milliseconds: "numeric", millisecondsDisplay: "always" },
            ];
        "#}),
        text(
            r#"durations.map(d => kind(() => format(d))).join("")"#,
            "TTTTRRRRRRR",
        ),
        text(
            r#"options.map(o => kind(() => new Intl.DurationFormat("en", o))).join("")"#,
            "RRRRRRRRRR",
        ),
        TestAction::assert_native_error(
            r"Intl.DurationFormat()",
            JsNativeErrorKind::Type,
            "cannot call `Intl.DurationFormat` constructor without `new`",
        ),
    ]);
}

/// A duration whose getter writes to the `DurationFormat` that reads it.
const WRITING_DURATION: &str = indoc! {r#"
    const formatter = new Intl.DurationFormat("en");
    const duration = { get hours() { formatter.x = 1; return 1; } };
"#};

#[test]
fn duration_format_format_may_write_to_its_object() {
    run_test_actions([
        TestAction::run(WRITING_DURATION),
        text("formatter.format(duration)", "1 hr"),
    ]);
}

#[test]
fn duration_format_to_parts_may_write_to_its_object() {
    run_test_actions([
        TestAction::run(WRITING_DURATION),
        text(
            "formatter.formatToParts(duration).map(part => part.value).join('')",
            "1 hr",
        ),
    ]);
}

#[test]
fn duration_format_numbering_system_option() {
    run_test_actions([
        TestAction::run(
            "const df = new Intl.DurationFormat('en', { numberingSystem: 'arab', style: 'long' });",
        ),
        text("df.resolvedOptions().numberingSystem", "arab"),
        text("df.format({ hours: 3 })", "٣ hours"),
    ]);
}
