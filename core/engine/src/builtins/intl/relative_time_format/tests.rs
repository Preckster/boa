use crate::{JsString, TestAction, run_test_actions};

// Intl.RelativeTimeFormat tests; the text is what node 22 (ICU 78, CLDR 48) gives.

#[cfg(feature = "intl_bundled")]
#[test]
fn rtf_format() {
    let cases = [
        ("en", "{}", "-1, 'day'", "1 day ago"),
        ("en", "{}", "3, 'days'", "in 3 days"),
        ("en", "{ numeric: 'auto' }", "-1, 'day'", "yesterday"),
        ("en", "{ numeric: 'auto' }", "0, 'day'", "today"),
        ("en", "{ numeric: 'auto' }", "1, 'year'", "next year"),
        ("en", "{}", "-0, 'day'", "0 days ago"),
        ("en", "{}", "1.23456, 'day'", "in 1.235 days"),
        ("en", "{}", "1234567, 'year'", "in 1,234,567 years"),
        ("en", "{ style: 'short' }", "-5, 'minute'", "5 min. ago"),
        ("en", "{ style: 'narrow' }", "2, 'hour'", "in 2h"),
        ("de", "{}", "-2, 'week'", "vor 2 Wochen"),
        ("es", "{ numeric: 'auto' }", "-2, 'day'", "anteayer"),
        ("fr", "{}", "5, 'month'", "dans 5 mois"),
        ("ja", "{}", "-3, 'quarter'", "3 四半期前"),
    ];
    for (locale, options, args, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            format!("new Intl.RelativeTimeFormat('{locale}', {options}).format({args})"),
            JsString::from(expected),
        )]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn rtf_format_to_parts() {
    let cases = [
        (
            "new Intl.RelativeTimeFormat('en').formatToParts(3, 'hours')",
            "literal:in |integer:3:hour|literal: hours",
        ),
        (
            "new Intl.RelativeTimeFormat('en', { numeric: 'auto' }).formatToParts(-1, 'day')",
            "literal:yesterday",
        ),
        (
            "new Intl.RelativeTimeFormat('en').formatToParts(-1234.5, 'day')",
            "integer:1:day|group:,:day|integer:234:day|decimal:.:day|fraction:5:day|literal: days ago",
        ),
    ];
    for (script, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            format!(
                "{script}.map(p => p.type + ':' + p.value + (p.unit ? ':' + p.unit : '')).join('|')"
            ),
            JsString::from(expected),
        )]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn rtf_options_and_errors() {
    run_test_actions([
        TestAction::assert_eq(
            "JSON.stringify(new Intl.RelativeTimeFormat('en-GB', { style: 'short', numeric: 'auto' }).resolvedOptions())",
            JsString::from(
                r#"{"locale":"en-GB","style":"short","numeric":"auto","numberingSystem":"latn"}"#,
            ),
        ),
        TestAction::assert_native_error(
            "new Intl.RelativeTimeFormat('en').format(1, 'fortnight')",
            crate::JsNativeErrorKind::Range,
            "`unit` is not a unit of `RelativeTimeFormat`",
        ),
        TestAction::assert_native_error(
            "new Intl.RelativeTimeFormat('en').format(Infinity, 'day')",
            crate::JsNativeErrorKind::Range,
            "`value` must be a finite number",
        ),
        TestAction::assert_native_error(
            "Intl.RelativeTimeFormat('en')",
            crate::JsNativeErrorKind::Type,
            "cannot call `Intl.RelativeTimeFormat` constructor without `new`",
        ),
        TestAction::assert_eq(
            "Object.prototype.toString.call(new Intl.RelativeTimeFormat('en'))",
            JsString::from("[object Intl.RelativeTimeFormat]"),
        ),
        // CoerceOptionsToObject: a primitive is an object without the options (a string has
        // `length` and the indexes, none of them is an option); `null` is a TypeError.
        TestAction::assert_eq(
            "new Intl.RelativeTimeFormat('en', 'x').format(2, 'day')",
            JsString::from("in 2 days"),
        ),
        TestAction::assert_eq(
            "new Intl.RelativeTimeFormat('en', 5).resolvedOptions().style",
            JsString::from("long"),
        ),
        TestAction::assert_native_error(
            "new Intl.RelativeTimeFormat('en', null)",
            crate::JsNativeErrorKind::Type,
            "cannot convert 'null' or 'undefined' to object",
        ),
    ]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn rtf_numbering_system_option() {
    let cases = [
        (
            "new Intl.RelativeTimeFormat('ar-EG', { numberingSystem: 'latn' }).format(-1234.5, 'day')",
            "قبل 1,234.5 يوم",
        ),
        (
            "new Intl.RelativeTimeFormat('en-US', { numberingSystem: 'arab' }).format(3, 'hour')",
            "in ٣ hours",
        ),
        (
            "new Intl.RelativeTimeFormat('en-US', { numberingSystem: 'arab' }).formatToParts(3, 'hour')\
             .map(p => p.type + ':' + p.value).join('|')",
            "literal:in |integer:٣|literal: hours",
        ),
        (
            "const o = new Intl.RelativeTimeFormat('ar-EG', { numberingSystem: 'latn' })\
             .resolvedOptions(); o.locale + ' ' + o.numberingSystem",
            "ar-EG latn",
        ),
        (
            "new Intl.RelativeTimeFormat('ar-EG').format(3, 'hour')",
            "خلال ٣ ساعات",
        ),
    ];
    for (script, expected) in cases {
        run_test_actions([TestAction::assert_eq(script, JsString::from(expected))]);
    }
}
