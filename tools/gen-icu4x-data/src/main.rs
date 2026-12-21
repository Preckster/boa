#![allow(missing_docs, rustdoc::missing_crate_level_docs)]

use std::path::Path;
use std::{error::Error, fs::File};

use icu_datetime::provider::fields::{DayPeriod, Field, FieldLength, FieldSymbol, Hour};
use icu_datetime::provider::neo::{DatetimePatternsGlueV1, GluePattern};
use icu_datetime::provider::pattern::reference::GenericPattern as ReferenceGenericPattern;
use icu_datetime::provider::pattern::runtime::GenericPattern;
use icu_datetime::provider::pattern::runtime::Pattern;
use icu_datetime::provider::pattern::{GenericPatternItem, PatternItem};
use icu_datetime::provider::{
    DatetimePatternsDateBuddhistV1, DatetimePatternsDateChineseV1, DatetimePatternsDateCopticV1,
    DatetimePatternsDateDangiV1, DatetimePatternsDateEthiopianV1, DatetimePatternsDateGregorianV1,
    DatetimePatternsDateHebrewV1, DatetimePatternsDateHijriV1, DatetimePatternsDateIndianV1,
    DatetimePatternsDateJapaneseV1, DatetimePatternsDateJapanextV1, DatetimePatternsDatePersianV1,
    DatetimePatternsDateRocV1, DatetimePatternsTimeV1, PackedPatterns, PackedPatternsBuilder,
};
use icu_provider::dynutil::UpcastDataPayload;
use icu_provider::export::{DataExporter, ExportMarker, ExporterCloseMetadata, FlushMetadata};
use icu_provider::prelude::{
    DataError, DataIdentifierBorrowed, DataMarker, DataMarkerInfo, DataPayload,
};
use icu_provider_export::blob_exporter::BlobExporter;
use icu_provider_export::prelude::*;
use icu_provider_source::{CoverageLevel, SourceDataProvider};

/// Path to the directory where the exported data lives.
const EXPORT_PATH: &str = "core/icu_provider/data";

/// The CLDR release (cldr-json) that the data is made from.
const CLDR_TAG: &str = "48.2.1";

/// The release of the time zone database that the data is made from.
const TZDB_TAG: &str = "2026c";

/// Rewrites the patterns of the date and time formats where ICU4X 2.1 with the data of CLDR 48 gives another text than
/// SpiderMonkey does (and V8, in the first case), or where the patterns of one entry disagree with each other so that
/// the formatter cannot format them (the second case). All of this is in the packed patterns, which hold the time
/// patterns (`DatetimePatternsTimeV1`) and the date patterns (`DatetimePatternsDate*V1`, which also hold the patterns
/// of a weekday with a time, the skeleton `ej`):
///
/// 1. The patterns that have the field `B` (the flexible day period of CLDR 48, `Bh:mm` for `zh-Hant`) become the
///    field `a` (AM and PM). ICU4X 2.1 has no field for `B`: its data tool keeps the letter as a literal (`B3:23`, and
///    a `RangeError` in the files that ICU4X 2.3 made, which have a field for it that 2.1 cannot read). SpiderMonkey
///    and V8 give `上午3:23` for `zh-TW` where the pattern of CLDR is `Bh:mm`: ICU does not use a pattern with `B` for
///    a skeleton that has no `B`, and its pattern for `hm` is the one with `a`.
/// 2. The pattern that joins a date and a time (`{1} {0}`) has a thin space (U+2009) in CLDR 48 for `zh-Hant` and
///    `yue`, where SpiderMonkey, with the older CLDR of its ICU, has an ordinary space (V8 has the thin one).
/// 3. The hour-only pattern of a weekday and an hour (`ej`, the "standard" variant of the entry) has `h` and `a` for
///    every locale, also for the locales whose other patterns of the entry are 24 hour ones (`en-GB`, `de`, `fr`,
///    `ja`, `zh`, ...: 253 of the 422 locales). ICU4X loads the names that a formatter needs (here the names of AM and PM) from
///    the patterns with seconds, which have no `a` for those locales, and so formatting a weekday and an hour with no
///    minute stopped on `NamesNotLoaded(DayPeriod)` (a panic of a debug build, and no text in a release build). The
///    `a` goes out of the standard patterns of such an entry, and its hour becomes the 24 hour field of the pattern
///    with minutes. The text is not SpiderMonkey's (`Sun 03` for `en-GB`, where it has `Sun, 03`; `So., 03` for `de`,
///    where it has `So, 03 Uhr`): ICU makes its text from the date and the time pattern.
/// 4. The "long" pattern of a weekday and a time has the widths of the hour, the minute and the second of the
///    "medium" one: ICU4X had `EEEE h:m a` (`Sunday 3:5 PM`) where SpiderMonkey and CLDR have `EEEE h:mm a`.
struct SpiderMonkeyTextExporter<E>(E);

impl<E: DataExporter> SpiderMonkeyTextExporter<E> {
    /// The payload as the text of its serialization (the human readable form: patterns as text).
    fn json(payload: &DataPayload<ExportMarker>) -> Result<Vec<u8>, DataError> {
        let mut json = Vec::new();
        payload.serialize(&mut serde_json::Serializer::new(&mut json))?;
        Ok(json)
    }

    /// The packed patterns of marker `M` for `id`, rewritten (see the type's documentation).
    fn put_packed_patterns<M>(
        &self,
        id: DataIdentifierBorrowed<'_>,
        payload: &DataPayload<ExportMarker>,
    ) -> Result<(), DataError>
    where
        M: DataMarker<DataStruct = PackedPatterns<'static>>,
    {
        let json = Self::json(payload)?;
        let packed: PackedPatterns<'_> = serde_json::from_slice(&json)
            .map_err(|error| DataError::custom("packed patterns").with_display_context(&error))?;
        let builder = packed.to_builder();
        let mut flexible_day_period = false;
        let mut rewrite_all =
            |elements: icu_datetime::provider::LengthPluralElements<Pattern<'_>>| {
                icu_datetime::provider::LengthPluralElements {
                    long: elements
                        .long
                        .map(|p| rewrite_pattern(&p, &mut flexible_day_period)),
                    medium: elements
                        .medium
                        .map(|p| rewrite_pattern(&p, &mut flexible_day_period)),
                    short: elements
                        .short
                        .map(|p| rewrite_pattern(&p, &mut flexible_day_period)),
                }
            };
        let mut rewritten = PackedPatternsBuilder {
            standard: rewrite_all(builder.standard),
            variant0: builder.variant0.map(&mut rewrite_all),
            variant1: builder.variant1.map(&mut rewrite_all),
        };
        let hour_cycle = standard_to_24_hour(&mut rewritten);
        let time_widths = long_with_medium_time_widths(&mut rewritten);
        if !flexible_day_period && !hour_cycle && !time_widths {
            return self.0.put_payload(M::INFO, id, payload);
        }
        let changes = [
            (flexible_day_period, "the flexible day period B to a"),
            (
                hour_cycle,
                "the hour of the hour-only patterns to a 24 hour one",
            ),
            (
                time_widths,
                "the widths of the time fields of the long patterns",
            ),
        ]
        .into_iter()
        .filter_map(|(changed, what)| changed.then_some(what))
        .collect::<Vec<_>>()
        .join(", ");
        log::info!(
            "Rewrote {changes} in {}/{}/{}",
            M::INFO.id.name(),
            id.locale,
            id.marker_attributes.as_str()
        );
        let rewritten = DataPayload::<M>::from_owned(rewritten.build());
        self.0.put_payload(
            M::INFO,
            id,
            &<ExportMarker as UpcastDataPayload<M>>::upcast(rewritten),
        )
    }

    fn put_glue_pattern(
        &self,
        id: DataIdentifierBorrowed<'_>,
        payload: &DataPayload<ExportMarker>,
    ) -> Result<(), DataError> {
        let json = Self::json(payload)?;
        let glue: GluePattern<'_> = serde_json::from_slice(&json)
            .map_err(|error| DataError::custom("glue pattern").with_display_context(&error))?;
        let mut changed = false;
        let items: Vec<GenericPatternItem> = glue
            .pattern
            .items
            .iter()
            .map(|item| match item {
                GenericPatternItem::Literal('\u{2009}') => {
                    changed = true;
                    GenericPatternItem::Literal(' ')
                }
                other => other,
            })
            .collect();
        if !changed {
            return self
                .0
                .put_payload(DatetimePatternsGlueV1::INFO, id, payload);
        }
        log::info!(
            "Rewrote the thin space between the date and the time to a space in {}/{}",
            id.locale,
            id.marker_attributes.as_str()
        );
        let pattern = GenericPattern::from(&ReferenceGenericPattern::from(items));
        self.0.put_payload(
            DatetimePatternsGlueV1::INFO,
            id,
            &<ExportMarker as UpcastDataPayload<DatetimePatternsGlueV1>>::upcast(
                DataPayload::from_owned(GluePattern { pattern }),
            ),
        )
    }
}

/// The hour-only patterns of an entry made 24 hour ones where its pattern with seconds is one (point 3 of the
/// documentation of `SpiderMonkeyTextExporter`); whether any pattern was changed.
fn standard_to_24_hour(patterns: &mut PackedPatternsBuilder<'static>) -> bool {
    let mut changed = false;
    let Some(seconds) = &patterns.variant1 else {
        return false;
    };
    let minutes = patterns.variant0.as_ref();
    let standard = &mut patterns.standard;
    for (standard, seconds, minutes) in [
        (
            &mut standard.long,
            &seconds.long,
            minutes.map(|minutes| &minutes.long),
        ),
        (
            &mut standard.medium,
            &seconds.medium,
            minutes.map(|minutes| &minutes.medium),
        ),
        (
            &mut standard.short,
            &seconds.short,
            minutes.map(|minutes| &minutes.short),
        ),
    ] {
        if has_day_period(standard.other()) && !has_day_period(seconds.other()) {
            let hour = minutes.and_then(|minutes| hour_field(minutes.other()));
            changed = true;
            *standard = standard.clone().map(|p| to_24_hour(&p, hour));
        }
    }
    changed
}

/// The "long" patterns of every variant of an entry with the widths of the time fields of its "medium" pattern
/// (`long_with_time_widths_of`); whether any pattern was changed.
fn long_with_medium_time_widths(patterns: &mut PackedPatternsBuilder<'static>) -> bool {
    let mut changed = false;
    for elements in [
        Some(&mut patterns.standard),
        patterns.variant0.as_mut(),
        patterns.variant1.as_mut(),
    ]
    .into_iter()
    .flatten()
    {
        let medium = elements.medium.other().clone();
        elements.long = elements.long.clone().map(|long| {
            long_with_time_widths_of(&long, &medium).map_or(long, |long| {
                changed = true;
                long
            })
        });
    }
    changed
}

/// The pattern with every literal `B` a field `a`; `changed` is set when there was one.
fn rewrite_pattern(pattern: &Pattern<'_>, changed: &mut bool) -> Pattern<'static> {
    let items: Vec<PatternItem> = pattern
        .items
        .iter()
        .map(|item| match item {
            PatternItem::Literal('B') => {
                *changed = true;
                PatternItem::Field(Field {
                    symbol: FieldSymbol::DayPeriod(DayPeriod::AmPm),
                    length: FieldLength::One,
                })
            }
            other => other,
        })
        .collect();
    Pattern::from(items)
}

/// Whether the pattern has the field `a` (AM and PM).
fn has_day_period(pattern: &Pattern<'_>) -> bool {
    pattern.items.iter().any(|item| {
        matches!(
            item,
            PatternItem::Field(Field {
                symbol: FieldSymbol::DayPeriod(DayPeriod::AmPm),
                ..
            })
        )
    })
}

/// The field of the hour of the pattern.
fn hour_field(pattern: &Pattern<'_>) -> Option<Field> {
    pattern.items.iter().find_map(|item| match item {
        PatternItem::Field(
            field @ Field {
                symbol: FieldSymbol::Hour(_),
                ..
            },
        ) => Some(field),
        _ => None,
    })
}

/// The pattern of a 12 hour clock as the pattern of a 24 hour one: without the field `a` and one space that is next
/// to it (`E h a` is `E H`; `aK時 (E)` is `H時 (E)`), and with `hour` (the hour field of a 24 hour pattern of the
/// same entry; `H` if there is none) in the place of the hour.
fn to_24_hour(pattern: &Pattern<'_>, hour: Option<Field>) -> Pattern<'static> {
    let hour = hour.unwrap_or(Field {
        symbol: FieldSymbol::Hour(Hour::H23),
        length: FieldLength::One,
    });
    let mut items: Vec<PatternItem> = pattern.items.iter().collect();
    let is_space = |item: &PatternItem| {
        matches!(
            item,
            PatternItem::Literal(' ' | '\u{a0}' | '\u{2009}' | '\u{202f}')
        )
    };
    if let Some(at) = items.iter().position(|item| {
        matches!(
            item,
            PatternItem::Field(Field {
                symbol: FieldSymbol::DayPeriod(DayPeriod::AmPm),
                ..
            })
        )
    }) {
        items.remove(at);
        if at > 0 && is_space(&items[at - 1]) {
            items.remove(at - 1);
        } else if at < items.len() && is_space(&items[at]) {
            items.remove(at);
        }
    }
    for item in &mut items {
        if matches!(
            item,
            PatternItem::Field(Field {
                symbol: FieldSymbol::Hour(_),
                ..
            })
        ) {
            *item = PatternItem::Field(hour);
        }
    }
    Pattern::from(items)
}

/// Whether the item is the hour, the minute or the second.
fn is_time_field(item: PatternItem) -> bool {
    matches!(
        item,
        PatternItem::Field(Field {
            symbol: FieldSymbol::Hour(_) | FieldSymbol::Minute | FieldSymbol::Second(_),
            ..
        })
    )
}

/// The "long" pattern of an entry of a weekday and a time, with the widths of the hour, the minute and the second of
/// the "medium" pattern; `None` if that changes nothing, or the two patterns do not differ only in the widths of
/// their fields. ICU4X made `EEEE h:m a` of CLDR's `E h:mm a` (the minute has one digit: `Sunday 3:5 PM`), and
/// SpiderMonkey's ICU gives `EEEE h:mm a`: ICU takes the width of the weekday from the skeleton and leaves the rest.
fn long_with_time_widths_of(long: &Pattern<'_>, medium: &Pattern<'_>) -> Option<Pattern<'static>> {
    let long: Vec<PatternItem> = long.items.iter().collect();
    let medium: Vec<PatternItem> = medium.items.iter().collect();
    if long.len() != medium.len() {
        return None;
    }
    let same_shape = long
        .iter()
        .zip(&medium)
        .all(|(long, medium)| match (long, medium) {
            (PatternItem::Literal(long), PatternItem::Literal(medium)) => long == medium,
            (PatternItem::Field(long), PatternItem::Field(medium)) => long.symbol == medium.symbol,
            _ => false,
        });
    if !same_shape {
        return None;
    }
    let mut changed = false;
    let items: Vec<PatternItem> = long
        .iter()
        .zip(&medium)
        .map(|(long, medium)| {
            if is_time_field(*long) && long != medium {
                changed = true;
                *medium
            } else {
                *long
            }
        })
        .collect();
    changed.then(|| Pattern::from(items))
}

macro_rules! put_packed {
    ($exporter:ident, $marker:ident, $id:ident, $payload:ident, [$($m:ty),+ $(,)?]) => {
        $(
            if $marker == <$m>::INFO {
                return $exporter.put_packed_patterns::<$m>($id, $payload);
            }
        )+
    };
}

impl<E: DataExporter> DataExporter for SpiderMonkeyTextExporter<E> {
    fn put_payload(
        &self,
        marker: DataMarkerInfo,
        id: DataIdentifierBorrowed<'_>,
        payload: &DataPayload<ExportMarker>,
    ) -> Result<(), DataError> {
        put_packed!(
            self,
            marker,
            id,
            payload,
            [
                DatetimePatternsTimeV1,
                DatetimePatternsDateBuddhistV1,
                DatetimePatternsDateChineseV1,
                DatetimePatternsDateCopticV1,
                DatetimePatternsDateDangiV1,
                DatetimePatternsDateEthiopianV1,
                DatetimePatternsDateGregorianV1,
                DatetimePatternsDateHebrewV1,
                DatetimePatternsDateIndianV1,
                DatetimePatternsDateHijriV1,
                DatetimePatternsDateJapaneseV1,
                DatetimePatternsDateJapanextV1,
                DatetimePatternsDatePersianV1,
                DatetimePatternsDateRocV1,
            ]
        );
        if marker == DatetimePatternsGlueV1::INFO {
            self.put_glue_pattern(id, payload)
        } else {
            self.0.put_payload(marker, id, payload)
        }
    }

    fn flush_singleton(
        &self,
        marker: DataMarkerInfo,
        payload: &DataPayload<ExportMarker>,
        metadata: FlushMetadata,
    ) -> Result<(), DataError> {
        self.0.flush_singleton(marker, payload, metadata)
    }

    fn flush(&self, marker: DataMarkerInfo, metadata: FlushMetadata) -> Result<(), DataError> {
        self.0.flush(marker, metadata)
    }

    fn close(&mut self) -> Result<ExporterCloseMetadata, DataError> {
        self.0.close()
    }
}

/// List of services used by `Intl` components.
///
/// This must be kept in sync with the list of implemented services for `Intl`.
const SERVICES: &[(&str, &[DataMarkerInfo])] = &[
    ("icu_casemap", icu_casemap::provider::MARKERS),
    ("icu_collator", icu_collator::provider::MARKERS),
    ("icu_datetime", icu_datetime::provider::MARKERS),
    ("icu_time", icu_time::provider::MARKERS),
    ("icu_decimal", icu_decimal::provider::MARKERS),
    ("icu_list", icu_list::provider::MARKERS),
    ("icu_locale", icu_locale::provider::MARKERS),
    ("icu_normalizer", icu_normalizer::provider::MARKERS),
    ("icu_plurals", icu_plurals::provider::MARKERS),
    ("icu_segmenter", icu_segmenter::provider::MARKERS),
    ("icu_calendar", icu_calendar::provider::MARKERS),
    (
        "icu_locale_fallback",
        icu_locale_fallback::provider::MARKERS,
    ),
    // On ICU4X 2.1 the compact decimal formatter is in `icu_experimental`. The file was made on its own,
    // with `gen-icu4x-data icu_experimental_compactdecimal`, so that the other files stay as they were.
    (
        "icu_experimental_compactdecimal",
        &[
            icu_experimental::compactdecimal::provider::LongCompactDecimalFormatDataV1::INFO,
            icu_experimental::compactdecimal::provider::ShortCompactDecimalFormatDataV1::INFO,
        ],
    ),
    // `Intl.NumberFormat` with `style: "percent"` and `"currency"`: the formatters of
    // `icu_experimental::dimension`.
    (
        "icu_experimental_dimension",
        &[
            icu_experimental::dimension::provider::percent::PercentEssentialsV1::INFO,
            icu_experimental::dimension::provider::currency::essentials::CurrencyEssentialsV1::INFO,
        ],
    ),
    // `Intl.NumberFormat` with `style: "unit"`.
    (
        "icu_experimental_units",
        &[icu_experimental::dimension::provider::units::display_names::UnitsDisplayNamesV1::INFO],
    ),
    // `Intl.RelativeTimeFormat`.
    (
        "icu_experimental_relativetime",
        &[
            icu_experimental::relativetime::provider::LongSecondRelativeV1::INFO,
            icu_experimental::relativetime::provider::ShortSecondRelativeV1::INFO,
            icu_experimental::relativetime::provider::NarrowSecondRelativeV1::INFO,
            icu_experimental::relativetime::provider::LongMinuteRelativeV1::INFO,
            icu_experimental::relativetime::provider::ShortMinuteRelativeV1::INFO,
            icu_experimental::relativetime::provider::NarrowMinuteRelativeV1::INFO,
            icu_experimental::relativetime::provider::LongHourRelativeV1::INFO,
            icu_experimental::relativetime::provider::ShortHourRelativeV1::INFO,
            icu_experimental::relativetime::provider::NarrowHourRelativeV1::INFO,
            icu_experimental::relativetime::provider::LongDayRelativeV1::INFO,
            icu_experimental::relativetime::provider::ShortDayRelativeV1::INFO,
            icu_experimental::relativetime::provider::NarrowDayRelativeV1::INFO,
            icu_experimental::relativetime::provider::LongWeekRelativeV1::INFO,
            icu_experimental::relativetime::provider::ShortWeekRelativeV1::INFO,
            icu_experimental::relativetime::provider::NarrowWeekRelativeV1::INFO,
            icu_experimental::relativetime::provider::LongMonthRelativeV1::INFO,
            icu_experimental::relativetime::provider::ShortMonthRelativeV1::INFO,
            icu_experimental::relativetime::provider::NarrowMonthRelativeV1::INFO,
            icu_experimental::relativetime::provider::LongQuarterRelativeV1::INFO,
            icu_experimental::relativetime::provider::ShortQuarterRelativeV1::INFO,
            icu_experimental::relativetime::provider::NarrowQuarterRelativeV1::INFO,
            icu_experimental::relativetime::provider::LongYearRelativeV1::INFO,
            icu_experimental::relativetime::provider::ShortYearRelativeV1::INFO,
            icu_experimental::relativetime::provider::NarrowYearRelativeV1::INFO,
        ],
    ),
];

/// The units of `Intl.NumberFormat`: `SANCTIONED_UNITS` of `core/engine/src/builtins/intl/number_format/options.rs`.
const SANCTIONED_UNITS: [&str; 45] = [
    "acre",
    "bit",
    "byte",
    "celsius",
    "centimeter",
    "day",
    "degree",
    "fahrenheit",
    "fluid-ounce",
    "foot",
    "gallon",
    "gigabit",
    "gigabyte",
    "gram",
    "hectare",
    "hour",
    "inch",
    "kilobit",
    "kilobyte",
    "kilogram",
    "kilometer",
    "liter",
    "megabit",
    "megabyte",
    "meter",
    "microsecond",
    "mile",
    "mile-scandinavian",
    "milliliter",
    "millimeter",
    "millisecond",
    "minute",
    "month",
    "nanosecond",
    "ounce",
    "percent",
    "petabyte",
    "pound",
    "second",
    "stone",
    "terabit",
    "terabyte",
    "week",
    "yard",
    "year",
];

fn export_for_service(
    service: &str,
    markers: &[DataMarkerInfo],
    provider: &SourceDataProvider,
    mut driver: ExportDriver,
) -> Result<(), Box<dyn Error>> {
    log::info!("Generating ICU4X data for service `{service}` with markers: {markers:#?}");

    if service == "icu_experimental_units" {
        // The units of ECMA-402 (`IsSanctionedSimpleUnitIdentifier`), alone and as a numerator or a
        // denominator: the data has some 600 units, and `Intl.NumberFormat` takes these 45.
        driver = driver.with_marker_attributes_filter(
            icu_experimental::dimension::provider::units::display_names::UnitsDisplayNamesV1::INFO
                .attributes_domain,
            |attributes| {
                // The attribute is the width and the unit: `short-kilometer-per-hour`.
                let Some((_width, unit)) = attributes.as_str().split_once('-') else {
                    return false;
                };
                let (numerator, denominator) = unit.split_once("-per-").unwrap_or((unit, ""));
                SANCTIONED_UNITS.contains(&numerator)
                    && (denominator.is_empty() || SANCTIONED_UNITS.contains(&denominator))
            },
        );
    }

    let export_path = Path::new(EXPORT_PATH);
    let export_file = export_path.join(format!("{service}.postcard"));

    let exporter = BlobExporter::new_with_sink(Box::new(File::create(export_file)?));
    let exporter: Box<dyn DataExporter> = if service == "icu_datetime" {
        Box::new(SpiderMonkeyTextExporter(exporter))
    } else {
        Box::new(exporter)
    };

    driver
        .with_markers(markers.iter().copied())
        .export(provider, exporter)?;

    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    simple_logger::SimpleLogger::new()
        .env()
        .with_level(log::LevelFilter::Info)
        .init()?;

    // With names of services as arguments only those files are made again, and the others stay.
    let only: Vec<String> = std::env::args().skip(1).collect();
    if only.is_empty() {
        // Removal will throw an error if the directory doesn't exist, hence
        // why we can ignore the error.
        let _unused = std::fs::remove_dir_all(EXPORT_PATH);
    }
    std::fs::create_dir_all(EXPORT_PATH)?;

    // The sources are what ICU4X 2.1's `SourceDataProvider::new()` takes, except for two tags: CLDR 48.1.0 has `AM`
    // and `PM` for Korean (`ko`) where CLDR 48.0 and 48.2 have `오전` and `오후`, and the data files had CLDR 48.2.1 and
    // the time zone data of 2026c since the tool of ICU4X 2.3 made them.
    let provider = &SourceDataProvider::new_custom()
        .with_cldr_for_tag(CLDR_TAG)
        .with_icuexport_for_tag(SourceDataProvider::TESTED_ICUEXPORT_TAG)
        .with_segmenter_lstm_for_tag(SourceDataProvider::TESTED_SEGMENTER_LSTM_TAG)
        .with_tzdb_for_tag(TZDB_TAG);
    let locales = provider
        .locales_for_coverage_levels([CoverageLevel::Modern])?
        .into_iter()
        .map(DataLocaleFamily::with_descendants)
        .chain([
            // test262 assumes the en-US locale does not fallback.
            // Required by https://github.com/tc39/test262/blob/a073f479f80b336256b7fc4e04700c827293e2fe/test/intl402/ListFormat/prototype/resolvedOptions/type.js
            DataLocaleFamily::single(locale!("en-US").into()),
            // test262 uses the Manx locale.
            // Required by https://github.com/tc39/test262/blob/a073f479f80b336256b7fc4e04700c827293e2fe/test/intl402/PluralRules/prototype/resolvedOptions/plural-categories-order.js
            DataLocaleFamily::with_descendants(locale!("gv").into()),
            // Four locales that the data made by the tool of ICU4X 2.3 had and the modern coverage list of the 2.1
            // tool (`locales_for_coverage_levels`) does not have. Their own formats differ from their parent's
            // (`zh-Hans-HK` has `20/12/2020`, `zh-Hans` has `2020/12/20`).
            DataLocaleFamily::single(locale!("sr-Cyrl-ME").into()),
            DataLocaleFamily::single(locale!("yue-Hant-CN").into()),
            DataLocaleFamily::single(locale!("zh-Hans-HK").into()),
            DataLocaleFamily::single(locale!("zh-Hans-MO").into()),
        ]);

    let driver = ExportDriver::new(
        locales,
        DeduplicationStrategy::None.into(),
        LocaleFallbacker::try_new_unstable(provider)?,
    )
    .with_additional_collations([String::from("search*")])
    .with_recommended_segmenter_models();

    for (service, keys) in SERVICES {
        if !only.is_empty() && !only.iter().any(|name| name == service) {
            continue;
        }
        export_for_service(service, keys, provider, driver.clone())?;
    }

    Ok(())
}
