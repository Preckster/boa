//! The name of the time zone in what `Date.prototype.toString` and `toTimeString` write
//! (`Coordinated Universal Time`, `Central European Summer Time`), in the default locale.

use super::utils::{
    MS_PER_SECOND, date_from_time, hour_from_time, min_from_time, month_from_time, sec_from_time,
    year_from_time,
};
use crate::{Context, JsString};
use icu_datetime::{
    NoCalendarFormatter,
    fieldsets::zone::SpecificLong,
    input::{Date, DateTime, Time, TimeZone, UtcOffset},
};
use icu_time::zone::IanaParser;
use timezone_provider::provider::TimeZoneId;
use writeable::Writeable;

/// What is needed to name the default time zone. A context makes it once.
pub(crate) struct ZoneNames {
    zone: TimeZone,
    id: TimeZoneId,
    formatter: NoCalendarFormatter<SpecificLong>,
}

impl ZoneNames {
    fn new(context: &Context) -> Option<Self> {
        let intl = context.intl_provider();
        let provider = intl.erased_provider();
        let name = intl.default_time_zone();
        Some(Self {
            zone: IanaParser::try_new_with_buffer_provider(provider)
                .ok()?
                .as_borrowed()
                .parse(name),
            id: context.timezone_provider().get(name.as_bytes()).ok()?,
            formatter: NoCalendarFormatter::try_new_with_buffer_provider(
                provider,
                (&intl.default_locale().ok()?).into(),
                SpecificLong,
            )
            .ok()?,
        })
    }
}

/// The name of the default time zone at the time `tv`, where the local time is `offset` seconds
/// before UTC.
///
/// The offset comes from the host's hooks and the zone from `ContextBuilder::default_time_zone`. A
/// host that has not said its zone has UTC there: where the two do not agree the zone is not known,
/// and a text without a name is right where one with a wrong name is not.
pub(super) fn time_zone_name(tv: f64, offset: i32, context: &Context) -> Option<JsString> {
    let names = context
        .intl_provider()
        .zone_names(|| ZoneNames::new(context))?;
    #[allow(clippy::cast_possible_truncation)]
    let nanoseconds = tv as i128 * 1_000_000;
    let of_zone = context
        .timezone_provider()
        .transition_nanoseconds_for_utc_epoch_nanoseconds(names.id, nanoseconds)
        .ok()?;
    if of_zone.0 != i64::from(offset) {
        return None;
    }

    let t = tv + f64::from(offset) * MS_PER_SECOND;
    let local = DateTime {
        date: Date::try_new_iso(year_from_time(t), month_from_time(t) + 1, date_from_time(t))
            .ok()?,
        time: Time::try_new(hour_from_time(t), min_from_time(t), sec_from_time(t), 0).ok()?,
    };
    let zone = names
        .zone
        .with_offset(UtcOffset::try_from_seconds(offset).ok())
        .at_date_time_iso(local);
    let name = names.formatter.format(&zone).write_to_string().into_owned();
    Some(JsString::from(name.as_str()))
}
