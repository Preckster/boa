use crate::builtins::intl::number_format::RoundingIncrement;
#[cfg(feature = "intl_bundled")]
use crate::{Context, js_string, run_test_actions_with};
use crate::{TestAction, run_test_actions};
use fixed_decimal::RoundingIncrement::*;
#[cfg(feature = "intl_bundled")]
use indoc::indoc;

#[cfg(feature = "intl_bundled")]
#[test]
fn numbering_system_option() {
    let mut context = Context::default();

    run_test_actions_with(
        [
            TestAction::run(indoc! {"
                const nf = new Intl.NumberFormat('en-US', { numberingSystem: 'arab' });
                const compact = new Intl.NumberFormat('en-US-u-nu-latn', {
                    notation: 'compact',
                    numberingSystem: 'arab',
                });
                const thai = new Intl.NumberFormat('th-u-nu-thai');
            "}),
            TestAction::assert_eq("nf.resolvedOptions().numberingSystem", js_string!("arab")),
            TestAction::assert_eq("nf.resolvedOptions().locale", js_string!("en-US")),
            TestAction::assert_eq("nf.format(123)", js_string!("١٢٣")),
            TestAction::assert_eq("compact.resolvedOptions().locale", js_string!("en-US")),
            TestAction::assert_eq("compact.format(123)", js_string!("١٢٣")),
            TestAction::assert_eq("thai.format(123)", js_string!("๑๒๓")),
        ],
        &mut context,
    );
}

#[test]
fn u16_to_rounding_increment_sunny_day() {
    #[rustfmt::skip]
    let valid_cases: [(u16, RoundingIncrement); 15] = [
        // Singles
        (1, RoundingIncrement::from_parts(MultiplesOf1, 0).unwrap()),
        (2, RoundingIncrement::from_parts(MultiplesOf2, 0).unwrap()),
        (5, RoundingIncrement::from_parts(MultiplesOf5, 0).unwrap()),
        // Tens
        (10, RoundingIncrement::from_parts(MultiplesOf1, 1).unwrap()),
        (20, RoundingIncrement::from_parts(MultiplesOf2, 1).unwrap()),
        (25, RoundingIncrement::from_parts(MultiplesOf25, 0).unwrap()),
        (50, RoundingIncrement::from_parts(MultiplesOf5, 1).unwrap()),
        // Hundreds
        (100, RoundingIncrement::from_parts(MultiplesOf1, 2).unwrap()),
        (200, RoundingIncrement::from_parts(MultiplesOf2, 2).unwrap()),
        (250, RoundingIncrement::from_parts(MultiplesOf25, 1).unwrap()),
        (500, RoundingIncrement::from_parts(MultiplesOf5, 2).unwrap()),
        // Thousands
        (1000, RoundingIncrement::from_parts(MultiplesOf1, 3).unwrap()),
        (2000, RoundingIncrement::from_parts(MultiplesOf2, 3).unwrap()),
        (2500, RoundingIncrement::from_parts(MultiplesOf25, 2).unwrap()),
        (5000, RoundingIncrement::from_parts(MultiplesOf5, 3).unwrap()),
    ];

    for (num, increment) in valid_cases {
        assert_eq!(RoundingIncrement::from_u16(num), Some(increment));
    }
}

#[test]
fn u16_to_rounding_increment_rainy_day() {
    const INVALID_CASES: [u16; 9] = [0, 4, 6, 24, 10000, 65535, 7373, 140, 1500];

    for num in INVALID_CASES {
        assert!(RoundingIncrement::from_u16(num).is_none());
    }
}

// The styles of Intl.NumberFormat: the text is what SpiderMonkey and V8 give (checked with CLDR 48).

#[cfg(feature = "intl_bundled")]
#[test]
fn nf_currency_percent_unit() {
    let cases = [
        (
            "en-US",
            "{ style: 'currency', currency: 'USD' }",
            1234.5,
            "$1,234.50",
        ),
        (
            "en-US",
            "{ style: 'currency', currency: 'EUR' }",
            -1234.567,
            "-€1,234.57",
        ),
        (
            "en-US",
            "{ style: 'currency', currency: 'JPY' }",
            1234.5,
            "¥1,235",
        ),
        (
            "en-US",
            "{ style: 'currency', currency: 'KWD' }",
            1.5,
            "KWD\u{a0}1.500",
        ),
        (
            "en-US",
            "{ style: 'currency', currency: 'USD', currencyDisplay: 'code' }",
            1234.5,
            "USD\u{a0}1,234.50",
        ),
        (
            "en-GB",
            "{ style: 'currency', currency: 'USD' }",
            1234.5,
            "US$1,234.50",
        ),
        (
            "de-DE",
            "{ style: 'currency', currency: 'EUR' }",
            1234.5,
            "1.234,50\u{a0}€",
        ),
        ("en-US", "{ style: 'percent' }", 0.256, "26%"),
        (
            "en-US",
            "{ style: 'percent', minimumFractionDigits: 1 }",
            -0.2567,
            "-25.7%",
        ),
        ("de-DE", "{ style: 'percent' }", 0.256, "26\u{a0}%"),
        (
            "en-US",
            "{ style: 'unit', unit: 'kilometer' }",
            12.5,
            "12.5 km",
        ),
        (
            "en-US",
            "{ style: 'unit', unit: 'kilometer-per-hour' }",
            50.0,
            "50 km/h",
        ),
        ("fr-FR", "{}", 1_234_567.5, "1\u{202f}234\u{202f}567,5"),
        // The space between a letter symbol and the number of de-CH (and it-CH, en-CH) stays, and
        // so do the marks of direction of ar-SA: node 22 has these texts. (The sign of a negative
        // price goes in front of the text in every locale; see the not-done list of the row.)
        (
            "de-CH",
            "{ style: 'currency', currency: 'CHF' }",
            1_234_567.891,
            "CHF\u{a0}1'234'567.89",
        ),
        (
            "de-CH",
            "{ style: 'currency', currency: 'USD' }",
            1234.5,
            "$\u{a0}1'234.50",
        ),
        (
            "de-CH",
            "{ style: 'currency', currency: 'CHF' }",
            0.0,
            "CHF\u{a0}0.00",
        ),
        (
            "ar-SA",
            "{ style: 'currency', currency: 'EUR' }",
            1234.567,
            "\u{200f}\u{661}\u{66c}\u{662}\u{663}\u{664}\u{66b}\u{665}\u{667}\u{a0}\u{20ac}",
        ),
        (
            "ar-SA",
            "{ style: 'currency', currency: 'EUR' }",
            -1234.567,
            "\u{61c}-\u{200f}\u{661}\u{66c}\u{662}\u{663}\u{664}\u{66b}\u{665}\u{667}\u{a0}\u{20ac}",
        ),
    ];
    for (locale, options, value, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            format!("new Intl.NumberFormat('{locale}', {options}).format({value})"),
            crate::JsString::from(expected),
        )]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn nf_format_to_parts() {
    let cases = [
        (
            "new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' }).formatToParts(-1234.5)",
            "minusSign:-|currency:$|integer:1|group:,|integer:234|decimal:.|fraction:50",
        ),
        (
            "new Intl.NumberFormat('de-CH', { style: 'currency', currency: 'CHF' }).formatToParts(1234.5)",
            "currency:CHF|literal:\u{a0}|integer:1|group:'|integer:234|decimal:.|fraction:50",
        ),
        (
            "new Intl.NumberFormat('de-DE', { style: 'percent' }).formatToParts(0.256)",
            "integer:26|literal:\u{a0}|percentSign:%",
        ),
        (
            "new Intl.NumberFormat('en-US', { notation: 'compact' }).formatToParts(1234567)",
            "integer:1|decimal:.|fraction:2|compact:M",
        ),
        (
            "new Intl.NumberFormat('en-US', { style: 'unit', unit: 'kilometer-per-hour' }).formatToParts(50)",
            "integer:50|literal: |unit:km/h",
        ),
    ];
    for (script, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            format!("{script}.map(p => p.type + ':' + p.value).join('|')"),
            crate::JsString::from(expected),
        )]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn nf_format_range() {
    // The locale, the options, the two ends and the text.
    let cases = [
        // One character is written twice, more than one only once.
        (
            "en-US",
            "style: 'currency', currency: 'USD', maximumFractionDigits: 0",
            "3, 5",
            "$3 – $5",
        ),
        (
            "en-US",
            "style: 'currency', currency: 'USD', signDisplay: 'always'",
            "2.9, 3.1",
            "+$2.90–3.10",
        ),
        (
            "pt-PT",
            "style: 'currency', currency: 'EUR', maximumFractionDigits: 0",
            "3, 5",
            "3 - 5\u{a0}€",
        ),
        ("en-US", "", "-5, -3", "-5 – -3"),
        ("en-US", "", "-3, 5", "-3 – 5"),
        ("en-US", "", "5, 3", "5–3"),
        ("en-US", "style: 'percent'", "0.03, 0.05", "3% – 5%"),
        (
            "en-US",
            "style: 'unit', unit: 'kilometer'",
            "3, 5",
            "3–5 km",
        ),
        // The name of a unit is written once and does not count for the spaces; a sign does.
        (
            "en-US",
            "style: 'unit', unit: 'kilometer'",
            "-5, -3",
            "-5 – -3 km",
        ),
        (
            "en-US",
            "style: 'unit', unit: 'kilometer-per-hour', unitDisplay: 'long', signDisplay: 'always'",
            "3, 5",
            "+3 – +5 kilometers per hour",
        ),
        // The plural of the second end.
        (
            "en-US",
            "style: 'unit', unit: 'day', unitDisplay: 'long'",
            "1, 2",
            "1–2 days",
        ),
        // A compact name goes with the sign and the currency, not with the number.
        ("en-US", "notation: 'compact'", "3000, 5000", "3K – 5K"),
        (
            "en-US",
            "notation: 'compact', compactDisplay: 'long'",
            "1000, 2000",
            "1–2 thousand",
        ),
        (
            "en-US",
            "notation: 'compact', style: 'currency', currency: 'EUR'",
            "1000, 2000",
            "€1–2K",
        ),
        (
            "en-US",
            "notation: 'compact', style: 'currency', currency: 'EUR'",
            "-1000, -500",
            "-€1K – -€500",
        ),
        // An exponent is written at both ends.
        ("en-US", "notation: 'scientific'", "3, 5", "3E0 – 5E0"),
        ("ja-JP", "", "3, 3", "約3"),
        ("fr-FR", "", "3, 3", "≃3"),
        (
            "ja-JP",
            "style: 'unit', unit: 'kilometer-per-hour', unitDisplay: 'long'",
            "3, 3",
            "時速 約3 キロメートル",
        ),
        ("en-US", "", "-Infinity, 1", "-∞ – 1"),
        // Both ends are written the same.
        ("en-US", "maximumFractionDigits: 0", "2.9, 3.1", "~3"),
        ("de-DE", "", "3, 3", "≈3"),
        ("ja-JP", "", "3, 5", "3～5"),
    ];
    for (locale, options, ends, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            format!("new Intl.NumberFormat('{locale}', {{ {options} }}).formatRange({ends})"),
            crate::JsString::from(expected),
        )]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn nf_format_range_to_parts_and_errors() {
    run_test_actions([
        TestAction::run(
            "const nf = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD', \
             signDisplay: 'always' });\
             const parts = (x, y) => nf.formatRangeToParts(x, y)\
             .map(p => p.type + ':' + p.value + ':' + p.source).join('|');",
        ),
        TestAction::assert_eq(
            "parts(2, 3)",
            crate::js_string!(
                "plusSign:+:shared|currency:$:shared|integer:2:startRange|decimal:.:startRange|\
                 fraction:00:startRange|literal:–:shared|integer:3:endRange|decimal:.:endRange|\
                 fraction:00:endRange"
            ),
        ),
        TestAction::assert_eq(
            "parts(1, 1)",
            crate::js_string!(
                "approximatelySign:~:shared|plusSign:+:shared|currency:$:shared|integer:1:shared|\
                 decimal:.:shared|fraction:00:shared"
            ),
        ),
        TestAction::assert_native_error(
            "nf.formatRange(NaN, 1)",
            crate::JsNativeErrorKind::Range,
            "`formatRange` cannot format a range of `NaN`",
        ),
        TestAction::assert_native_error(
            "nf.formatRangeToParts(1)",
            crate::JsNativeErrorKind::Type,
            "`formatRangeToParts` needs a start and an end",
        ),
        TestAction::assert_native_error(
            "nf.formatRange.call({}, 1, 2)",
            crate::JsNativeErrorKind::Type,
            "`formatRange` can only be called on an `Intl.NumberFormat` object",
        ),
    ]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn nf_accounting_sign() {
    // The locale, the options, the value and the text.
    let cases = [
        ("en-US", "", "-987", "($987.00)"),
        ("en-US", "", "-0", "($0.00)"),
        ("en-US", "", "987", "$987.00"),
        ("en-US", "signDisplay: 'never'", "-987", "$987.00"),
        ("en-US", "signDisplay: 'negative'", "-0", "$0.00"),
        ("en-US", "", "-Infinity", "($∞)"),
        // The data has no names of currencies: the symbol stands, without parentheses.
        ("en-US", "currencyDisplay: 'name'", "-1", "-$1.00"),
        ("ko-KR", "", "-987", "(US$987.00)"),
        // No parentheses with a compact name.
        ("en-US", "notation: 'compact'", "-999999", "-$1M"),
        ("en-US", "notation: 'compact'", "-987", "($987)"),
        // German writes a minus sign also in the accounting format.
        ("de-DE", "", "-987", "-987,00\u{a0}$"),
    ];
    for (locale, options, value, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            format!(
                "new Intl.NumberFormat('{locale}', {{ style: 'currency', currency: 'USD', \
                 currencySign: 'accounting', {options} }}).format({value})"
            ),
            crate::JsString::from(expected),
        )]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn nf_sign_of_a_unit_and_rounding() {
    let cases = [
        // The name of the unit stands before the number, the sign with the number.
        (
            "new Intl.NumberFormat('ja-JP', { style: 'unit', unit: 'kilometer-per-hour', \
             unitDisplay: 'long' }).formatToParts(-987).map(p => p.type).join()",
            "unit,literal,minusSign,integer,literal,unit",
        ),
        (
            "[10, 20, 25, 2500, 5000].map(roundingIncrement => new Intl.NumberFormat('en', \
             { roundingIncrement, minimumFractionDigits: 3 }).resolvedOptions()\
             .roundingIncrement).join()",
            "10,20,25,2500,5000",
        ),
        (
            "new Intl.NumberFormat('en', { minimumSignificantDigits: 3, \
             maximumSignificantDigits: 3 }).format(0.0009999)",
            "0.00100",
        ),
        (
            "['ceil', 'floor', 'expand', 'trunc', 'halfCeil', 'halfFloor', 'halfExpand', \
             'halfTrunc', 'halfEven'].filter(roundingMode => new Intl.NumberFormat('en', \
             { roundingMode }).resolvedOptions().roundingMode !== roundingMode).join()",
            "",
        ),
        ("String(new Intl.NumberFormat().format.length)", "1"),
    ];
    for (script, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            script,
            crate::JsString::from(expected),
        )]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn nf_compact_rounding() {
    // The locale, the options, the value and the text.
    let cases = [
        // Two significant digits where the integer part would have fewer, else none of a fraction.
        ("en-US", "", "0.16", "0.16"),
        ("en-US", "", "0.00159", "0.0016"),
        ("en-US", "", "-0.16", "-0.16"),
        ("en-US", "", "1.59", "1.6"),
        ("en-US", "", "15.9", "16"),
        ("en-US", "", "9876", "9.9K"),
        ("en-US", "", "98765", "99K"),
        ("en-US", "", "987654321", "988M"),
        // Rounding reaches the next name.
        ("en-US", "", "999.9", "1K"),
        ("en-US", "", "999999", "1M"),
        ("en-US", "compactDisplay: 'long'", "999999", "1 million"),
        // German has no short name for a thousand.
        ("de-DE", "", "98765", "98.765"),
        ("de-DE", "", "9876", "9876"),
        // The digit options of the script are kept.
        ("en-US", "maximumFractionDigits: 2", "1234", "1.23K"),
        ("en-US", "minimumFractionDigits: 1", "1000", "1.0K"),
        (
            "en-US",
            "maximumSignificantDigits: 1, roundingMode: 'trunc'",
            "1999999",
            "1M",
        ),
        // A currency's own digits are for the standard notation only.
        ("en-US", "style: 'currency', currency: 'USD'", "1000", "$1K"),
        (
            "en-US",
            "style: 'currency', currency: 'USD', maximumFractionDigits: 1",
            "1000",
            "$1K",
        ),
    ];
    for (locale, options, value, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            format!(
                "new Intl.NumberFormat('{locale}', {{ notation: 'compact', {options} }}).format({value})"
            ),
            crate::JsString::from(expected),
        )]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn nf_compact_parts_of_separators() {
    let cases = [
        ("en-US", "0.159", "integer:0|decimal:.|fraction:16"),
        ("de-DE", "98765", "integer:98|group:.|integer:765"),
        ("de-DE", "1.59", "integer:1|decimal:,|fraction:6"),
    ];
    for (locale, value, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            format!(
                "new Intl.NumberFormat('{locale}', {{ notation: 'compact' }}).formatToParts({value})\
                 .map(p => p.type + ':' + p.value).join('|')"
            ),
            crate::JsString::from(expected),
        )]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn nf_nan_and_infinity() {
    // The locale, the options, and the texts of NaN, Infinity and -Infinity.
    let cases = [
        ("en-US", "{}", "NaN|∞|-∞"),
        (
            "en-US",
            "{ style: 'currency', currency: 'USD' }",
            "$NaN|$∞|-$∞",
        ),
        ("en-US", "{ style: 'percent' }", "NaN%|∞%|-∞%"),
        (
            "de-DE",
            "{ style: 'currency', currency: 'EUR' }",
            "NaN\u{a0}€|∞\u{a0}€|-∞\u{a0}€",
        ),
        (
            "en-US",
            "{ style: 'unit', unit: 'kilometer', unitDisplay: 'long' }",
            "NaN kilometers|∞ kilometers|-∞ kilometers",
        ),
        (
            "ru-RU",
            "{ style: 'unit', unit: 'kilometer', unitDisplay: 'long' }",
            "не\u{a0}число километра|∞ километра|-∞ километра",
        ),
        ("en-US", "{ notation: 'compact' }", "NaN|∞|-∞"),
        ("en-US", "{ minimumIntegerDigits: 3 }", "NaN|∞|-∞"),
        ("en-US", "{ signDisplay: 'always' }", "+NaN|+∞|-∞"),
        ("en-US", "{ signDisplay: 'exceptZero' }", "NaN|+∞|-∞"),
        ("en-US", "{ signDisplay: 'negative' }", "NaN|∞|-∞"),
        ("en-US", "{ signDisplay: 'never' }", "NaN|∞|∞"),
        ("ar", "{}", "ليس\u{a0}رقمًا|∞|\u{200e}-∞"),
        ("kk-Arab", "{}", "سان\u{a0}ەمەس|∞|-∞"),
        ("kk", "{}", "сан\u{a0}емес|∞|-∞"),
        ("zh-TW", "{}", "非數值|∞|-∞"),
        ("zh-CN", "{}", "NaN|∞|-∞"),
        ("fi-FI", "{}", "epäluku|∞|−∞"),
    ];
    for (locale, options, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            format!(
                "[NaN, Infinity, -Infinity]\
                 .map(v => new Intl.NumberFormat('{locale}', {options}).format(v)).join('|')"
            ),
            crate::JsString::from(expected),
        )]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn nf_nan_and_infinity_from_strings_parts_and_to_locale_string() {
    let cases = [
        (
            "['abc', '1e400', '-1e400', 'Infinity', ' -Infinity ', 'infinity', undefined]\
             .map(v => new Intl.NumberFormat('en-US').format(v)).join('|')",
            "NaN|∞|-∞|∞|-∞|NaN|NaN",
        ),
        // A string keeps the digits that a Number would lose.
        (
            "new Intl.NumberFormat('en-US').format('12345678901234567890')",
            "12,345,678,901,234,567,890",
        ),
        (
            "new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' })\
             .formatToParts(-Infinity).map(p => p.type + ':' + p.value).join('|')",
            "minusSign:-|currency:$|infinity:∞",
        ),
        (
            "new Intl.NumberFormat('en-US', { style: 'percent' })\
             .formatToParts(NaN).map(p => p.type + ':' + p.value).join('|')",
            "nan:NaN|percentSign:%",
        ),
        (
            "new Intl.NumberFormat('en-US').formatToParts(NaN)\
             .map(p => p.type + ':' + p.value).join('|')",
            "nan:NaN",
        ),
        (
            "[NaN.toLocaleString('en-US'), Infinity.toLocaleString('en-US'),\
              (-Infinity).toLocaleString('de-DE'),\
              NaN.toLocaleString('en-US', { style: 'currency', currency: 'USD' })].join('|')",
            "NaN|∞|-∞|$NaN",
        ),
    ];
    for (script, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            script,
            crate::JsString::from(expected),
        )]);
    }
}

// No locale of the bundled data writes anything after the digits of a plain number, so what
// `replace_digits` keeps there is checked on parts made by hand.
#[test]
fn nf_replace_digits_keeps_both_sides() {
    use super::FormattedNumber;

    let mut number = FormattedNumber::symbol("(", "literal");
    number.extend(&FormattedNumber::symbol("1", "integer"));
    number.extend(&FormattedNumber::symbol(",", "group"));
    number.extend(&FormattedNumber::symbol("000", "integer"));
    number.extend(&FormattedNumber::symbol("-", "minusSign"));

    let result = number.replace_digits(&FormattedNumber::symbol("∞", "infinity"));
    let kinds: Vec<_> = result.parts.iter().map(|part| part.kind).collect();
    assert_eq!(result.text, "(∞-");
    assert_eq!(kinds, ["literal", "infinity", "minusSign"]);
}

#[test]
fn nf_scientific_and_engineering_notation() {
    let cases = [
        // A page asks this before it decides to bring its own `Intl.NumberFormat`.
        (
            "new Intl.NumberFormat('en', { style: 'unit', unit: 'bit', unitDisplay: 'long',\
             notation: 'scientific' }).format(1e4)",
            "1E4 bits",
        ),
        (
            "[0, 1, -1500, 123456, 0.000123, 9.99999, Infinity, NaN]\
             .map(v => new Intl.NumberFormat('en-US', { notation: 'scientific' }).format(v))\
             .join('|')",
            "0E0|1E0|-1.5E3|1.235E5|1.23E-4|1E1|\u{221e}|NaN",
        ),
        (
            "[123456, 0.000123, 999999.9, 1000]\
             .map(v => new Intl.NumberFormat('en-US', { notation: 'engineering' }).format(v))\
             .join('|')",
            "123.456E3|123E-6|1E6|1E3",
        ),
        (
            "new Intl.NumberFormat('en-US', { notation: 'scientific' })\
             .formatToParts(-0.00015).map(p => p.type + ':' + p.value).join('|')",
            "minusSign:-|integer:1|decimal:.|fraction:5|exponentSeparator:E|exponentMinusSign:-|exponentInteger:4",
        ),
        // No grouping in the exponent.
        (
            "new Intl.NumberFormat('en-US', { notation: 'scientific' }).format(10n ** 1000n)",
            "1E1000",
        ),
        (
            "new Intl.NumberFormat('en-US', { style: 'percent', notation: 'scientific' })\
             .format(0.5)",
            "5E1%",
        ),
        (
            "new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD',\
             notation: 'scientific' }).format(-1234)",
            "-$1.234E3",
        ),
        (
            "new Intl.NumberFormat('de-DE', { notation: 'scientific' }).format(1500)",
            "1,5E3",
        ),
    ];
    for (script, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            script,
            crate::JsString::from(expected),
        )]);
    }
}

// The `numberingSystem` option: every part of a number is in the digits that the script asked for.
// The texts are what node 22 (ICU 78, CLDR 48) gives.

#[cfg(feature = "intl_bundled")]
#[test]
fn nf_numbering_system_plain_compact_and_unit() {
    let cases = [
        ("ar-EG", "latn", "", "1,234.5|\u{200e}-1,234.5"),
        ("ar-EG", "arab", "", "١٬٢٣٤٫٥|\u{61c}-١٬٢٣٤٫٥"),
        ("fa-IR", "latn", "", "1,234.5|\u{200e}−1,234.5"),
        ("en-US", "hanidec", "", "一,二三四.五|-一,二三四.五"),
        (
            "ar-EG",
            "latn",
            "notation: 'compact'",
            "1.2\u{a0}ألف|\u{200e}-1.2\u{a0}ألف",
        ),
        (
            "ar-EG",
            "latn",
            "notation: 'scientific'",
            "1.235E3|\u{200e}-1.235E3",
        ),
        (
            "ar-EG",
            "latn",
            "notation: 'engineering'",
            "1.235E3|\u{200e}-1.235E3",
        ),
        (
            "ar-EG",
            "latn",
            "style: 'unit', unit: 'kilometer'",
            "1,234.5 كم|\u{200e}-1,234.5 كم",
        ),
    ];
    for (locale, system, options, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            format!(
                "[1234.5, -1234.5].map(v => new Intl.NumberFormat('{locale}',\
                 {{ numberingSystem: '{system}', {options} }}).format(v)).join('|')"
            ),
            crate::JsString::from(expected),
        )]);
    }
}

// Only the digits and separators: the marks of direction around a symbol and a sign are not in the same
// order as in ICU for every style.
#[cfg(feature = "intl_bundled")]
#[test]
fn nf_numbering_system_digits_of_every_style() {
    let cases = [
        ("style: 'percent'", "123,450"),
        ("style: 'currency', currency: 'EUR'", "1,234.50"),
        (
            "style: 'currency', currency: 'EUR', currencyDisplay: 'code'",
            "1,234.50",
        ),
        (
            "style: 'currency', currency: 'EUR', currencyDisplay: 'name'",
            "1,234.50",
        ),
        (
            "style: 'currency', currency: 'EUR', notation: 'compact'",
            "1.2",
        ),
        ("style: 'unit', unit: 'kilometer'", "1,234.5"),
        (
            "style: 'unit', unit: 'kilometer', unitDisplay: 'long'",
            "1,234.5",
        ),
        ("style: 'unit', unit: 'kilometer-per-hour'", "1,234.5"),
        // Not in the data, so it is put together from two units.
        ("style: 'unit', unit: 'liter-per-second'", "1,234.5"),
        ("notation: 'compact', compactDisplay: 'long'", "1.2"),
    ];
    for (options, expected) in cases {
        run_test_actions([
            TestAction::run(format!(
                "const nf = new Intl.NumberFormat('ar-EG', {{ numberingSystem: 'latn', {options} }});\
                 const digits = v => nf.format(v).replace(/[^\\d.,\u{660}-\u{669}\u{66b}\u{66c}]/g, '');"
            )),
            TestAction::assert_eq("digits(1234.5)", crate::JsString::from(expected)),
            TestAction::assert_eq("digits(-1234.5)", crate::JsString::from(expected)),
            // The number in the text was found, so that it has its parts.
            TestAction::assert("nf.formatToParts(-1234.5).some(p => p.type === 'integer')"),
            TestAction::assert("nf.formatToParts(-1234.5).some(p => p.type === 'minusSign')"),
            TestAction::assert_eq(
                "[NaN, Infinity, -Infinity].map(digits).join('|')",
                crate::JsString::from("||"),
            ),
        ]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn nf_numbering_system_nan_and_infinity() {
    let cases = [
        ("ar-EG", "latn", "", "ليس\u{a0}رقمًا|∞|\u{200e}-∞"),
        (
            "ar-EG",
            "latn",
            "notation: 'compact'",
            "ليس\u{a0}رقمًا|∞|\u{200e}-∞",
        ),
        (
            "ar-EG",
            "latn",
            "style: 'unit', unit: 'kilometer'",
            "ليس\u{a0}رقمًا كم|∞ كم|\u{200e}-∞ كم",
        ),
        // The digits of `hanidec` are letters to Unicode.
        ("en-US", "hanidec", "notation: 'compact'", "NaN|∞|-∞"),
        ("en-US", "hanidec", "style: 'percent'", "NaN%|∞%|-∞%"),
    ];
    for (locale, system, options, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            format!(
                "[NaN, Infinity, -Infinity].map(v => new Intl.NumberFormat('{locale}',\
                 {{ numberingSystem: '{system}', {options} }}).format(v)).join('|')"
            ),
            crate::JsString::from(expected),
        )]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn nf_numbering_system_parts_and_resolved_options() {
    let cases = [
        (
            "new Intl.NumberFormat('en-US', { numberingSystem: 'hanidec', notation: 'compact' })\
             .formatToParts(-1234.5).map(p => p.type + ':' + p.value).join('|')",
            "minusSign:-|integer:一|decimal:.|fraction:二|compact:K",
        ),
        (
            "(1234.5).toLocaleString('ar-EG', { numberingSystem: 'latn' })",
            "1,234.5",
        ),
        // The option is not part of the locale; the extension is, unless the option differs.
        (
            "['ar-EG', 'ar-EG-u-nu-latn', 'ar-EG-u-nu-arab'].map(l => {\
                const o = new Intl.NumberFormat(l, { numberingSystem: 'latn' }).resolvedOptions();\
                return o.locale + ' ' + o.numberingSystem; }).join('|')",
            "ar-EG latn|ar-EG-u-nu-latn latn|ar-EG latn",
        ),
        // A system without digits of its own is not used.
        (
            "new Intl.NumberFormat('ar-EG', { numberingSystem: 'roman' }).format(5)",
            "٥",
        ),
    ];
    for (script, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            script,
            crate::JsString::from(expected),
        )]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn nf_percent_sign_of_arabic_digits() {
    for (locale, system, expected) in [
        (
            "ar-EG",
            "undefined",
            "integer:٢٥ percentSign:٪ literal:\u{61c}",
        ),
        (
            "ar-EG",
            "'latn'",
            "integer:25 literal:\u{200e} percentSign:% literal:\u{200e}",
        ),
        ("fa-IR", "undefined", "integer:۲۵ percentSign:٪"),
        ("fa-IR", "'arab'", "integer:٢٥ percentSign:٪"),
        ("ur-IN", "undefined", "integer:۲۵ percentSign:%"),
        ("bn-BD", "undefined", "integer:২৫ percentSign:%"),
        ("en-US", "undefined", "integer:25 percentSign:%"),
    ] {
        run_test_actions([TestAction::assert_eq(
            format!(
                "new Intl.NumberFormat('{locale}', {{ style: 'percent', numberingSystem: {system} }})\
                 .formatToParts(0.25).map(part => part.type + ':' + part.value).join(' ')"
            ),
            crate::JsString::from(expected),
        )]);
    }
}

#[cfg(feature = "intl_bundled")]
#[test]
fn nf_every_numbering_system_of_the_list() {
    let cases = [
        // Every formatter takes every system of the list.
        (
            "['NumberFormat', 'DateTimeFormat', 'RelativeTimeFormat', 'DurationFormat'].flatMap(name =>\
             Intl.supportedValuesOf('numberingSystem').filter(numberingSystem =>\
             new Intl[name]('en', { numberingSystem }).resolvedOptions().numberingSystem\
             !== numberingSystem).map(system => name + ' ' + system)).join()",
            "",
        ),
        // Digits that no locale of the data uses, one set beyond the first plane.
        (
            "['fullwide', 'limb', 'mathbold'].map(numberingSystem =>\
             new Intl.NumberFormat('en', { numberingSystem }).format(1029)).join(' ')",
            "\u{ff11},\u{ff10}\u{ff12}\u{ff19} \u{1947},\u{1946}\u{1948}\u{194f} \
             \u{1d7cf},\u{1d7ce}\u{1d7d0}\u{1d7d7}",
        ),
        // A well-formed name of no system is as if none was given.
        (
            "['NumberFormat', 'DateTimeFormat', 'RelativeTimeFormat', 'DurationFormat'].map(name =>\
             new Intl[name]('en', { numberingSystem: '1234abcd-abc123' }).resolvedOptions()\
             .numberingSystem).join()",
            "latn,latn,latn,latn",
        ),
    ];
    for (script, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            script,
            crate::JsString::from(expected),
        )]);
    }
}
