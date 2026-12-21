use crate::builtins::intl::number_format::RoundingIncrement;
use crate::{TestAction, run_test_actions};
use fixed_decimal::RoundingIncrement::*;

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
        // The place of the sign is the one of the negative pattern of the locale.
        (
            "nl-NL",
            "{ style: 'currency', currency: 'EUR' }",
            -1234.567,
            "€\u{a0}-1.234,57",
        ),
        (
            "nl-NL",
            "{ style: 'currency', currency: 'EUR', currencyDisplay: 'code', signDisplay: 'always' }",
            1234.567,
            "EUR\u{a0}+1.234,57",
        ),
        (
            "de-CH",
            "{ style: 'currency', currency: 'EUR' }",
            -1234.567,
            "EUR-1'234.57",
        ),
        (
            "es-CL",
            "{ style: 'currency', currency: 'CLP' }",
            -1234.567,
            "$-1.235",
        ),
        (
            "he-IL",
            "{ style: 'currency', currency: 'ILS' }",
            -1234.567,
            "\u{200f}\u{200e}-1,234.57\u{a0}\u{200f}₪",
        ),
        (
            "de-DE",
            "{ style: 'currency', currency: 'EUR' }",
            -1234.567,
            "-1.234,57\u{a0}€",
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
            "new Intl.NumberFormat('nl-NL', { style: 'currency', currency: 'EUR' }).formatToParts(-1234.5)",
            "currency:€|literal:\u{a0}|minusSign:-|integer:1|group:.|integer:234|decimal:,|fraction:50",
        ),
        (
            "new Intl.NumberFormat('he-IL', { style: 'currency', currency: 'ILS' }).formatToParts(-1.5)",
            "literal:\u{200f}\u{200e}|minusSign:-|integer:1|decimal:.|fraction:50|literal:\u{a0}\u{200f}|currency:₪",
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
