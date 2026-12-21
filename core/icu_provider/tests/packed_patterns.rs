//! What the bundled patterns of the date and time formats must hold so that ICU4X 2.1 formats them, and what they must
//! not say (ticket #525, review of the first round).
//!
//! `walk_markers.rs` reads every entry. An entry that reads can still be one that the formatter cannot use, or one with
//! the wrong text:
//!
//! - ICU4X 2.1 has no field for `B`, the flexible day period of CLDR 48 (`Bh:mm` of `zh-Hant`): the data tool keeps the
//!   letter as a literal, and `{ weekday: 'long', hour: 'numeric', minute: 'numeric' }` was `星期日B3:23`.
//! - A formatter loads the names for the fields of a pattern (the names of AM and PM, for example) from the pattern with
//!   seconds of the entry, and then formats with the pattern of the time precision that it is given. An entry whose
//!   hour-only pattern has the field `a` where the pattern with seconds has none (the data of 251 locales had `E h a`
//!   next to `E HH:mm:ss`) failed on `NamesNotLoaded`, a panic of a debug build.
//! - The widths of the hour, minute and second of a "long" pattern are the ones of the "medium" pattern (ICU4X had
//!   `EEEE h:m a`, which gave `Sunday 3:5 PM`).
//!
//! The four locales that the data had before `tools/gen-icu4x-data` was run with the tool of ICU4X 2.1 are still in it.

#![allow(
    unused_crate_dependencies,
    clippy::print_stdout,
    clippy::too_many_lines,
    missing_docs
)]

use icu_datetime::provider::fields::{FieldLength, FieldSymbol};
use icu_datetime::provider::pattern::PatternItem;
use icu_datetime::provider::pattern::runtime::Pattern;
use icu_datetime::provider::{LengthPluralElements, PackedPatterns};
use icu_provider::prelude::*;
use icu_provider_blob::BlobDataProvider;

/// The names that a field needs: the widths one to three (`E`, `EE`, `EEE`) are the abbreviated names, four the wide
/// ones, five the narrow ones and six the short ones. (The fields that have no names do not look at it.)
fn name_width(length: FieldLength) -> String {
    match format!("{length:?}").as_str() {
        "One" | "Two" | "Three" => "abbreviated".to_string(),
        "Four" => "wide".to_string(),
        "Five" => "narrow".to_string(),
        other => other.to_string(),
    }
}

/// The fields of the pattern that need names or other data from the formatter, with their width: all but the numbers
/// that are written without any (the hour, the minute and the second).
fn named_fields(pattern: &Pattern<'_>) -> Vec<(String, String)> {
    pattern
        .items
        .iter()
        .filter_map(|item| match item {
            PatternItem::Field(field) => match field.symbol {
                FieldSymbol::Hour(_) | FieldSymbol::Minute | FieldSymbol::Second(_) => None,
                symbol => Some((format!("{symbol:?}"), name_width(field.length))),
            },
            PatternItem::Literal(_) => None,
        })
        .collect()
}

/// Whether the pattern has a literal `B`.
fn has_literal_b(pattern: &Pattern<'_>) -> bool {
    pattern
        .items
        .iter()
        .any(|item| matches!(item, PatternItem::Literal('B')))
}

/// The three patterns of one variant, by length.
fn lengths<'a>(elements: &LengthPluralElements<Pattern<'a>>) -> [(&'static str, Pattern<'a>); 3] {
    [
        ("long", elements.long.other().clone()),
        ("medium", elements.medium.other().clone()),
        ("short", elements.short.other().clone()),
    ]
}

/// The problems of one entry; `precision_variants` is whether its variants are the time precisions (hour, minutes,
/// seconds): the time patterns and the weekday-and-time patterns (`ej`) of the date markers.
fn problems_of(packed: &PackedPatterns<'_>, precision_variants: bool) -> Vec<String> {
    let builder = packed.to_builder();
    let mut problems = Vec::new();
    let variants = [
        ("standard", Some(&builder.standard)),
        ("variant0", builder.variant0.as_ref()),
        ("variant1", builder.variant1.as_ref()),
    ];
    for (name, elements) in variants {
        for (length, pattern) in elements.map(lengths).into_iter().flatten() {
            if has_literal_b(&pattern) {
                problems.push(format!("{name} {length}: a literal B"));
            }
        }
    }
    // The formatter loads names for the pattern with seconds: every field of the others must be in it. (Only for the
    // entries whose variants are the precisions of a time: the variants of the other date patterns are year styles.)
    if let Some(seconds) = builder.variant1.as_ref().filter(|_| precision_variants) {
        let seconds = lengths(seconds);
        for (name, elements) in &variants[..2] {
            for ((length, pattern), (_, with_seconds)) in elements
                .map(lengths)
                .into_iter()
                .flatten()
                .zip(seconds.iter())
            {
                let loaded = named_fields(with_seconds);
                for field in named_fields(&pattern) {
                    if !loaded.contains(&field) {
                        problems.push(format!(
                            "{name} {length}: the field {field:?} is not in the pattern with seconds, whose fields are loaded"
                        ));
                    }
                }
            }
        }
    }
    // The widths of the time fields of the long pattern are the medium's (when the two differ only in the widths).
    for (name, elements) in variants {
        let Some(elements) = elements else { continue };
        let long: Vec<PatternItem> = elements.long.other().items.iter().collect();
        let medium: Vec<PatternItem> = elements.medium.other().items.iter().collect();
        let same_shape = long.len() == medium.len()
            && long
                .iter()
                .zip(&medium)
                .all(|(long, medium)| match (long, medium) {
                    (PatternItem::Literal(long), PatternItem::Literal(medium)) => long == medium,
                    (PatternItem::Field(long), PatternItem::Field(medium)) => {
                        long.symbol == medium.symbol
                    }
                    _ => false,
                });
        if !same_shape {
            continue;
        }
        for (long, medium) in long.iter().zip(&medium) {
            if let (PatternItem::Field(long), PatternItem::Field(medium)) = (long, medium)
                && matches!(
                    long.symbol,
                    FieldSymbol::Hour(_) | FieldSymbol::Minute | FieldSymbol::Second(_)
                )
                && long.length != medium.length
            {
                problems.push(format!(
                    "{name}: {:?} has the width {:?} in the long pattern, {:?} in the medium one",
                    long.symbol, long.length, medium.length
                ));
            }
        }
    }
    problems
}

macro_rules! walk_patterns {
    ($blob:ident, $de:ident, $problems:ident, $entries:ident, $precision:expr, [$($marker:ty),+ $(,)?]) => {
        $(
            for id in $blob
                .iter_ids_for_marker(<$marker as DataMarker>::INFO)
                .expect("the marker has identifiers")
            {
                let request = DataRequest {
                    id: id.as_borrowed(),
                    ..Default::default()
                };
                let payload = DataProvider::<$marker>::load(&$de, request)
                    .unwrap_or_else(|error| panic!("{} {}: {error}", stringify!($marker), id.locale))
                    .payload;
                $entries += 1;
                for problem in problems_of(payload.get(), $precision(id.marker_attributes.as_str())) {
                    $problems.push(format!(
                        "{} {}/{}: {problem}",
                        stringify!($marker),
                        id.locale,
                        id.marker_attributes.as_str()
                    ));
                }
            }
        )+
    };
}

fn datetime_blob() -> BlobDataProvider {
    BlobDataProvider::try_new_from_static_blob(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/data/icu_datetime.postcard"
    )))
    .expect("icu_datetime is a blob")
}

#[test]
fn the_patterns_of_an_entry_agree() {
    let blob = datetime_blob();
    let de = blob.as_deserializing();
    let mut problems: Vec<String> = Vec::new();
    let mut entries = 0usize;
    walk_patterns!(
        blob,
        de,
        problems,
        entries,
        |_attributes: &str| true,
        [icu_datetime::provider::DatetimePatternsTimeV1]
    );
    walk_patterns!(
        blob,
        de,
        problems,
        entries,
        |attributes: &str| attributes == "ej",
        [
            icu_datetime::provider::DatetimePatternsDateBuddhistV1,
            icu_datetime::provider::DatetimePatternsDateChineseV1,
            icu_datetime::provider::DatetimePatternsDateCopticV1,
            icu_datetime::provider::DatetimePatternsDateDangiV1,
            icu_datetime::provider::DatetimePatternsDateEthiopianV1,
            icu_datetime::provider::DatetimePatternsDateGregorianV1,
            icu_datetime::provider::DatetimePatternsDateHebrewV1,
            icu_datetime::provider::DatetimePatternsDateIndianV1,
            icu_datetime::provider::DatetimePatternsDateHijriV1,
            icu_datetime::provider::DatetimePatternsDateJapaneseV1,
            icu_datetime::provider::DatetimePatternsDateJapanextV1,
            icu_datetime::provider::DatetimePatternsDatePersianV1,
            icu_datetime::provider::DatetimePatternsDateRocV1,
        ]
    );
    println!("{entries} entries of patterns, {} problems", problems.len());
    for problem in problems.iter().take(30) {
        println!("{problem}");
    }
    assert!(
        problems.is_empty(),
        "{} problem(s) in the patterns, the first ones:\n{}",
        problems.len(),
        problems
            .iter()
            .take(12)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// The locales that the data of the tool of ICU4X 2.3 had and the modern list of the 2.1 tool does not: they have
/// formats of their own (`zh-Hans-HK` writes `20/12/2020`, its parent `zh-Hans` `2020/12/20`).
#[test]
fn the_four_locales_of_the_first_data_are_in_it() {
    let blob = datetime_blob();
    for locale in ["sr-Cyrl-ME", "yue-Hant-CN", "zh-Hans-HK", "zh-Hans-MO"] {
        let ids = blob
            .iter_ids_for_marker(icu_datetime::provider::DatetimePatternsTimeV1::INFO)
            .expect("the marker has identifiers");
        assert!(
            ids.iter().any(|id| id.locale.to_string() == locale),
            "{locale} has no time patterns in the data"
        );
        let ids = blob
            .iter_ids_for_marker(icu_datetime::provider::DatetimePatternsDateGregorianV1::INFO)
            .expect("the marker has identifiers");
        assert!(
            ids.iter().any(|id| id.locale.to_string() == locale),
            "{locale} has no date patterns in the data"
        );
    }
}
