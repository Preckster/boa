use indoc::indoc;

use crate::{JsNativeErrorKind, TestAction, js_string, run_test_actions};

/// Helpers of the tests: `of(locale, type, code, options)`.
const HELPERS: &str = indoc! {r#"
    function of(locale, type, code, options) {
        const names = new Intl.DisplayNames(locale, { type, ...options });
        return String(names.of(code));
    }
    function each(locale, type, codes, options) {
        return codes.map(code => of(locale, type, code, options)).join(" | ");
    }
"#};

/// The text that SpiderMonkey gives for `actual`.
fn text(actual: &'static str, expected: &str) -> TestAction {
    TestAction::assert_eq(actual, js_string!(expected))
}

#[test]
fn display_names_languages() {
    run_test_actions([
        TestAction::run(HELPERS),
        text(
            r#"each("en", "language", ["en-US", "en-GB", "zh-Hans", "zh-Hant-TW", "sr-Latn-BA"])"#,
            "American English | British English | Simplified Chinese | \
             Chinese (Traditional, Taiwan) | Serbian (Latin, Bosnia & Herzegovina)",
        ),
        text(
            r#"each("en", "language", ["en-US", "en-GB"], { style: "short" })"#,
            "US English | UK English",
        ),
        text(
            r#"each("en", "language", ["en-US", "es-419"], { languageDisplay: "standard" })"#,
            "English (United States) | Spanish (Latin America)",
        ),
        // Variants, renamed codes, and codes that have no name.
        text(
            r#"each("en", "language", ["ca-valencia", "iw", "xx-yy", "en-qaaa", "und"])"#,
            "Catalan (Valencian) | Hebrew | xx-YY | en-Qaaa | und",
        ),
        // A name with parentheses has brackets inside the parentheses of the pattern.
        text(
            r#"of("en", "language", "en-MM")"#,
            "English (Myanmar [Burma])",
        ),
        text(
            r#"each("zh-TW", "language", ["en-US", "de"])"#,
            "英文（美國） | 德文",
        ),
        text(
            r#"each("en", "language", ["xx", "en-XX"], { fallback: "none" })"#,
            "undefined | undefined",
        ),
    ]);
}

#[test]
fn display_names_regions_and_scripts() {
    run_test_actions([
        TestAction::run(HELPERS),
        text(
            r#"each("en", "region", ["us", "419", "HK", "BU", "XX"])"#,
            "United States | Latin America | Hong Kong SAR China | Myanmar (Burma) | XX",
        ),
        text(
            r#"each("en", "region", ["US", "HK"], { style: "narrow" })"#,
            "US | Hong Kong",
        ),
        text(
            r#"each("de", "region", ["AT", "CH"])"#,
            "Österreich | Schweiz",
        ),
        // A locale that has few names of its own takes the others from its parent.
        text(r#"of("de-AT", "region", "DE")"#, "Deutschland"),
        text(
            r#"each("en", "script", ["latn", "Hans", "Qaaa"])"#,
            "Latin | Simplified Han | Qaaa",
        ),
        text(
            r#"each("en", "script", ["Hans", "Hant"], { style: "short" })"#,
            "Simplified | Traditional",
        ),
    ]);
}

#[test]
fn display_names_currencies_calendars_and_fields() {
    run_test_actions([
        TestAction::run(HELPERS),
        text(
            r#"each("en", "currency", ["usd", "CNY", "ABC"])"#,
            "US Dollar | Chinese Yuan | ABC",
        ),
        text(
            r#"each("en", "currency", ["USD", "CNY"], { style: "short" })"#,
            "$ | CN¥",
        ),
        text(r#"of("en", "currency", "CNY", { style: "narrow" })"#, "¥"),
        text(
            r#"each("en", "calendar", ["gregory", "ethioaa", "islamic-civil", "islamic-rgsa"])"#,
            "Gregorian Calendar | Ethiopic Amete Alem Calendar | \
             Hijri Calendar (tabular, civil epoch) | islamic-rgsa",
        ),
        text(
            r#"each("en", "dateTimeField", ["weekOfYear", "weekday", "dayPeriod", "timeZoneName"])"#,
            "week | day of the week | AM/PM | time zone",
        ),
        text(
            r#"each("de", "dateTimeField", ["hour", "minute"], { style: "short" })"#,
            "Std. | Min.",
        ),
    ]);
}

#[test]
fn display_names_locales_and_options() {
    run_test_actions([
        text(
            r#"JSON.stringify(new Intl.DisplayNames("de-AT-u-ca-buddhist", { type: "language" }).resolvedOptions())"#,
            r#"{"locale":"de-AT","style":"long","type":"language","fallback":"code","languageDisplay":"dialect"}"#,
        ),
        text(
            r#"JSON.stringify(new Intl.DisplayNames(["tlh", "zh-TW"], { type: "region", style: "short" }).resolvedOptions())"#,
            r#"{"locale":"zh-TW","style":"short","type":"region","fallback":"code"}"#,
        ),
        // A locale with no names at all gives way to the default one.
        text(
            r#"new Intl.DisplayNames("tlh", { type: "region" }).resolvedOptions().locale"#,
            "en-US",
        ),
        text(
            r#"new Intl.DisplayNames("de-Latn-XX", { type: "region" }).resolvedOptions().locale"#,
            "de",
        ),
        text(
            r#"Intl.DisplayNames.supportedLocalesOf(["de-AT", "xx", "tlh", "zh-Hant-TW", "en-u-nu-arab"]).join()"#,
            "de-AT,zh-Hant-TW,en-u-nu-arab",
        ),
        text(
            r#"Object.prototype.toString.call(new Intl.DisplayNames("en", { type: "region" }))"#,
            "[object Intl.DisplayNames]",
        ),
    ]);
}

#[test]
fn display_names_errors() {
    let type_error =
        |code, message| TestAction::assert_native_error(code, JsNativeErrorKind::Type, message);
    run_test_actions([
        type_error(
            r#"new Intl.DisplayNames("en")"#,
            "`Intl.DisplayNames` requires an options object",
        ),
        type_error(
            r#"new Intl.DisplayNames("en", {})"#,
            "`Intl.DisplayNames` requires the option `type`",
        ),
        type_error(
            r#"Intl.DisplayNames("en", { type: "region" })"#,
            "cannot call `Intl.DisplayNames` constructor without `new`",
        ),
        TestAction::run(HELPERS),
        TestAction::run(indoc! {r#"
            const invalid = {
                language: ["root", "a", "en_US", "en-u-ca-gregory", ""],
                region: ["a", "USA", "12"],
                script: ["Lat", "Latin"],
                currency: ["US", "US1"],
                calendar: ["ab", "gregorian", "islamic_civil"],
                dateTimeField: ["week", ""],
            };
            const accepted = [];
            for (const [type, codes] of Object.entries(invalid)) {
                for (const code of codes) {
                    try {
                        of("en", type, code);
                        accepted.push(type + " " + code);
                    } catch (e) {
                        if (!(e instanceof RangeError)) accepted.push(e.name + " " + code);
                    }
                }
            }
        "#}),
        text("accepted.join()", ""),
    ]);
}

#[test]
fn display_names_of_may_write_to_its_object() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            const names = new Intl.DisplayNames("en", { type: "region" });
            const code = { toString() { names.x = 1; return "US"; } };
        "#}),
        text("names.of(code)", "United States"),
    ]);
}
