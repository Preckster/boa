#![allow(missing_docs, rustdoc::missing_crate_level_docs)]

use std::path::Path;
use std::{error::Error, fs::File};

use icu_provider_export::blob_exporter::BlobExporter;
use icu_provider_export::prelude::*;
use icu_provider_source::{CoverageLevel, SourceDataProvider};

/// Path to the directory where the exported data lives.
const EXPORT_PATH: &str = "core/icu_provider/data";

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
        &[
            icu_experimental::dimension::provider::units::display_names::UnitsDisplayNamesV1::INFO,
        ],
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
    // `Intl.DisplayNames`.
    (
        "icu_experimental_displaynames",
        &[
            icu_experimental::displaynames::provider::LanguageDisplayNamesV1::INFO,
            icu_experimental::displaynames::provider::LocaleDisplayNamesV1::INFO,
            icu_experimental::displaynames::provider::RegionDisplayNamesV1::INFO,
            icu_experimental::displaynames::provider::ScriptDisplayNamesV1::INFO,
            icu_experimental::displaynames::provider::VariantDisplayNamesV1::INFO,
            icu_experimental::dimension::provider::currency::displayname::CurrencyDisplaynameV1::INFO,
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

    driver.with_markers(markers.iter().copied()).export(
        provider,
        BlobExporter::new_with_sink(Box::new(File::create(export_file)?)),
    )?;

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

    let provider = &SourceDataProvider::new();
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
