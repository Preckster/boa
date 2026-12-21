use indoc::indoc;

use crate::{TestAction, run_test_actions};

// Intl.DateTimeFormat tests

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_basic() {
    run_test_actions([
        TestAction::run(indoc! {"
            // Setup date
            const date = new Date(Date.UTC(2020, 11, 20, 3, 23, 16, 738));

            let formatter = new Intl.DateTimeFormat('en-US');
            let result = formatter.format(date);
        "}),
        TestAction::assert_eq("result === '12/20/2020'", true),
    ]);
    run_test_actions([
        TestAction::run(indoc! {"
            // Setup date
            const date = new Date(Date.UTC(2020, 11, 20, 3, 23, 16, 738));

            let formatter = new Intl.DateTimeFormat('en-US', { dateStyle: 'full' });
            let result = formatter.format(date);
        "}),
        TestAction::assert_eq("result === 'Sunday, December 20, 2020'", true),
    ]);
    run_test_actions([
        TestAction::run(indoc! {"
            // Setup date
            const date = new Date(Date.UTC(2020, 11, 20, 3, 23, 16, 738));

            let formatter = new Intl.DateTimeFormat('en-GB');
            let result = formatter.format(date);
        "}),
        TestAction::assert_eq("result === '20/12/2020'", true),
    ]);
    run_test_actions([
        TestAction::run(indoc! {"
            // Setup date
            const date = new Date(Date.UTC(2020, 11, 20, 3, 23, 16, 738));

            let formatter = new Intl.DateTimeFormat('en-GB', {
                dateStyle: 'full',
                timeStyle: 'long',
            });
            let result = formatter.format(date);
        "}),
        TestAction::assert_eq("result === 'Sunday, 20 December 2020 at 03:23:16'", true),
    ]);
    run_test_actions([
        TestAction::run(indoc! {"
            // Setup date
            const date = new Date(Date.UTC(2020, 11, 20, 3, 23, 16, 738));

            let formatter = new Intl.DateTimeFormat('en-GB', {
                dateStyle: 'full',
                timeStyle: 'long',
                timeZone: 'Australia/Sydney',
            });
            let result = formatter.format(date);
        "}),
        TestAction::assert_eq("result === 'Sunday, 20 December 2020 at 14:23:16'", true),
    ]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn date_to_locale_string() {
    run_test_actions([
        TestAction::run(indoc! {"
            // Setup date
            const date = new Date(Date.UTC(2021, 3, 12, 6, 7));

            let result = date.toLocaleString('en-US', { dateStyle: 'short' });
        "}),
        TestAction::assert_eq("result === '4/12/21'", true),
    ]);
    run_test_actions([
        TestAction::run(indoc! {"
            // Setup date
            const date = new Date(Date.UTC(2021, 3, 12, 6, 7));

            let result = date.toLocaleString('en-US', { timeStyle: 'short' });
        "}),
        TestAction::assert_eq("result === '6:07 AM'", true),
    ]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_ctor_observable_behavior() {
    run_test_actions([
        TestAction::run(indoc! {"
            const expected = [];

            const proxyConstructor = new Proxy(Intl.DateTimeFormat, {
              get(target, prop) {
                if (prop === 'prototype') {
                  expected.push('prototype-access');
                }
                return target[prop];
              }
            });

            try {
              new proxyConstructor('en', { timeZone: 'Invalid/Zone' });
            } catch (e) {
              expected.push('error-thrown');
            }
        "}),
        TestAction::assert_eq("expected.length === 2", true),
        TestAction::assert_eq("expected[0] === 'prototype-access'", true),
        TestAction::assert_eq("expected[1] === 'error-thrown'", true),
    ]);
}

/// The numeric date has the text of SpiderMonkey and V8, which ask ICU for the skeleton `yMd`, `yM`
/// or `Md`, not the short date pattern of the locale. The expected text is what `node` 22 (ICU 78,
/// CLDR 48) gives.
#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_numeric_date() {
    let cases = [
        ("en-US", "{}", "1/15/2020"),
        ("en-GB", "{}", "15/01/2020"),
        ("en-CA", "{}", "2020-01-15"),
        ("en-IN", "{}", "15/1/2020"),
        ("de-DE", "{}", "15.1.2020"),
        ("de-AT", "{}", "15.1.2020"),
        ("fr-FR", "{}", "15/01/2020"),
        ("es-ES", "{}", "15/1/2020"),
        ("ja-JP", "{}", "2020/1/15"),
        ("ko-KR", "{}", "2020. 1. 15."),
        ("nl-NL", "{}", "15-1-2020"),
        ("pt-BR", "{}", "15/01/2020"),
        ("ru-RU", "{}", "15.01.2020"),
        ("sv-SE", "{}", "2020-01-15"),
        ("zh-CN", "{}", "2020/1/15"),
        ("zh-HK", "{}", "15/1/2020"),
        (
            "de-DE",
            "{ year: '2-digit', month: '2-digit', day: '2-digit' }",
            "15.01.20",
        ),
        (
            "en-US",
            "{ year: '2-digit', month: '2-digit', day: '2-digit' }",
            "01/15/20",
        ),
        ("en-US", "{ year: 'numeric', month: 'numeric' }", "1/2020"),
        ("en-US", "{ month: 'numeric', day: 'numeric' }", "1/15"),
        ("de-DE", "{ month: 'numeric', day: 'numeric' }", "15.1."),
        ("de-DE", "{ year: 'numeric', month: 'numeric' }", "1/2020"),
        (
            "en-US",
            "{ hour: 'numeric', minute: 'numeric', year: 'numeric', month: 'numeric', day: 'numeric' }",
            "1/15/2020, 3:04 PM",
        ),
        (
            "de-DE",
            "{ hour: 'numeric', minute: 'numeric', second: 'numeric', year: 'numeric', month: 'numeric', day: 'numeric' }",
            "15.1.2020, 15:04:05",
        ),
        (
            "ko-KR",
            "{ hour: 'numeric', minute: 'numeric', year: 'numeric', month: 'numeric', day: 'numeric' }",
            "2020. 1. 15. 오후 3:04",
        ),
        // Text for the month, or a style: the patterns of ICU4X as before.
        (
            "en-US",
            "{ month: 'long', day: 'numeric', year: 'numeric' }",
            "January 15, 2020",
        ),
        ("en-US", "{ dateStyle: 'short' }", "1/15/20"),
        ("de-DE", "{ dateStyle: 'short' }", "15.01.20"),
    ];
    for (locale, options, expected) in cases {
        let script = format!(
            "new Intl.DateTimeFormat('{locale}', Object.assign({{ timeZone: 'UTC' }}, {options})).format(new Date(Date.UTC(2020, 0, 15, 15, 4, 5)))"
        );
        run_test_actions([TestAction::assert_eq(
            script,
            crate::JsString::from(expected),
        )]);
    }
    run_test_actions([
        TestAction::run("const d = new Date(Date.UTC(2020, 0, 15, 15, 4, 5));"),
        TestAction::assert_eq(
            "d.toLocaleDateString('de-DE', { timeZone: 'UTC' })",
            crate::JsString::from("15.1.2020"),
        ),
        TestAction::assert_eq(
            "d.toLocaleString('en-US', { timeZone: 'UTC' })",
            crate::JsString::from("1/15/2020, 3:04:05 PM"),
        ),
    ]);
}

/// A format with a time works for the locales whose hour patterns the bundled data had in a form that ICU4X 2.1
/// could not read (`DatetimePatternsTimeV1` of `zh-Hant`, `zh-TW`, `zh-HK`, ... and of `de`: `RangeError: failed to
/// load formatter`), and the Traditional Chinese patterns, which CLDR 48 writes with the flexible day period `B`,
/// have AM and PM (`上午3:23`), not the letter `B` that ICU4X 2.1 makes of it. The expected text is what SpiderMonkey
/// gives (the same lines are in `preck/js-check/tests/intl.rs` of the browser, which runs on both engines) and what
/// `node` 22 (ICU 78, CLDR 48) gives, except for the space between the date and the time: CLDR 48 has U+2009 for these
/// locales, SpiderMonkey and the data here an ordinary space. `core/icu_provider/tests` reads every marker of every
/// locale.
#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_time_hant() {
    let cases = [
        ("zh-TW", "toLocaleString", "2020/12/20 上午3:23:16"),
        ("zh-TW", "toLocaleTimeString", "上午3:23:16"),
        ("zh-TW", "hour, minute", "上午3:23"),
        ("zh-TW", "hour", "上午3時"),
        ("zh-HK", "toLocaleString", "20/12/2020 上午3:23:16"),
        ("zh-HK", "toLocaleTimeString", "上午3:23:16"),
        ("zh-HK", "hour, minute", "上午3:23"),
        ("zh-HK", "hour", "上午3時"),
        ("zh-Hant", "toLocaleString", "2020/12/20 上午3:23:16"),
        ("zh-Hant", "toLocaleTimeString", "上午3:23:16"),
        ("zh-Hant", "hour, minute", "上午3:23"),
        ("zh-Hant", "hour", "上午3時"),
        ("zh-MO", "toLocaleString", "20/12/2020 上午3:23:16"),
        ("zh-MO", "hour, minute", "上午3:23"),
        ("zh-MO", "hour", "上午3時"),
        ("zh-Hant-MY", "toLocaleString", "2020/12/20 上午3:23:16"),
        ("zh-Hant-MY", "hour, minute", "上午3:23"),
        ("zh-Hant-MY", "hour", "上午3時"),
        ("de", "hour", "03 Uhr"),
        ("de-AT", "hour", "03 Uhr"),
        ("de-CH", "hour", "03 Uhr"),
    ];
    for (locale, kind, expected) in cases {
        let script = match kind {
            "toLocaleString" => method_call("toLocaleString", locale, "{ timeZone: 'UTC' }"),
            "toLocaleTimeString" => {
                method_call("toLocaleTimeString", locale, "{ timeZone: 'UTC' }")
            }
            "hour, minute" => format_call(
                locale,
                "{ hour: 'numeric', minute: 'numeric', timeZone: 'UTC' }",
            ),
            "hour" => format_call(locale, "{ hour: 'numeric', timeZone: 'UTC' }"),
            _ => unreachable!(),
        };
        run_test_actions([
            TestAction::run("const d = new Date(Date.UTC(2020, 11, 20, 3, 23, 16, 738));"),
            TestAction::assert_eq(script, crate::JsString::from(expected)),
        ]);
    }
}

/// The script of a call of a `toLocale*String` method of the date `d`.
#[cfg(feature = "intl_bundled")]
fn method_call(method: &str, locale: &str, options: &str) -> String {
    format!("d.{method}('{locale}', {options})")
}

/// The script of the `format` of a new `Intl.DateTimeFormat` for the date `d`.
#[cfg(feature = "intl_bundled")]
fn format_call(locale: &str, options: &str) -> String {
    format!("new Intl.DateTimeFormat('{locale}', {options}).format(d)")
}

/// `formatToParts`, `formatRange` and `formatRangeToParts` (the text of SpiderMonkey and V8).
#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_parts_and_range() {
    let cases = [
        (
            "f.formatToParts(a).map(p => p.type + ':' + p.value).join('|')",
            "month:1|literal:/|day:10|literal:/|year:2020",
        ),
        (
            "new Intl.DateTimeFormat('de-DE', { timeZone: 'UTC' }).formatToParts(a).map(p => p.type + ':' + p.value).join('|')",
            "day:10|literal:.|month:1|literal:.|year:2020",
        ),
        // A numeric date followed by a time: the parts after the date move with the replaced date.
        (
            "new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', year: '2-digit', month: '2-digit', day: '2-digit', hour: 'numeric', minute: '2-digit' }).formatToParts(a).map(p => p.type + ':' + p.value).join('|')",
            "month:01|literal:/|day:10|literal:/|year:20|literal:, |hour:3|literal::|minute:04|literal: |dayPeriod:PM",
        ),
        (
            "new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', year: 'numeric', month: 'numeric', day: 'numeric', hour: 'numeric', minute: 'numeric', second: 'numeric', fractionalSecondDigits: 2 }).formatToParts(a + 123).map(p => p.type + ':' + p.value).join('|')",
            "month:1|literal:/|day:10|literal:/|year:2020|literal:, |hour:3|literal::|minute:04|literal::|second:05|literal:.|fractionalSecond:12|literal: |dayPeriod:PM",
        ),
        // The seconds and their fraction are two parts with the separator between them.
        (
            "new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', hour: 'numeric', minute: '2-digit', second: '2-digit', fractionalSecondDigits: 3 }).formatToParts(a + 123).map(p => p.type + ':' + p.value).join('|')",
            "hour:3|literal::|minute:04|literal::|second:05|literal:.|fractionalSecond:123|literal: |dayPeriod:PM",
        ),
        // A date that is shorter than ICU4X's (`10.1.2020`, not `10.01.2020`) moves what follows it.
        (
            "new Intl.DateTimeFormat('de-DE', { timeZone: 'UTC', year: 'numeric', month: 'numeric', day: 'numeric', hour: 'numeric', minute: '2-digit', second: '2-digit', fractionalSecondDigits: 3 }).formatToParts(a + 123).map(p => p.type + ':' + p.value).join('|')",
            "day:10|literal:.|month:1|literal:.|year:2020|literal:, |hour:15|literal::|minute:04|literal::|second:05|literal:,|fractionalSecond:123",
        ),
        (
            "f.formatRange(a, b)",
            "1/10/2020\u{2009}\u{2013}\u{2009}1/15/2020",
        ),
        ("f.formatRange(a, a)", "1/10/2020"),
        (
            "f.formatRangeToParts(a, b).map(p => p.source.slice(0, 3)).join('|')",
            "sta|sta|sta|sta|sta|sha|end|end|end|end|end",
        ),
    ];
    for (script, expected) in cases {
        run_test_actions([
            TestAction::run(
                "const a = Date.UTC(2020, 0, 10, 15, 4, 5), b = Date.UTC(2020, 0, 15, 15, 4, 5); \
                 const f = new Intl.DateTimeFormat('en-US', { timeZone: 'UTC' });",
            ),
            TestAction::assert_eq(script, crate::JsString::from(expected)),
        ]);
    }
}
