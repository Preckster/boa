#![allow(missing_docs, rustdoc::missing_crate_level_docs)]

use std::collections::HashSet;
use std::path::Path;
use std::sync::Mutex;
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
use icu_decimal::provider::DecimalDigitsV1;
use icu_provider::dynutil::UpcastDataPayload;
use icu_provider::export::{DataExporter, ExportMarker, ExporterCloseMetadata, FlushMetadata};
use icu_provider::prelude::{
    DataError, DataIdentifierBorrowed, DataMarker, DataMarkerAttributes, DataMarkerInfo,
    DataPayload,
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

/// The digits of the numbering systems with ten digits, from `numberingSystems.json` of CLDR 48.2.1.
const DIGITS: &[(&str, &str)] = &[
    (
        "adlm",
        "\u{1e950}\u{1e951}\u{1e952}\u{1e953}\u{1e954}\u{1e955}\u{1e956}\u{1e957}\u{1e958}\u{1e959}",
    ),
    (
        "ahom",
        "\u{11730}\u{11731}\u{11732}\u{11733}\u{11734}\u{11735}\u{11736}\u{11737}\u{11738}\u{11739}",
    ),
    (
        "arab",
        "\u{660}\u{661}\u{662}\u{663}\u{664}\u{665}\u{666}\u{667}\u{668}\u{669}",
    ),
    (
        "arabext",
        "\u{6f0}\u{6f1}\u{6f2}\u{6f3}\u{6f4}\u{6f5}\u{6f6}\u{6f7}\u{6f8}\u{6f9}",
    ),
    (
        "bali",
        "\u{1b50}\u{1b51}\u{1b52}\u{1b53}\u{1b54}\u{1b55}\u{1b56}\u{1b57}\u{1b58}\u{1b59}",
    ),
    (
        "beng",
        "\u{9e6}\u{9e7}\u{9e8}\u{9e9}\u{9ea}\u{9eb}\u{9ec}\u{9ed}\u{9ee}\u{9ef}",
    ),
    (
        "bhks",
        "\u{11c50}\u{11c51}\u{11c52}\u{11c53}\u{11c54}\u{11c55}\u{11c56}\u{11c57}\u{11c58}\u{11c59}",
    ),
    (
        "brah",
        "\u{11066}\u{11067}\u{11068}\u{11069}\u{1106a}\u{1106b}\u{1106c}\u{1106d}\u{1106e}\u{1106f}",
    ),
    (
        "cakm",
        "\u{11136}\u{11137}\u{11138}\u{11139}\u{1113a}\u{1113b}\u{1113c}\u{1113d}\u{1113e}\u{1113f}",
    ),
    (
        "cham",
        "\u{aa50}\u{aa51}\u{aa52}\u{aa53}\u{aa54}\u{aa55}\u{aa56}\u{aa57}\u{aa58}\u{aa59}",
    ),
    (
        "deva",
        "\u{966}\u{967}\u{968}\u{969}\u{96a}\u{96b}\u{96c}\u{96d}\u{96e}\u{96f}",
    ),
    (
        "diak",
        "\u{11950}\u{11951}\u{11952}\u{11953}\u{11954}\u{11955}\u{11956}\u{11957}\u{11958}\u{11959}",
    ),
    (
        "fullwide",
        "\u{ff10}\u{ff11}\u{ff12}\u{ff13}\u{ff14}\u{ff15}\u{ff16}\u{ff17}\u{ff18}\u{ff19}",
    ),
    (
        "gara",
        "\u{10d40}\u{10d41}\u{10d42}\u{10d43}\u{10d44}\u{10d45}\u{10d46}\u{10d47}\u{10d48}\u{10d49}",
    ),
    (
        "gong",
        "\u{11da0}\u{11da1}\u{11da2}\u{11da3}\u{11da4}\u{11da5}\u{11da6}\u{11da7}\u{11da8}\u{11da9}",
    ),
    (
        "gonm",
        "\u{11d50}\u{11d51}\u{11d52}\u{11d53}\u{11d54}\u{11d55}\u{11d56}\u{11d57}\u{11d58}\u{11d59}",
    ),
    (
        "gujr",
        "\u{ae6}\u{ae7}\u{ae8}\u{ae9}\u{aea}\u{aeb}\u{aec}\u{aed}\u{aee}\u{aef}",
    ),
    (
        "gukh",
        "\u{16130}\u{16131}\u{16132}\u{16133}\u{16134}\u{16135}\u{16136}\u{16137}\u{16138}\u{16139}",
    ),
    (
        "guru",
        "\u{a66}\u{a67}\u{a68}\u{a69}\u{a6a}\u{a6b}\u{a6c}\u{a6d}\u{a6e}\u{a6f}",
    ),
    (
        "hanidec",
        "\u{3007}\u{4e00}\u{4e8c}\u{4e09}\u{56db}\u{4e94}\u{516d}\u{4e03}\u{516b}\u{4e5d}",
    ),
    (
        "hmng",
        "\u{16b50}\u{16b51}\u{16b52}\u{16b53}\u{16b54}\u{16b55}\u{16b56}\u{16b57}\u{16b58}\u{16b59}",
    ),
    (
        "hmnp",
        "\u{1e140}\u{1e141}\u{1e142}\u{1e143}\u{1e144}\u{1e145}\u{1e146}\u{1e147}\u{1e148}\u{1e149}",
    ),
    (
        "java",
        "\u{a9d0}\u{a9d1}\u{a9d2}\u{a9d3}\u{a9d4}\u{a9d5}\u{a9d6}\u{a9d7}\u{a9d8}\u{a9d9}",
    ),
    (
        "kali",
        "\u{a900}\u{a901}\u{a902}\u{a903}\u{a904}\u{a905}\u{a906}\u{a907}\u{a908}\u{a909}",
    ),
    (
        "kawi",
        "\u{11f50}\u{11f51}\u{11f52}\u{11f53}\u{11f54}\u{11f55}\u{11f56}\u{11f57}\u{11f58}\u{11f59}",
    ),
    (
        "khmr",
        "\u{17e0}\u{17e1}\u{17e2}\u{17e3}\u{17e4}\u{17e5}\u{17e6}\u{17e7}\u{17e8}\u{17e9}",
    ),
    (
        "knda",
        "\u{ce6}\u{ce7}\u{ce8}\u{ce9}\u{cea}\u{ceb}\u{cec}\u{ced}\u{cee}\u{cef}",
    ),
    (
        "krai",
        "\u{16d70}\u{16d71}\u{16d72}\u{16d73}\u{16d74}\u{16d75}\u{16d76}\u{16d77}\u{16d78}\u{16d79}",
    ),
    (
        "lana",
        "\u{1a80}\u{1a81}\u{1a82}\u{1a83}\u{1a84}\u{1a85}\u{1a86}\u{1a87}\u{1a88}\u{1a89}",
    ),
    (
        "lanatham",
        "\u{1a90}\u{1a91}\u{1a92}\u{1a93}\u{1a94}\u{1a95}\u{1a96}\u{1a97}\u{1a98}\u{1a99}",
    ),
    (
        "laoo",
        "\u{ed0}\u{ed1}\u{ed2}\u{ed3}\u{ed4}\u{ed5}\u{ed6}\u{ed7}\u{ed8}\u{ed9}",
    ),
    ("latn", "0123456789"),
    (
        "lepc",
        "\u{1c40}\u{1c41}\u{1c42}\u{1c43}\u{1c44}\u{1c45}\u{1c46}\u{1c47}\u{1c48}\u{1c49}",
    ),
    (
        "limb",
        "\u{1946}\u{1947}\u{1948}\u{1949}\u{194a}\u{194b}\u{194c}\u{194d}\u{194e}\u{194f}",
    ),
    (
        "mathbold",
        "\u{1d7ce}\u{1d7cf}\u{1d7d0}\u{1d7d1}\u{1d7d2}\u{1d7d3}\u{1d7d4}\u{1d7d5}\u{1d7d6}\u{1d7d7}",
    ),
    (
        "mathdbl",
        "\u{1d7d8}\u{1d7d9}\u{1d7da}\u{1d7db}\u{1d7dc}\u{1d7dd}\u{1d7de}\u{1d7df}\u{1d7e0}\u{1d7e1}",
    ),
    (
        "mathmono",
        "\u{1d7f6}\u{1d7f7}\u{1d7f8}\u{1d7f9}\u{1d7fa}\u{1d7fb}\u{1d7fc}\u{1d7fd}\u{1d7fe}\u{1d7ff}",
    ),
    (
        "mathsanb",
        "\u{1d7ec}\u{1d7ed}\u{1d7ee}\u{1d7ef}\u{1d7f0}\u{1d7f1}\u{1d7f2}\u{1d7f3}\u{1d7f4}\u{1d7f5}",
    ),
    (
        "mathsans",
        "\u{1d7e2}\u{1d7e3}\u{1d7e4}\u{1d7e5}\u{1d7e6}\u{1d7e7}\u{1d7e8}\u{1d7e9}\u{1d7ea}\u{1d7eb}",
    ),
    (
        "mlym",
        "\u{d66}\u{d67}\u{d68}\u{d69}\u{d6a}\u{d6b}\u{d6c}\u{d6d}\u{d6e}\u{d6f}",
    ),
    (
        "modi",
        "\u{11650}\u{11651}\u{11652}\u{11653}\u{11654}\u{11655}\u{11656}\u{11657}\u{11658}\u{11659}",
    ),
    (
        "mong",
        "\u{1810}\u{1811}\u{1812}\u{1813}\u{1814}\u{1815}\u{1816}\u{1817}\u{1818}\u{1819}",
    ),
    (
        "mroo",
        "\u{16a60}\u{16a61}\u{16a62}\u{16a63}\u{16a64}\u{16a65}\u{16a66}\u{16a67}\u{16a68}\u{16a69}",
    ),
    (
        "mtei",
        "\u{abf0}\u{abf1}\u{abf2}\u{abf3}\u{abf4}\u{abf5}\u{abf6}\u{abf7}\u{abf8}\u{abf9}",
    ),
    (
        "mymr",
        "\u{1040}\u{1041}\u{1042}\u{1043}\u{1044}\u{1045}\u{1046}\u{1047}\u{1048}\u{1049}",
    ),
    (
        "mymrepka",
        "\u{116da}\u{116db}\u{116dc}\u{116dd}\u{116de}\u{116df}\u{116e0}\u{116e1}\u{116e2}\u{116e3}",
    ),
    (
        "mymrpao",
        "\u{116d0}\u{116d1}\u{116d2}\u{116d3}\u{116d4}\u{116d5}\u{116d6}\u{116d7}\u{116d8}\u{116d9}",
    ),
    (
        "mymrshan",
        "\u{1090}\u{1091}\u{1092}\u{1093}\u{1094}\u{1095}\u{1096}\u{1097}\u{1098}\u{1099}",
    ),
    (
        "mymrtlng",
        "\u{a9f0}\u{a9f1}\u{a9f2}\u{a9f3}\u{a9f4}\u{a9f5}\u{a9f6}\u{a9f7}\u{a9f8}\u{a9f9}",
    ),
    (
        "nagm",
        "\u{1e4f0}\u{1e4f1}\u{1e4f2}\u{1e4f3}\u{1e4f4}\u{1e4f5}\u{1e4f6}\u{1e4f7}\u{1e4f8}\u{1e4f9}",
    ),
    (
        "newa",
        "\u{11450}\u{11451}\u{11452}\u{11453}\u{11454}\u{11455}\u{11456}\u{11457}\u{11458}\u{11459}",
    ),
    (
        "nkoo",
        "\u{7c0}\u{7c1}\u{7c2}\u{7c3}\u{7c4}\u{7c5}\u{7c6}\u{7c7}\u{7c8}\u{7c9}",
    ),
    (
        "olck",
        "\u{1c50}\u{1c51}\u{1c52}\u{1c53}\u{1c54}\u{1c55}\u{1c56}\u{1c57}\u{1c58}\u{1c59}",
    ),
    (
        "onao",
        "\u{1e5f1}\u{1e5f2}\u{1e5f3}\u{1e5f4}\u{1e5f5}\u{1e5f6}\u{1e5f7}\u{1e5f8}\u{1e5f9}\u{1e5fa}",
    ),
    (
        "orya",
        "\u{b66}\u{b67}\u{b68}\u{b69}\u{b6a}\u{b6b}\u{b6c}\u{b6d}\u{b6e}\u{b6f}",
    ),
    (
        "osma",
        "\u{104a0}\u{104a1}\u{104a2}\u{104a3}\u{104a4}\u{104a5}\u{104a6}\u{104a7}\u{104a8}\u{104a9}",
    ),
    (
        "outlined",
        "\u{1ccf0}\u{1ccf1}\u{1ccf2}\u{1ccf3}\u{1ccf4}\u{1ccf5}\u{1ccf6}\u{1ccf7}\u{1ccf8}\u{1ccf9}",
    ),
    (
        "rohg",
        "\u{10d30}\u{10d31}\u{10d32}\u{10d33}\u{10d34}\u{10d35}\u{10d36}\u{10d37}\u{10d38}\u{10d39}",
    ),
    (
        "saur",
        "\u{a8d0}\u{a8d1}\u{a8d2}\u{a8d3}\u{a8d4}\u{a8d5}\u{a8d6}\u{a8d7}\u{a8d8}\u{a8d9}",
    ),
    (
        "segment",
        "\u{1fbf0}\u{1fbf1}\u{1fbf2}\u{1fbf3}\u{1fbf4}\u{1fbf5}\u{1fbf6}\u{1fbf7}\u{1fbf8}\u{1fbf9}",
    ),
    (
        "shrd",
        "\u{111d0}\u{111d1}\u{111d2}\u{111d3}\u{111d4}\u{111d5}\u{111d6}\u{111d7}\u{111d8}\u{111d9}",
    ),
    (
        "sind",
        "\u{112f0}\u{112f1}\u{112f2}\u{112f3}\u{112f4}\u{112f5}\u{112f6}\u{112f7}\u{112f8}\u{112f9}",
    ),
    (
        "sinh",
        "\u{de6}\u{de7}\u{de8}\u{de9}\u{dea}\u{deb}\u{dec}\u{ded}\u{dee}\u{def}",
    ),
    (
        "sora",
        "\u{110f0}\u{110f1}\u{110f2}\u{110f3}\u{110f4}\u{110f5}\u{110f6}\u{110f7}\u{110f8}\u{110f9}",
    ),
    (
        "sund",
        "\u{1bb0}\u{1bb1}\u{1bb2}\u{1bb3}\u{1bb4}\u{1bb5}\u{1bb6}\u{1bb7}\u{1bb8}\u{1bb9}",
    ),
    (
        "sunu",
        "\u{11bf0}\u{11bf1}\u{11bf2}\u{11bf3}\u{11bf4}\u{11bf5}\u{11bf6}\u{11bf7}\u{11bf8}\u{11bf9}",
    ),
    (
        "takr",
        "\u{116c0}\u{116c1}\u{116c2}\u{116c3}\u{116c4}\u{116c5}\u{116c6}\u{116c7}\u{116c8}\u{116c9}",
    ),
    (
        "talu",
        "\u{19d0}\u{19d1}\u{19d2}\u{19d3}\u{19d4}\u{19d5}\u{19d6}\u{19d7}\u{19d8}\u{19d9}",
    ),
    (
        "tamldec",
        "\u{be6}\u{be7}\u{be8}\u{be9}\u{bea}\u{beb}\u{bec}\u{bed}\u{bee}\u{bef}",
    ),
    (
        "telu",
        "\u{c66}\u{c67}\u{c68}\u{c69}\u{c6a}\u{c6b}\u{c6c}\u{c6d}\u{c6e}\u{c6f}",
    ),
    (
        "thai",
        "\u{e50}\u{e51}\u{e52}\u{e53}\u{e54}\u{e55}\u{e56}\u{e57}\u{e58}\u{e59}",
    ),
    (
        "tibt",
        "\u{f20}\u{f21}\u{f22}\u{f23}\u{f24}\u{f25}\u{f26}\u{f27}\u{f28}\u{f29}",
    ),
    (
        "tirh",
        "\u{114d0}\u{114d1}\u{114d2}\u{114d3}\u{114d4}\u{114d5}\u{114d6}\u{114d7}\u{114d8}\u{114d9}",
    ),
    (
        "tnsa",
        "\u{16ac0}\u{16ac1}\u{16ac2}\u{16ac3}\u{16ac4}\u{16ac5}\u{16ac6}\u{16ac7}\u{16ac8}\u{16ac9}",
    ),
    (
        "tols",
        "\u{11de0}\u{11de1}\u{11de2}\u{11de3}\u{11de4}\u{11de5}\u{11de6}\u{11de7}\u{11de8}\u{11de9}",
    ),
    (
        "vaii",
        "\u{a620}\u{a621}\u{a622}\u{a623}\u{a624}\u{a625}\u{a626}\u{a627}\u{a628}\u{a629}",
    ),
    (
        "wara",
        "\u{118e0}\u{118e1}\u{118e2}\u{118e3}\u{118e4}\u{118e5}\u{118e6}\u{118e7}\u{118e8}\u{118e9}",
    ),
    (
        "wcho",
        "\u{1e2f0}\u{1e2f1}\u{1e2f2}\u{1e2f3}\u{1e2f4}\u{1e2f5}\u{1e2f6}\u{1e2f7}\u{1e2f8}\u{1e2f9}",
    ),
];

/// Adds the digits of the numbering systems that no locale of the coverage uses: `Intl` takes every
/// numbering system with ten digits, and `supportedValuesOf` lists them.
struct AllDigitsExporter<E> {
    inner: E,
    exported: Mutex<HashSet<String>>,
}

impl<E: DataExporter> DataExporter for AllDigitsExporter<E> {
    fn put_payload(
        &self,
        marker: DataMarkerInfo,
        id: DataIdentifierBorrowed<'_>,
        payload: &DataPayload<ExportMarker>,
    ) -> Result<(), DataError> {
        if marker == DecimalDigitsV1::INFO {
            self.exported
                .lock()
                .expect("no export panics")
                .insert(id.marker_attributes.as_str().into());
        }
        self.inner.put_payload(marker, id, payload)
    }

    fn flush_singleton(
        &self,
        marker: DataMarkerInfo,
        payload: &DataPayload<ExportMarker>,
        metadata: FlushMetadata,
    ) -> Result<(), DataError> {
        self.inner.flush_singleton(marker, payload, metadata)
    }

    fn flush(&self, marker: DataMarkerInfo, metadata: FlushMetadata) -> Result<(), DataError> {
        if marker == DecimalDigitsV1::INFO {
            let exported = self.exported.lock().expect("no export panics");
            for (name, digits) in DIGITS.iter().filter(|(name, _)| !exported.contains(*name)) {
                let digits: [char; 10] = digits
                    .chars()
                    .collect::<Vec<_>>()
                    .try_into()
                    .expect("ten digits");
                let payload = DataPayload::<DecimalDigitsV1>::from_owned(digits);
                self.inner.put_payload(
                    marker,
                    DataIdentifierBorrowed::for_marker_attributes(
                        DataMarkerAttributes::from_str_or_panic(name),
                    ),
                    &<ExportMarker as UpcastDataPayload<DecimalDigitsV1>>::upcast(payload),
                )?;
            }
        }
        self.inner.flush(marker, metadata)
    }

    fn close(&mut self) -> Result<ExporterCloseMetadata, DataError> {
        self.inner.close()
    }
}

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
    } else if service == "icu_decimal" {
        Box::new(AllDigitsExporter {
            inner: exporter,
            exported: Mutex::default(),
        })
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
