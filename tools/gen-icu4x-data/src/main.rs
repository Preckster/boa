#![allow(missing_docs, rustdoc::missing_crate_level_docs)]

use std::path::Path;
use std::{error::Error, fs::File};

use icu_datetime::provider::fields::{DayPeriod, Field, FieldLength, FieldSymbol};
use icu_datetime::provider::neo::{DatetimePatternsGlueV1, GluePattern};
use icu_datetime::provider::pattern::reference::GenericPattern as ReferenceGenericPattern;
use icu_datetime::provider::pattern::runtime::GenericPattern;
use icu_datetime::provider::pattern::runtime::Pattern;
use icu_datetime::provider::pattern::{GenericPatternItem, PatternItem};
use icu_datetime::provider::{DatetimePatternsTimeV1, PackedPatterns};
use icu_provider::dynutil::UpcastDataPayload;
use icu_provider::export::{DataExporter, ExportMarker, ExporterCloseMetadata, FlushMetadata};
use icu_provider::prelude::{DataError, DataIdentifierBorrowed, DataMarkerInfo, DataPayload};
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
/// SpiderMonkey does (and V8, in the first case):
///
/// 1. The time patterns that have the field `B` (the flexible day period of CLDR 48, `Bh:mm` for `zh-Hant`) become
///    the field `a` (AM and PM). ICU4X 2.1 has no field for `B`: its data tool keeps the letter as a literal (`B3:23`,
///    and a `RangeError` in the files that ICU4X 2.3 made, which have a field for it that 2.1 cannot read).
///    SpiderMonkey and V8 give `上午3:23` for `zh-TW` where the pattern of CLDR is `Bh:mm`: ICU does not use a pattern
///    with `B` for a skeleton that has no `B`, and its pattern for `hm` is the one with `a`.
/// 2. The pattern that joins a date and a time (`{1} {0}`) has a thin space (U+2009) in CLDR 48 for `zh-Hant` and
///    `yue`, where SpiderMonkey, with the older CLDR of its ICU, has an ordinary space (V8 has the thin one).
struct SpiderMonkeyTextExporter<E>(E);

impl<E: DataExporter> SpiderMonkeyTextExporter<E> {
    /// The payload as the text of its serialization (the human readable form: patterns as text).
    fn json(payload: &DataPayload<ExportMarker>) -> Result<Vec<u8>, DataError> {
        let mut json = Vec::new();
        payload.serialize(&mut serde_json::Serializer::new(&mut json))?;
        Ok(json)
    }

    fn put_time_patterns(
        &self,
        id: DataIdentifierBorrowed<'_>,
        payload: &DataPayload<ExportMarker>,
    ) -> Result<(), DataError> {
        let json = Self::json(payload)?;
        let packed: PackedPatterns<'_> = serde_json::from_slice(&json)
            .map_err(|error| DataError::custom("packed patterns").with_display_context(&error))?;
        let builder = packed.to_builder();
        let mut changed = false;
        let mut rewrite_all =
            |elements: icu_datetime::provider::LengthPluralElements<Pattern<'_>>| {
                icu_datetime::provider::LengthPluralElements {
                    long: elements.long.map(|p| rewrite_pattern(&p, &mut changed)),
                    medium: elements.medium.map(|p| rewrite_pattern(&p, &mut changed)),
                    short: elements.short.map(|p| rewrite_pattern(&p, &mut changed)),
                }
            };
        let rewritten = icu_datetime::provider::PackedPatternsBuilder {
            standard: rewrite_all(builder.standard),
            variant0: builder.variant0.map(&mut rewrite_all),
            variant1: builder.variant1.map(&mut rewrite_all),
        };
        if !changed {
            return self
                .0
                .put_payload(DatetimePatternsTimeV1::INFO, id, payload);
        }
        log::info!(
            "Rewrote the flexible day period B to a in {}/{}",
            id.locale,
            id.marker_attributes.as_str()
        );
        let rewritten = DataPayload::<DatetimePatternsTimeV1>::from_owned(rewritten.build());
        self.0.put_payload(
            DatetimePatternsTimeV1::INFO,
            id,
            &<ExportMarker as UpcastDataPayload<DatetimePatternsTimeV1>>::upcast(rewritten),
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

impl<E: DataExporter> DataExporter for SpiderMonkeyTextExporter<E> {
    fn put_payload(
        &self,
        marker: DataMarkerInfo,
        id: DataIdentifierBorrowed<'_>,
        payload: &DataPayload<ExportMarker>,
    ) -> Result<(), DataError> {
        if marker == DatetimePatternsTimeV1::INFO {
            self.put_time_patterns(id, payload)
        } else if marker == DatetimePatternsGlueV1::INFO {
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
