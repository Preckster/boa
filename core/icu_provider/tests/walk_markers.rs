//! Reads every marker for every locale of every bundled data file, with the ICU4X crates that Boa is built with.
//!
//! The files in `data/` are made by `tools/gen-icu4x-data`, and the tool and the crates that read the data must be on
//! the same ICU4X line: the serialized form of a marker can change between 2.x releases (it did for
//! `DatetimePatternsTimeV1` between 2.1 and 2.3, and every format with a time failed for `zh-Hant`, `zh-TW` and
//! `zh-HK`, and for the other locales that have an hour pattern of their own). A request for one locale works on a
//! file that has other locales in a form the reader cannot read, so a test that formats one date does not find it.
//! This test deserializes each entry: it asks the blob for the identifiers of a marker (`iter_ids_for_marker`) and
//! loads and deserializes each of them, with the data struct of the marker.
//!
//! The markers are listed by type, because only the type knows its data struct. For the services of an ICU4X crate
//! the list is compared with the crate's own `MARKERS`, so a marker that a newer crate adds fails the test until it
//! is listed here. The `icu_experimental` files hold the markers that `tools/gen-icu4x-data` lists for them.

#![allow(
    unused_crate_dependencies,
    clippy::print_stdout,
    clippy::too_many_lines,
    missing_docs
)]

use std::collections::BTreeMap;

use icu_provider::prelude::*;
use icu_provider_blob::BlobDataProvider;

/// What was read for one service.
#[derive(Default)]
struct Walk {
    /// `(marker, identifier)` pairs that were read.
    loaded: usize,
    /// The markers that were walked.
    markers: Vec<DataMarkerInfo>,
    /// Markers that have no entry at all in the file, and the entries that could not be read.
    problems: BTreeMap<String, Vec<String>>,
}

/// Loads every entry of `$marker` from `$blob` with the deserializer of the marker's data struct.
macro_rules! walk_marker {
    ($walk:ident, $blob:ident, $de:ident, $marker:path) => {{
        let info = <$marker as DataMarker>::INFO;
        $walk.markers.push(info);
        let name = info.id.name().to_string();
        match $blob.iter_ids_for_marker(info) {
            Err(error) => $walk
                .problems
                .entry(name)
                .or_default()
                .push(format!("no identifiers: {error}")),
            Ok(ids) if ids.is_empty() => $walk
                .problems
                .entry(name)
                .or_default()
                .push("no entry in the file".to_string()),
            Ok(ids) => {
                for id in ids {
                    let request = DataRequest {
                        id: id.as_borrowed(),
                        ..Default::default()
                    };
                    match DataProvider::<$marker>::load(&$de, request) {
                        Ok(_) => $walk.loaded += 1,
                        Err(error) => {
                            $walk
                                .problems
                                .entry(name.clone())
                                .or_default()
                                .push(format!(
                                    "{}/{}: {error}",
                                    id.locale,
                                    id.marker_attributes.as_str()
                                ))
                        }
                    }
                }
            }
        }
    }};
}

macro_rules! walk_service {
    ($file:literal, [$($marker:path),+ $(,)?]) => {{
        let blob = BlobDataProvider::try_new_from_static_blob(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/data/",
            $file,
            ".postcard"
        )))
        .expect(concat!($file, " is a blob"));
        let de = blob.as_deserializing();
        let mut walk = Walk::default();
        $( walk_marker!(walk, blob, de, $marker); )+
        walk
    }};
}

/// The names of the markers of `a` that are not in `b`.
fn missing_from(a: &[DataMarkerInfo], b: &[DataMarkerInfo]) -> Vec<String> {
    a.iter()
        .filter(|marker| !b.iter().any(|other| other.id == marker.id))
        .map(|marker| marker.id.name().to_string())
        .collect()
}

/// Checks one service: every marker was read for every locale, and (when `crate_markers` is given) the list is the
/// whole of the markers of the ICU4X crate.
fn check(
    service: &str,
    walk: &Walk,
    crate_markers: Option<&[DataMarkerInfo]>,
    report: &mut String,
) {
    use std::fmt::Write;
    if let Some(crate_markers) = crate_markers {
        for name in missing_from(crate_markers, &walk.markers) {
            writeln!(
                report,
                "{service}: the crate has the marker {name}, the test does not list it"
            )
            .unwrap();
        }
        for name in missing_from(&walk.markers, crate_markers) {
            writeln!(
                report,
                "{service}: the test lists {name}, the crate does not have it"
            )
            .unwrap();
        }
    }
    for (marker, problems) in &walk.problems {
        writeln!(
            report,
            "{service}: {marker}: {} problem(s), the first ones:",
            problems.len()
        )
        .unwrap();
        for problem in problems
            .iter()
            .take(if std::env::var_os("WALK_VERBOSE").is_some() {
                usize::MAX
            } else {
                5
            })
        {
            writeln!(report, "    {problem}").unwrap();
        }
    }
    println!(
        "{service}: {} markers, {} entries read, {} with a problem",
        walk.markers.len(),
        walk.loaded,
        walk.problems.values().map(Vec::len).sum::<usize>()
    );
}

#[test]
fn every_marker_of_every_locale_can_be_read() {
    let mut report = String::new();

    let walk = walk_service!(
        "icu_casemap",
        [
            icu_casemap::provider::CaseMapUnfoldV1,
            icu_casemap::provider::CaseMapV1
        ]
    );
    check(
        "icu_casemap",
        &walk,
        Some(icu_casemap::provider::MARKERS),
        &mut report,
    );

    let walk = walk_service!(
        "icu_collator",
        [
            icu_collator::provider::CollationRootV1,
            icu_collator::provider::CollationTailoringV1,
            icu_collator::provider::CollationDiacriticsV1,
            icu_collator::provider::CollationJamoV1,
            icu_collator::provider::CollationMetadataV1,
            icu_collator::provider::CollationReorderingV1,
            icu_collator::provider::CollationSpecialPrimariesV1,
        ]
    );
    check(
        "icu_collator",
        &walk,
        Some(icu_collator::provider::MARKERS),
        &mut report,
    );

    let walk = walk_service!(
        "icu_datetime",
        [
            icu_datetime::provider::time_zones::TimezoneNamesLocationsOverrideV1,
            icu_datetime::provider::time_zones::TimezoneNamesLocationsRootV1,
            icu_datetime::provider::time_zones::TimezoneNamesCitiesOverrideV1,
            icu_datetime::provider::time_zones::TimezoneNamesCitiesRootV1,
            icu_datetime::provider::time_zones::TimezoneNamesGenericLongV1,
            icu_datetime::provider::time_zones::TimezoneNamesStandardLongV1,
            icu_datetime::provider::time_zones::TimezoneNamesGenericShortV1,
            icu_datetime::provider::time_zones::TimezoneNamesSpecificLongV1,
            icu_datetime::provider::time_zones::TimezoneNamesSpecificShortV1,
            icu_datetime::provider::time_zones::TimezoneNamesEssentialsV1,
            icu_datetime::provider::neo::DatetimeNamesWeekdayV1,
            icu_datetime::provider::neo::DatetimeNamesDayperiodV1,
            icu_datetime::provider::neo::DatetimePatternsGlueV1,
            icu_datetime::provider::DatetimePatternsTimeV1,
            icu_datetime::provider::neo::DatetimeNamesYearBuddhistV1,
            icu_datetime::provider::neo::DatetimeNamesYearChineseV1,
            icu_datetime::provider::neo::DatetimeNamesYearCopticV1,
            icu_datetime::provider::neo::DatetimeNamesYearDangiV1,
            icu_datetime::provider::neo::DatetimeNamesYearEthiopianV1,
            icu_datetime::provider::neo::DatetimeNamesYearGregorianV1,
            icu_datetime::provider::neo::DatetimeNamesYearHebrewV1,
            icu_datetime::provider::neo::DatetimeNamesYearIndianV1,
            icu_datetime::provider::neo::DatetimeNamesYearHijriV1,
            icu_datetime::provider::neo::DatetimeNamesYearJapaneseV1,
            icu_datetime::provider::neo::DatetimeNamesYearJapanextV1,
            icu_datetime::provider::neo::DatetimeNamesYearPersianV1,
            icu_datetime::provider::neo::DatetimeNamesYearRocV1,
            icu_datetime::provider::neo::DatetimeNamesMonthBuddhistV1,
            icu_datetime::provider::neo::DatetimeNamesMonthChineseV1,
            icu_datetime::provider::neo::DatetimeNamesMonthCopticV1,
            icu_datetime::provider::neo::DatetimeNamesMonthDangiV1,
            icu_datetime::provider::neo::DatetimeNamesMonthEthiopianV1,
            icu_datetime::provider::neo::DatetimeNamesMonthGregorianV1,
            icu_datetime::provider::neo::DatetimeNamesMonthHebrewV1,
            icu_datetime::provider::neo::DatetimeNamesMonthIndianV1,
            icu_datetime::provider::neo::DatetimeNamesMonthHijriV1,
            icu_datetime::provider::neo::DatetimeNamesMonthJapaneseV1,
            icu_datetime::provider::neo::DatetimeNamesMonthJapanextV1,
            icu_datetime::provider::neo::DatetimeNamesMonthPersianV1,
            icu_datetime::provider::neo::DatetimeNamesMonthRocV1,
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
    check(
        "icu_datetime",
        &walk,
        Some(icu_datetime::provider::MARKERS),
        &mut report,
    );

    let walk = walk_service!(
        "icu_time",
        [
            icu_time::provider::iana::TimezoneIdentifiersIanaExtendedV1,
            icu_time::provider::iana::TimezoneIdentifiersIanaCoreV1,
            icu_time::provider::windows::TimezoneIdentifiersWindowsV1,
            icu_time::provider::TimezonePeriodsV1,
        ]
    );
    check(
        "icu_time",
        &walk,
        Some(icu_time::provider::MARKERS),
        &mut report,
    );

    let walk = walk_service!(
        "icu_decimal",
        [
            icu_decimal::provider::DecimalSymbolsV1,
            icu_decimal::provider::DecimalDigitsV1
        ]
    );
    check(
        "icu_decimal",
        &walk,
        Some(icu_decimal::provider::MARKERS),
        &mut report,
    );

    let walk = walk_service!(
        "icu_list",
        [
            icu_list::provider::ListAndV1,
            icu_list::provider::ListOrV1,
            icu_list::provider::ListUnitV1
        ]
    );
    check(
        "icu_list",
        &walk,
        Some(icu_list::provider::MARKERS),
        &mut report,
    );

    let walk = walk_service!(
        "icu_locale",
        [
            icu_locale::provider::LocaleAliasesV1,
            icu_locale::provider::LocaleExemplarCharactersAuxiliaryV1,
            icu_locale::provider::LocaleExemplarCharactersIndexV1,
            icu_locale::provider::LocaleExemplarCharactersMainV1,
            icu_locale::provider::LocaleExemplarCharactersNumbersV1,
            icu_locale::provider::LocaleExemplarCharactersPunctuationV1,
            icu_locale::provider::LocaleLikelySubtagsExtendedV1,
            icu_locale::provider::LocaleLikelySubtagsLanguageV1,
            icu_locale::provider::LocaleLikelySubtagsScriptRegionV1,
            icu_locale::provider::LocaleParentsV1,
            icu_locale::provider::LocaleScriptDirectionV1,
        ]
    );
    check(
        "icu_locale",
        &walk,
        Some(icu_locale::provider::MARKERS),
        &mut report,
    );

    let walk = walk_service!(
        "icu_normalizer",
        [
            icu_normalizer::provider::NormalizerNfcV1,
            icu_normalizer::provider::NormalizerNfdDataV1,
            icu_normalizer::provider::NormalizerNfdTablesV1,
            icu_normalizer::provider::NormalizerNfkdDataV1,
            icu_normalizer::provider::NormalizerNfkdTablesV1,
            icu_normalizer::provider::NormalizerNfdSupplementV1,
            icu_normalizer::provider::NormalizerUts46DataV1,
        ]
    );
    check(
        "icu_normalizer",
        &walk,
        Some(icu_normalizer::provider::MARKERS),
        &mut report,
    );

    let walk = walk_service!(
        "icu_plurals",
        [
            icu_plurals::provider::PluralsCardinalV1,
            icu_plurals::provider::PluralsOrdinalV1,
            icu_plurals::provider::PluralsRangesV1,
        ]
    );
    check(
        "icu_plurals",
        &walk,
        Some(icu_plurals::provider::MARKERS),
        &mut report,
    );

    let walk = walk_service!(
        "icu_segmenter",
        [
            icu_segmenter::provider::SegmenterBreakGraphemeClusterV1,
            icu_segmenter::provider::SegmenterBreakLineV1,
            icu_segmenter::provider::SegmenterBreakSentenceOverrideV1,
            icu_segmenter::provider::SegmenterBreakSentenceV1,
            icu_segmenter::provider::SegmenterBreakWordOverrideV1,
            icu_segmenter::provider::SegmenterBreakWordV1,
            icu_segmenter::provider::SegmenterDictionaryAutoV1,
            icu_segmenter::provider::SegmenterDictionaryExtendedV1,
            icu_segmenter::provider::SegmenterLstmAutoV1,
        ]
    );
    check(
        "icu_segmenter",
        &walk,
        Some(icu_segmenter::provider::MARKERS),
        &mut report,
    );

    let walk = walk_service!(
        "icu_locale_fallback",
        [
            icu_locale_fallback::provider::LocaleLikelySubtagsLanguageV1,
            icu_locale_fallback::provider::LocaleParentsV1,
        ]
    );
    check(
        "icu_locale_fallback",
        &walk,
        Some(icu_locale_fallback::provider::MARKERS),
        &mut report,
    );

    let walk = walk_service!(
        "icu_calendar",
        [
            icu_calendar::provider::CalendarJapaneseModernV1,
            icu_calendar::provider::CalendarJapaneseExtendedV1,
            icu_calendar::provider::CalendarWeekV1,
        ]
    );
    check(
        "icu_calendar",
        &walk,
        Some(icu_calendar::provider::MARKERS),
        &mut report,
    );

    // The files of `icu_experimental`: the markers that `tools/gen-icu4x-data` makes for them.
    let walk = walk_service!(
        "icu_experimental_compactdecimal",
        [
            icu_experimental::compactdecimal::provider::LongCompactDecimalFormatDataV1,
            icu_experimental::compactdecimal::provider::ShortCompactDecimalFormatDataV1,
        ]
    );
    check("icu_experimental_compactdecimal", &walk, None, &mut report);

    let walk = walk_service!(
        "icu_experimental_dimension",
        [
            icu_experimental::dimension::provider::percent::PercentEssentialsV1,
            icu_experimental::dimension::provider::currency::essentials::CurrencyEssentialsV1,
        ]
    );
    check("icu_experimental_dimension", &walk, None, &mut report);

    let walk = walk_service!(
        "icu_experimental_units",
        [icu_experimental::dimension::provider::units::display_names::UnitsDisplayNamesV1]
    );
    check("icu_experimental_units", &walk, None, &mut report);

    let walk = walk_service!(
        "icu_experimental_relativetime",
        [
            icu_experimental::relativetime::provider::LongSecondRelativeV1,
            icu_experimental::relativetime::provider::ShortSecondRelativeV1,
            icu_experimental::relativetime::provider::NarrowSecondRelativeV1,
            icu_experimental::relativetime::provider::LongMinuteRelativeV1,
            icu_experimental::relativetime::provider::ShortMinuteRelativeV1,
            icu_experimental::relativetime::provider::NarrowMinuteRelativeV1,
            icu_experimental::relativetime::provider::LongHourRelativeV1,
            icu_experimental::relativetime::provider::ShortHourRelativeV1,
            icu_experimental::relativetime::provider::NarrowHourRelativeV1,
            icu_experimental::relativetime::provider::LongDayRelativeV1,
            icu_experimental::relativetime::provider::ShortDayRelativeV1,
            icu_experimental::relativetime::provider::NarrowDayRelativeV1,
            icu_experimental::relativetime::provider::LongWeekRelativeV1,
            icu_experimental::relativetime::provider::ShortWeekRelativeV1,
            icu_experimental::relativetime::provider::NarrowWeekRelativeV1,
            icu_experimental::relativetime::provider::LongMonthRelativeV1,
            icu_experimental::relativetime::provider::ShortMonthRelativeV1,
            icu_experimental::relativetime::provider::NarrowMonthRelativeV1,
            icu_experimental::relativetime::provider::LongQuarterRelativeV1,
            icu_experimental::relativetime::provider::ShortQuarterRelativeV1,
            icu_experimental::relativetime::provider::NarrowQuarterRelativeV1,
            icu_experimental::relativetime::provider::LongYearRelativeV1,
            icu_experimental::relativetime::provider::ShortYearRelativeV1,
            icu_experimental::relativetime::provider::NarrowYearRelativeV1,
        ]
    );
    check("icu_experimental_relativetime", &walk, None, &mut report);

    assert!(report.is_empty(), "markers that cannot be read:\n{report}");
}
