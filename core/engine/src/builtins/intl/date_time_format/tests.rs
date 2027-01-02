use indoc::indoc;

#[cfg(feature = "intl_bundled")]
use crate::js_string;
use crate::{TestAction, run_test_actions};

// Intl.DateTimeFormat tests

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_resolved_options_returns_fresh_object() {
    run_test_actions([
        TestAction::run(indoc! {"
            const formatter = new Intl.DateTimeFormat('en-US', { timeZone: 'UTC' });
            const first = formatter.resolvedOptions();
            first.timeZone = 'changed';
            const second = formatter.resolvedOptions();
        "}),
        TestAction::assert_eq("first === second", false),
        TestAction::assert_eq("first.timeZone", js_string!("changed")),
        TestAction::assert_eq("second.timeZone", js_string!("UTC")),
    ]);
}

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
        TestAction::assert_eq(
            "result === 'Sunday, 20 December 2020 at 03:23:16 UTC'",
            true,
        ),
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
        TestAction::assert_eq(
            "result === 'Sunday, 20 December 2020 at 14:23:16 GMT+11'",
            true,
        ),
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

/// A weekday with a time, for the locales whose patterns for them had a literal `B` (`星期日B3:23` for `zh-TW`) or a
/// day period that the formatter did not load (`{ weekday: 'short', hour: 'numeric' }` stopped on `NamesNotLoaded`:
/// a panic in a debug build). The expected text is SpiderMonkey's (the same lines are in
/// `preck/js-check/tests/intl.rs` of the browser): `(locale, options, date, text)`, the date being the arguments of
/// `Date.UTC`: 3:23:16 and 15:04:05 (to see the minute with two digits and PM).
#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_weekday_time_hant() {
    let cases = [
        (
            "zh-TW",
            "weekday:'short',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "週日上午3時",
        ),
        (
            "zh-TW",
            "weekday:'short',hour:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "週三下午3時",
        ),
        (
            "zh-TW",
            "weekday:'long',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "星期日上午3時",
        ),
        (
            "zh-TW",
            "weekday:'long',hour:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "星期三下午3時",
        ),
        (
            "zh-TW",
            "weekday:'short',hour:'numeric',minute:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "週日上午3:23",
        ),
        (
            "zh-TW",
            "weekday:'short',hour:'numeric',minute:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "週三下午3:04",
        ),
        (
            "zh-TW",
            "weekday:'long',hour:'numeric',minute:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "星期日上午3:23",
        ),
        (
            "zh-TW",
            "weekday:'long',hour:'numeric',minute:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "星期三下午3:04",
        ),
        (
            "zh-TW",
            "weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "週日上午3:23:16",
        ),
        (
            "zh-TW",
            "weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "週三下午3:04:05",
        ),
        (
            "zh-Hant",
            "weekday:'short',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "週日上午3時",
        ),
        (
            "zh-Hant",
            "weekday:'short',hour:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "週三下午3時",
        ),
        (
            "zh-Hant",
            "weekday:'long',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "星期日上午3時",
        ),
        (
            "zh-Hant",
            "weekday:'long',hour:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "星期三下午3時",
        ),
        (
            "zh-Hant",
            "weekday:'short',hour:'numeric',minute:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "週日上午3:23",
        ),
        (
            "zh-Hant",
            "weekday:'short',hour:'numeric',minute:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "週三下午3:04",
        ),
        (
            "zh-Hant",
            "weekday:'long',hour:'numeric',minute:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "星期日上午3:23",
        ),
        (
            "zh-Hant",
            "weekday:'long',hour:'numeric',minute:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "星期三下午3:04",
        ),
        (
            "zh-Hant",
            "weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "週日上午3:23:16",
        ),
        (
            "zh-Hant",
            "weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "週三下午3:04:05",
        ),
        (
            "zh-Hant-MY",
            "weekday:'short',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "週日上午3時",
        ),
        (
            "zh-Hant-MY",
            "weekday:'short',hour:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "週三下午3時",
        ),
        (
            "zh-Hant-MY",
            "weekday:'long',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "星期日上午3時",
        ),
        (
            "zh-Hant-MY",
            "weekday:'long',hour:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "星期三下午3時",
        ),
        (
            "zh-Hant-MY",
            "weekday:'short',hour:'numeric',minute:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "週日上午3:23",
        ),
        (
            "zh-Hant-MY",
            "weekday:'short',hour:'numeric',minute:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "週三下午3:04",
        ),
        (
            "zh-Hant-MY",
            "weekday:'long',hour:'numeric',minute:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "星期日上午3:23",
        ),
        (
            "zh-Hant-MY",
            "weekday:'long',hour:'numeric',minute:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "星期三下午3:04",
        ),
        (
            "zh-Hant-MY",
            "weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "週日上午3:23:16",
        ),
        (
            "zh-Hant-MY",
            "weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "週三下午3:04:05",
        ),
        (
            "zh-HK",
            "weekday:'short',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "週日上午3時",
        ),
        (
            "zh-HK",
            "weekday:'short',hour:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "週三下午3時",
        ),
        (
            "zh-HK",
            "weekday:'long',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "星期日上午3時",
        ),
        (
            "zh-HK",
            "weekday:'long',hour:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "星期三下午3時",
        ),
        (
            "zh-HK",
            "weekday:'short',hour:'numeric',minute:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "週日 上午3:23",
        ),
        (
            "zh-HK",
            "weekday:'short',hour:'numeric',minute:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "週三 下午3:04",
        ),
        (
            "zh-HK",
            "weekday:'long',hour:'numeric',minute:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "星期日 上午3:23",
        ),
        (
            "zh-HK",
            "weekday:'long',hour:'numeric',minute:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "星期三 下午3:04",
        ),
        (
            "zh-HK",
            "weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "週日 上午3:23:16",
        ),
        (
            "zh-HK",
            "weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "週三 下午3:04:05",
        ),
        (
            "zh-MO",
            "weekday:'short',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "週日上午3時",
        ),
        (
            "zh-MO",
            "weekday:'short',hour:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "週三下午3時",
        ),
        (
            "zh-MO",
            "weekday:'long',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "星期日上午3時",
        ),
        (
            "zh-MO",
            "weekday:'long',hour:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "星期三下午3時",
        ),
        (
            "zh-MO",
            "weekday:'short',hour:'numeric',minute:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "週日 上午3:23",
        ),
        (
            "zh-MO",
            "weekday:'short',hour:'numeric',minute:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "週三 下午3:04",
        ),
        (
            "zh-MO",
            "weekday:'long',hour:'numeric',minute:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "星期日 上午3:23",
        ),
        (
            "zh-MO",
            "weekday:'long',hour:'numeric',minute:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "星期三 下午3:04",
        ),
        (
            "zh-MO",
            "weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "週日 上午3:23:16",
        ),
        (
            "zh-MO",
            "weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'",
            "2020, 0, 15, 15, 4, 5",
            "週三 下午3:04:05",
        ),
    ];
    for (locale, options, date, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            format!(
                "new Intl.DateTimeFormat('{locale}', {{ {options}, timeZone: 'UTC' }}).format(Date.UTC({date}))"
            ),
            crate::JsString::from(expected),
        )]);
    }
}

/// A weekday with an hour and no minute, for the locales that write the time with 24 hours (`en-GB`, `de`, `fr`,
/// `ja`, ...): ICU4X's data had the 12 hour pattern `E h a` for them, with a day period that the formatter had not
/// loaded (`NamesNotLoaded`, a panic of a debug build). The data has a 24 hour pattern now, made from it
/// (`tools/gen-icu4x-data`). The text is not SpiderMonkey's, which has a comma (`Sun, 03`) or a word (`03 Uhr`) from
/// the date-and-time pattern of ICU: `(locale, options, date, text of Boa, text of SpiderMonkey)`.
#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_weekday_hour_24() {
    let cases = [
        (
            "en-GB",
            "weekday:'short',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "Sun 03",
            "Sun, 03",
        ),
        (
            "en-GB",
            "weekday:'long',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "Sunday 03",
            "Sunday, 03",
        ),
        (
            "de",
            "weekday:'short',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "So., 03",
            "So, 03 Uhr",
        ),
        (
            "de",
            "weekday:'long',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "Sonntag, 03",
            "Sonntag, 03 Uhr",
        ),
        (
            "fr",
            "weekday:'short',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "dim. 03",
            "dim. 03 h",
        ),
        (
            "fr",
            "weekday:'long',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "dimanche 03",
            "dimanche 03 h",
        ),
        (
            "es",
            "weekday:'short',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "dom 3",
            "dom, 3",
        ),
        (
            "es",
            "weekday:'long',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "domingo 3",
            "domingo, 3",
        ),
        (
            "ru",
            "weekday:'short',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "вс, 03",
            "вс, 3",
        ),
        (
            "ru",
            "weekday:'long',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "воскресенье, 03",
            "воскресенье, 3",
        ),
        (
            "ja",
            "weekday:'short',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "3時 (日)",
            "日 3時",
        ),
        (
            "ja",
            "weekday:'long',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "3時 (日曜日)",
            "日曜日 3時",
        ),
        (
            "zh",
            "weekday:'short',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "周日03时",
            "周日 3时",
        ),
        (
            "zh",
            "weekday:'long',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "星期日03时",
            "星期日 3时",
        ),
        (
            "th",
            "weekday:'short',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "อาทิตย์ 03",
            "อาทิตย์ 03",
        ),
        (
            "th",
            "weekday:'long',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "วันอาทิตย์ 03",
            "วันอาทิตย์ 03",
        ),
        (
            "it",
            "weekday:'short',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "dom 03",
            "dom, 3",
        ),
        (
            "it",
            "weekday:'long',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "domenica 03",
            "domenica, 3",
        ),
        (
            "nl",
            "weekday:'short',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "zo 03",
            "zo, 03",
        ),
        (
            "nl",
            "weekday:'long',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "zondag 03",
            "zondag, 03",
        ),
        (
            "sv",
            "weekday:'short',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "sön 03",
            "sön 03",
        ),
        (
            "sv",
            "weekday:'long',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "söndag 03",
            "söndag 03",
        ),
        (
            "pt",
            "weekday:'short',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "dom., 03",
            "dom., 03",
        ),
        (
            "pt",
            "weekday:'long',hour:'numeric'",
            "2020, 11, 20, 3, 23, 16",
            "domingo, 03",
            "domingo, 03",
        ),
    ];
    for (locale, options, date, expected, _spidermonkey) in cases {
        run_test_actions([TestAction::assert_eq(
            format!(
                "new Intl.DateTimeFormat('{locale}', {{ {options}, timeZone: 'UTC' }}).format(Date.UTC({date}))"
            ),
            crate::JsString::from(expected),
        )]);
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

// The texts of the tests below are those of node 22 (ICU 78) for the same calls.
#[cfg(feature = "intl_bundled")]
fn assert_formats(cases: &[(&str, &str, &str)]) {
    for (locale, options, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            format!(
                "new Intl.DateTimeFormat('{locale}', Object.assign({{ timeZone: 'UTC' }}, {options}))\
                 .format(Date.UTC(2020, 0, 15, 21, 4, 5))"
            ),
            crate::JsString::from(*expected),
        )]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_hour_cycle() {
    assert_formats(&[
        ("en-US", "{ hour: 'numeric', minute: '2-digit' }", "9:04 PM"),
        (
            "en-US",
            "{ hour: 'numeric', minute: '2-digit', hour12: false }",
            "21:04",
        ),
        (
            "en-US",
            "{ hour: 'numeric', minute: '2-digit', hourCycle: 'h23' }",
            "21:04",
        ),
        (
            "en-US-u-hc-h23",
            "{ hour: 'numeric', minute: '2-digit' }",
            "21:04",
        ),
        (
            "en-US-u-hc-h23",
            "{ hour: 'numeric', minute: '2-digit', hour12: true }",
            "9:04 PM",
        ),
        (
            "en-US",
            "{ hour: 'numeric', minute: '2-digit', hour12: true, hourCycle: 'h23' }",
            "9:04 PM",
        ),
        (
            "de-DE",
            "{ hour: 'numeric', minute: '2-digit', hour12: false }",
            "21:04",
        ),
        (
            "zh-TW",
            "{ hour: 'numeric', minute: '2-digit', hour12: false }",
            "21:04",
        ),
    ]);
    // `resolvedOptions` tells the hour cycle of the pattern, and nothing where there is no hour.
    let cases = [
        ("en-US", "{ hour: 'numeric' }", "h12 true"),
        ("de-DE", "{ hour: 'numeric' }", "h23 false"),
        ("en-US", "{ hour: 'numeric', hour12: false }", "h23 false"),
        ("de-DE", "{ timeStyle: 'short', hour12: true }", "h12 true"),
        // The pattern of sv has the text `kl.`, whose letters are not those of an hour.
        (
            "sv-SE",
            "{ weekday: 'long', hour: 'numeric', minute: 'numeric', hour12: true }",
            "h12 true",
        ),
        ("en-US", "{}", "undefined undefined"),
    ];
    for (locale, options, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            format!(
                "var o = new Intl.DateTimeFormat('{locale}', {options}).resolvedOptions();\
                 o.hourCycle + ' ' + o.hour12"
            ),
            crate::JsString::from(expected),
        )]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_hour_cycle_of_the_locale_keeps_the_pattern() {
    assert_formats(&[
        (
            "en-US",
            "{ weekday: 'long', hour: 'numeric', minute: 'numeric', hour12: true }",
            "Wednesday 9:04 PM",
        ),
        (
            "en-US",
            "{ weekday: 'short', hour: 'numeric', hour12: true }",
            "Wed 9 PM",
        ),
        (
            "de-DE",
            "{ weekday: 'long', hour: 'numeric', minute: 'numeric', hour12: false }",
            "Mittwoch, 21:04",
        ),
    ]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_default_calendar() {
    assert_formats(&[
        ("th-TH", "{}", "15/1/2563"),
        ("th", "{}", "15/1/2563"),
        ("th-TH-u-ca-gregory", "{}", "15/1/2020"),
        ("th-TH", "{ calendar: 'gregory' }", "15/1/2020"),
        ("fa-IR", "{ dateStyle: 'long' }", "۲۵ دی ۱۳۹۸"),
        ("en-US", "{ calendar: 'buddhist' }", "1/15/2563 BE"),
    ]);
    for (locale, calendar) in [
        ("th-TH", "buddhist"),
        ("fa", "persian"),
        ("fa-AF", "persian"),
        ("ar-SA", "gregory"),
        ("en-US", "gregory"),
    ] {
        run_test_actions([TestAction::assert_eq(
            format!("new Intl.DateTimeFormat('{locale}').resolvedOptions().calendar"),
            crate::JsString::from(calendar),
        )]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_era_and_two_digit_year() {
    assert_formats(&[
        ("en-US", "{ era: 'short' }", "1/15/2020 AD"),
        ("en-US", "{ era: 'long', year: 'numeric' }", "2020 AD"),
        ("en-US", "{ year: '2-digit' }", "20"),
        ("de-DE", "{ year: '2-digit' }", "20"),
        // An era alone does not add a year.
        ("en-US", "{ era: 'short', month: 'long' }", "January"),
        ("en-US", "{ year: 'numeric' }", "2020"),
    ]);
}

// With `hour12`, the hour cycle that the locale named is not in the resolved locale.
#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_hour_12_drops_the_hour_cycle_of_the_locale() {
    run_test_actions([TestAction::assert_eq(
        "new Intl.DateTimeFormat('en-US-u-hc-h23', { hour: 'numeric', hour12: true })\
         .resolvedOptions().locale",
        crate::js_string!("en-US"),
    )]);
}

// Each line: the text, the calendar, the numbering system and the hour cycle that `resolvedOptions` gives.
#[cfg(feature = "intl_bundled")]
fn assert_resolved(cases: &[(&str, &str, &str)]) {
    for (locale, options, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            format!(
                "var f = new Intl.DateTimeFormat('{locale}', {{ ...{options}, timeZone: 'UTC' }});\
                 var o = f.resolvedOptions();\
                 [f.format(Date.UTC(2026, 2, 5, 0, 4, 9)), o.calendar, o.numberingSystem, o.hourCycle].join(' ')"
            ),
            crate::JsString::from(*expected),
        )]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_numbering_system() {
    assert_resolved(&[
        // The locale's own.
        ("ar-EG", "{}", "٥\u{200f}/٣\u{200f}/٢٠٢٦ gregory arab "),
        ("ar-AE", "{}", "5\u{200f}/3\u{200f}/2026 gregory latn "),
        ("fa-IR", "{}", "۱۴۰۴/۱۲/۱۴ persian arabext "),
        // The option's, also where the locale has no symbols for it.
        (
            "ar-EG",
            "{ numberingSystem: 'latn' }",
            "5\u{200f}/3\u{200f}/2026 gregory latn ",
        ),
        (
            "en-US",
            "{ numberingSystem: 'arab' }",
            "٣/٥/٢٠٢٦ gregory arab ",
        ),
        ("en-US-u-nu-arab", "{}", "٣/٥/٢٠٢٦ gregory arab "),
        // A well-formed name of none.
        (
            "ar-EG",
            "{ numberingSystem: 'nonsense' }",
            "٥\u{200f}/٣\u{200f}/٢٠٢٦ gregory arab ",
        ),
    ]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_unknown_calendar_is_the_locales() {
    assert_resolved(&[
        (
            "en-US",
            "{ calendar: 'nonsense' }",
            "3/5/2026 gregory latn ",
        ),
        (
            "th-TH",
            "{ calendar: 'nonsense' }",
            "5/3/2569 buddhist latn ",
        ),
    ]);
    run_test_actions([TestAction::assert_eq(
        "try { new Intl.DateTimeFormat('en-US', { calendar: 'a' }) } catch (error) { error.name }",
        crate::js_string!("RangeError"),
    )]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_hour_cycle_h24() {
    assert_resolved(&[
        (
            "en-US",
            "{ hour: 'numeric', minute: '2-digit', hourCycle: 'h24' }",
            "24:04 gregory latn h24",
        ),
        (
            "ar-EG",
            "{ timeStyle: 'short', hourCycle: 'h24' }",
            "٢٤:٠٤ gregory arab h24",
        ),
        (
            "zh-CN",
            "{ timeStyle: 'short', hourCycle: 'h24', numberingSystem: 'hanidec' }",
            "二四:〇四 gregory hanidec h24",
        ),
        (
            "de-DE",
            "{ timeStyle: 'short', hourCycle: 'h23' }",
            "00:04 gregory latn h23",
        ),
        // `hour12` overrides it, and a text without an hour has no cycle.
        (
            "en-US",
            "{ timeStyle: 'short', hourCycle: 'h24', hour12: true }",
            "12:04 AM gregory latn h12",
        ),
        ("en-US", "{ hourCycle: 'h24' }", "3/5/2026 gregory latn "),
    ]);
    run_test_actions([
        TestAction::assert_eq(
            "new Intl.DateTimeFormat('en-US', { hour: 'numeric', hourCycle: 'h24', timeZone: 'UTC' })\
             .format(Date.UTC(2026, 2, 5, 15))",
            crate::js_string!("15"),
        ),
        TestAction::assert_eq(
            "new Intl.DateTimeFormat('en-US', { timeStyle: 'short', hourCycle: 'h24', timeZone: 'UTC' })\
             .formatToParts(0).map(part => part.type + part.value).join(' ')",
            crate::js_string!("hour24 literal: minute00"),
        ),
    ]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_every_calendar_of_the_list() {
    run_test_actions([
        TestAction::assert_eq(
            "Intl.supportedValuesOf('calendar')\
             .filter(c => new Intl.DateTimeFormat('en', { calendar: c }).resolvedOptions().calendar !== c)\
             .join()",
            crate::js_string!(""),
        ),
        TestAction::assert_eq(
            "['ethiopic-amete-alem', 'islamicc', 'islamic', 'islamic-rgsa', 'ISO8601']\
             .map(c => new Intl.DateTimeFormat('en', { calendar: c }).resolvedOptions().calendar)\
             .join()",
            crate::js_string!("ethioaa,islamic-civil,islamic-civil,islamic-civil,iso8601"),
        ),
        TestAction::assert_eq(
            "['en-u-ca-islamic', 'en-u-ca-islamic-rgsa']\
             .map(l => new Intl.DateTimeFormat(l).resolvedOptions().calendar).join()",
            crate::js_string!("islamic-civil,islamic-civil"),
        ),
        // Each of them also writes a date.
        TestAction::assert(
            "Intl.supportedValuesOf('calendar').every(c =>\
             new Intl.DateTimeFormat('en', { calendar: c, era: 'short' }).format(0).length > 0)",
        ),
    ]);
}

/// `iso8601` writes a numeric date as `y-MM-dd` in every locale, as `node` 22 does.
#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_numeric_date_of_iso8601() {
    let cases = [
        ("{}", "2001-09-09"),
        (
            "{ year: 'numeric', month: '2-digit', day: '2-digit' }",
            "2001-09-09",
        ),
        ("{ year: 'numeric', month: 'numeric' }", "2001-09"),
        ("{ month: 'numeric', day: 'numeric' }", "09-09"),
        ("{ month: '2-digit', day: '2-digit' }", "09-09"),
        (
            "{ year: 'numeric', month: 'numeric', day: 'numeric', hour: '2-digit', \
             minute: '2-digit', second: '2-digit', hourCycle: 'h23' }",
            "2001-09-09, 01:46:40",
        ),
    ];
    for locale in ["en", "de"] {
        for (options, expected) in cases {
            let script = format!(
                "new Intl.DateTimeFormat('{locale}', Object.assign(\
                 {{ calendar: 'iso8601', timeZone: 'UTC' }}, {options})).format(1e12)"
            );
            run_test_actions([TestAction::assert_eq(
                script,
                crate::JsString::from(expected),
            )]);
        }
    }
}

/// Each line is an expression and the text that it must give.
#[cfg(feature = "intl_bundled")]
fn assert_texts(cases: &[(&'static str, &str)]) {
    let mut actions = vec![TestAction::run(indoc! {r#"
        const at = new Date(Date.UTC(2022, 11, 24, 14, 6, 7, 89));
        function f(locale, options, date = at) {
            return new Intl.DateTimeFormat(locale, { timeZone: "UTC", ...options }).format(date);
        }
        function r(locale, options, a, b) {
            return new Intl.DateTimeFormat(locale, { timeZone: "UTC", ...options }).formatRange(a, b);
        }
        function o(locale, options) {
            const found = new Intl.DateTimeFormat(locale, options).resolvedOptions();
            return Object.entries(found).map((e) => e.join("=")).join(" ");
        }
        function h(hour, minute = 0) {
            return new Date(Date.UTC(2022, 11, 24, hour, minute));
        }
    "#})];
    actions.extend(
        cases.iter().map(|(expression, expected)| {
            TestAction::assert_eq(*expression, js_string!(*expected))
        }),
    );
    run_test_actions(actions);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_weekday_keeps_its_own_width() {
    assert_texts(&[
        (
            "f('en-US', { weekday: 'short', month: 'long', day: 'numeric' })",
            "Sat, December 24",
        ),
        (
            "f('en-US', { weekday: 'long', month: 'short', day: 'numeric' })",
            "Saturday, Dec 24",
        ),
        (
            "f('en-US', { weekday: 'long', year: 'numeric', month: 'numeric', day: 'numeric' })",
            "Saturday, 12/24/2022",
        ),
        (
            "f('de', { weekday: 'short', month: 'long', day: 'numeric' })",
            "Sa., 24. Dezember",
        ),
    ]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_minutes_and_seconds_without_the_hour() {
    assert_texts(&[
        ("f('en', { minute: 'numeric', second: 'numeric' })", "06:07"),
        (
            "f('en', { minute: 'numeric', second: 'numeric', fractionalSecondDigits: 2 })",
            "06:07.08",
        ),
        ("f('en', { second: 'numeric' })", "7"),
        ("f('en', { second: '2-digit' })", "07"),
        ("f('en', { minute: 'numeric' })", "6"),
        (
            "f('en-US', { hour: '2-digit', minute: '2-digit', hour12: true }, h(2, 5))",
            "02:05 AM",
        ),
        (
            "f('en-US', { hour: '2-digit', hourCycle: 'h23' }, h(2))",
            "02",
        ),
    ]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_day_periods() {
    assert_texts(&[
        ("f('en', { dayPeriod: 'short' }, h(5))", "at night"),
        ("f('en', { dayPeriod: 'short' }, h(6))", "in the morning"),
        ("f('en', { dayPeriod: 'short' }, h(12))", "noon"),
        ("f('en', { dayPeriod: 'narrow' }, h(12))", "n"),
        ("f('en', { dayPeriod: 'long' }, h(18))", "in the evening"),
        ("f('en', { dayPeriod: 'long' }, h(21))", "at night"),
        (
            "f('en', { hour: 'numeric', dayPeriod: 'short' }, h(14))",
            "2 in the afternoon",
        ),
        (
            "f('en', { hour: 'numeric', minute: 'numeric', dayPeriod: 'short' }, h(12, 30))",
            "12:30 in the afternoon",
        ),
        (
            "f('en-GB', { dayPeriod: 'short' }, h(14))",
            "in the afternoon",
        ),
        // No data for the other languages: AM or PM alone.
        ("f('ja', { dayPeriod: 'short' }, h(5))", "\u{5348}\u{524d}"),
    ]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_ranges_of_english_dates_share_what_they_have_in_common() {
    assert_texts(&[
        (
            "r('en-US', { month: 'short', day: 'numeric', year: 'numeric' }, \
             Date.UTC(2019, 0, 3), Date.UTC(2019, 0, 5))",
            "Jan 3\u{2009}\u{2013}\u{2009}5, 2019",
        ),
        (
            "r('en-US', { month: 'short', day: 'numeric', year: 'numeric' }, \
             Date.UTC(2019, 0, 3), Date.UTC(2019, 2, 4))",
            "Jan 3\u{2009}\u{2013}\u{2009}Mar 4, 2019",
        ),
        (
            "r('en-US', { weekday: 'short', month: 'short', day: 'numeric' }, \
             Date.UTC(2019, 0, 3), Date.UTC(2019, 0, 5))",
            "Thu, Jan 3\u{2009}\u{2013}\u{2009}Sat, Jan 5",
        ),
        (
            "r('en-US', {}, Date.UTC(2019, 0, 3), Date.UTC(2019, 0, 5))",
            "1/3/2019\u{2009}\u{2013}\u{2009}1/5/2019",
        ),
        (
            "r('en-US', { month: 'short', day: 'numeric', year: 'numeric' }, \
             Date.UTC(2019, 0, 3), Date.UTC(2020, 0, 3))",
            "Jan 3, 2019\u{2009}\u{2013}\u{2009}Jan 3, 2020",
        ),
    ]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_offset_time_zones() {
    assert_texts(&[
        (
            "o('en', { timeZone: '-00' }).match(/timeZone=(\\S+)/)[1]",
            "+00:00",
        ),
        (
            "o('en', { timeZone: '-00:30' }).match(/timeZone=(\\S+)/)[1]",
            "-00:30",
        ),
        (
            "o('en', { timeZone: '+2227' }).match(/timeZone=(\\S+)/)[1]",
            "+22:27",
        ),
        (
            "o('en', { timeZone: 'europe/BERLIN' }).match(/timeZone=(\\S+)/)[1]",
            "Europe/Berlin",
        ),
        (
            "o('en', { timeZone: 'utc' }).match(/timeZone=(\\S+)/)[1]",
            "UTC",
        ),
        (
            "f('en-GB', { timeZone: '+23:00', hour: 'numeric', minute: 'numeric' })",
            "13:06",
        ),
        (
            "['+24', '+01:60', '+1', '+01:00:00', '\\u221209:00'].filter((timeZone) => { \
                 try { new Intl.DateTimeFormat('en', { timeZone }); return true; } \
                 catch (e) { return !(e instanceof RangeError); } \
             }).join()",
            "",
        ),
    ]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_resolved_options_has_the_fields_of_the_format() {
    assert_texts(&[
        (
            "o('en-US', { timeZone: 'UTC' })",
            "locale=en-US calendar=gregory numberingSystem=latn timeZone=UTC \
             year=numeric month=numeric day=numeric",
        ),
        (
            "o('en-US', { timeZone: 'UTC', weekday: 'short', hour: 'numeric', minute: 'numeric', \
             timeZoneName: 'short' })",
            "locale=en-US calendar=gregory numberingSystem=latn timeZone=UTC hourCycle=h12 \
             hour12=true weekday=short hour=numeric minute=2-digit timeZoneName=short",
        ),
        (
            "o('en-US', { timeZone: 'UTC', dateStyle: 'short', hourCycle: 'h23' })",
            "locale=en-US calendar=gregory numberingSystem=latn timeZone=UTC dateStyle=short",
        ),
        (
            "o('ja', { timeZone: 'UTC', hour: 'numeric', hour12: true }).match(/hourCycle=(\\S+)/)[1]",
            "h11",
        ),
        (
            "o('de-u-hc-h24', { timeZone: 'UTC', hour: 'numeric' }).match(/hourCycle=(\\S+)/)[1]",
            "h24",
        ),
    ]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_long_time_styles_name_the_zone() {
    assert_texts(&[
        ("f('en-US', { timeStyle: 'long' })", "2:06:07 PM UTC"),
        (
            "f('en-US', { timeStyle: 'full' })",
            "2:06:07 PM Coordinated Universal Time",
        ),
        ("f('en-US', { timeStyle: 'medium' })", "2:06:07 PM"),
        ("f('en-US-u-hc-h24', { timeStyle: 'short' })", "14:06"),
        (
            "f('en-US-u-hc-h24', { timeStyle: 'short' }, h(0, 5))",
            "24:05",
        ),
    ]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_milliseconds_and_years_of_a_short_date_style() {
    assert_texts(&[
        (
            "f('en', { minute: 'numeric', second: 'numeric', fractionalSecondDigits: 3 }, \
             new Date(Date.UTC(2019, 7, 10, 1, 2, 3, 234)))",
            "02:03.234",
        ),
        (
            "f('en-US', { dateStyle: 'short' }, new Date(Date.UTC(1886, 4, 1)))",
            "5/1/86",
        ),
        (
            "f('en-US', { dateStyle: 'medium' }, new Date(Date.UTC(1886, 4, 1)))",
            "May 1, 1886",
        ),
    ]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_two_digit_months_have_their_zero() {
    assert_texts(&[
        (
            "f('en-US', { weekday: 'short', year: 'numeric', month: '2-digit', day: '2-digit' }, \
             new Date(Date.UTC(2019, 6, 4)))",
            "Thu, 07/04/2019",
        ),
        (
            "f('es', { weekday: 'short', year: 'numeric', month: '2-digit', day: '2-digit' }, \
             new Date(Date.UTC(2019, 6, 4)))",
            "jue, 04/07/2019",
        ),
        (
            "f('en-US', { month: '2-digit' }, new Date(Date.UTC(2019, 6, 4)))",
            "07",
        ),
        (
            "o('en-US', { month: '2-digit' }).match(/month=(\\S+)/)[1]",
            "2-digit",
        ),
    ]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_a_day_period_alone_writes_no_hour_of_24() {
    assert_texts(&[
        (
            "f('en', { dayPeriod: 'short', hour12: false })",
            "in the afternoon",
        ),
        (
            "f('en', { dayPeriod: 'short', hourCycle: 'h23' })",
            "in the afternoon",
        ),
        (
            "f('en', { weekday: 'long', dayPeriod: 'short', hourCycle: 'h23' })",
            "Saturday in the afternoon",
        ),
        (
            "f('en', { dayPeriod: 'short', minute: 'numeric', hourCycle: 'h23' })",
            "6 in the afternoon",
        ),
    ]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn dtf_a_range_over_two_years_keeps_both_months() {
    assert_texts(&[
        (
            "r('en-US', { month: 'long', day: 'numeric' }, \
             Date.UTC(2019, 0, 3), Date.UTC(2019, 0, 4))",
            "January 3\u{2009}\u{2013}\u{2009}4",
        ),
        (
            "r('en-US', { month: 'long', day: 'numeric' }, \
             Date.UTC(2019, 0, 3), Date.UTC(2119, 0, 4))",
            "January 3\u{2009}\u{2013}\u{2009}January 4",
        ),
    ]);
}
