//! What a `Locale` object says about its locale: `getCalendars`, `getCollations`, `getHourCycles`,
//! `getNumberingSystems`, `getTextInfo`, `getTimeZones`, `getWeekInfo` and `firstDayOfWeek`.
//!
//! <https://tc39.es/proposal-intl-locale-info/>

use icu_calendar::week::{WeekInformation, WeekPreferences};
use icu_collator::provider::CollationMetadataV1;
use icu_locale::{
    Direction, LanguageIdentifier, Locale as IcuLocale, LocaleDirectionality,
    extensions::unicode::{Key, Value},
    extensions_unicode_key as key,
    subtags::Region,
};
use icu_provider::DataMarkerAttributes;

use super::{Locale, validate_extension};
use crate::{
    Context, JsNativeError, JsResult, JsString, JsValue,
    builtins::{
        Array,
        intl::{COLLATIONS, date_time_format::default_numbering_system, lists},
    },
    js_string,
    object::JsObject,
};

const WEEKDAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

/// The `fw` keyword of the option `firstDayOfWeek`: `WeekdayToString`, then the check that it is a
/// Unicode locale `type`.
pub(super) fn first_day_keyword(option: &JsString) -> JsResult<Value> {
    let option = option.to_std_string_escaped();
    let day = match option.as_str() {
        "0" => "sun",
        "1" | "2" | "3" | "4" | "5" | "6" | "7" => {
            WEEKDAYS[usize::from(option.as_bytes()[0] - b'1')]
        }
        day => day,
    };
    // A `type` is one or more parts of three to eight letters and digits. `Value` takes shorter
    // ones too.
    let is_type = day.split('-').all(|part| {
        (3..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
    });
    Value::try_from_str(day)
        .ok()
        .filter(|_| is_type)
        .ok_or_else(|| {
            JsNativeError::range()
                .with_message("`firstDayOfWeek` is not a day of the week")
                .into()
        })
}

/// The text of the value of a keyword; a keyword without a value (`-u-co`) has the empty one.
pub(super) fn keyword_text(value: &Value) -> JsString {
    if value.is_empty() {
        js_string!()
    } else {
        js_string!(value.to_string())
    }
}

/// `RequireInternalSlot(loc, [[InitializedLocale]])`.
fn this_locale(this: &JsValue) -> JsResult<IcuLocale> {
    this.as_object()
        .and_then(|o| o.downcast_ref::<IcuLocale>().map(|l| l.clone()))
        .ok_or_else(|| {
            JsNativeError::typ()
                .with_message("this method can only be called on a `Locale` object")
                .into()
        })
}

fn keyword(locale: &IcuLocale, key: Key) -> Option<JsString> {
    locale
        .extensions
        .unicode
        .keywords
        .get(&key)
        .map(keyword_text)
}

fn array(values: impl IntoIterator<Item = JsString>, context: &mut Context) -> JsValue {
    Array::create_array_from_list(values.into_iter().map(JsValue::from), context).into()
}

fn object(
    properties: impl IntoIterator<Item = (JsString, JsValue)>,
    context: &mut Context,
) -> JsResult<JsValue> {
    let object = JsObject::with_object_proto(context.intrinsics());
    for (name, value) in properties {
        object.create_data_property_or_throw(name, value, context)?;
    }
    Ok(object.into())
}

fn maximized(locale: &IcuLocale, context: &mut Context) -> JsResult<LanguageIdentifier> {
    let mut id = locale.id.clone();
    context.intl_provider().locale_expander()?.maximize(&mut id);
    Ok(id)
}

/// The region whose customs the locale follows: that of `-u-rg`, else the region subtag, else that
/// of `-u-sd`, else the likely one, else the world.
fn region_of(locale: &IcuLocale, context: &mut Context) -> JsResult<Region> {
    // The value of `rg` and `sd` is a region followed by a subdivision (`gbzzzz`, `gbeng`).
    let subdivision = |key| {
        let value = locale.extensions.unicode.keywords.get(&key)?.to_string();
        let length = if value.starts_with(|c: char| c.is_ascii_digit()) {
            3
        } else {
            2
        };
        Region::try_from_str(value.get(..length)?).ok()
    };
    if let Some(region) = subdivision(key!("rg"))
        .or(locale.id.region)
        .or_else(|| subdivision(key!("sd")))
    {
        return Ok(region);
    }
    Ok(maximized(locale, context)?
        .region
        .unwrap_or(icu_locale::subtags::region!("001")))
}

/// The value of `key` in the pairs sorted by their first parts.
fn lookup<T: Copy>(table: &[(&str, T)], key: &str) -> Option<T> {
    table
        .binary_search_by(|(k, _)| (*k).cmp(key))
        .ok()
        .map(|i| table[i].1)
}

impl Locale {
    /// `get Intl.Locale.prototype.firstDayOfWeek`
    pub(super) fn first_day_of_week(
        this: &JsValue,
        _: &[JsValue],
        _: &mut Context,
    ) -> JsResult<JsValue> {
        Ok(keyword(&this_locale(this)?, key!("fw"))
            .map(JsValue::from)
            .unwrap_or_default())
    }

    /// `Intl.Locale.prototype.getCalendars ( )`
    pub(super) fn get_calendars(
        this: &JsValue,
        _: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let locale = this_locale(this)?;
        if let Some(calendar) = keyword(&locale, key!("ca")) {
            return Ok(array([calendar], context));
        }
        let region = region_of(&locale, context)?;
        let calendars =
            lookup(lists::CALENDAR_PREFERENCES, region.as_str()).unwrap_or(&["gregory"]);
        Ok(array(calendars.iter().map(|&c| js_string!(c)), context))
    }

    /// `Intl.Locale.prototype.getCollations ( )`
    pub(super) fn get_collations(
        this: &JsValue,
        _: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let locale = this_locale(this)?;
        if let Some(collation) = keyword(&locale, key!("co")) {
            return Ok(array([collation], context));
        }
        let collations: Vec<_> = COLLATIONS
            .iter()
            .filter(|&&collation| {
                // Those two are the root's, so every locale has them.
                collation == "emoji"
                    || collation == "eor"
                    || validate_extension::<CollationMetadataV1>(
                        &locale.id,
                        DataMarkerAttributes::from_str_or_panic(collation),
                        context.intl_provider(),
                    )
            })
            .map(|&collation| js_string!(collation))
            .collect();
        Ok(array(collations, context))
    }

    /// `Intl.Locale.prototype.getHourCycles ( )`
    pub(super) fn get_hour_cycles(
        this: &JsValue,
        _: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let locale = this_locale(this)?;
        if let Some(hour_cycle) = keyword(&locale, key!("hc")) {
            return Ok(array([hour_cycle], context));
        }
        let region = region_of(&locale, context)?;
        let language = format!("{}_{region}", locale.id.language);
        let hour_cycle = lookup(lists::HOUR_CYCLES, &language)
            .or_else(|| lookup(lists::HOUR_CYCLES, region.as_str()))
            .unwrap_or("h23");
        Ok(array([js_string!(hour_cycle)], context))
    }

    /// `Intl.Locale.prototype.getNumberingSystems ( )`
    pub(super) fn get_numbering_systems(
        this: &JsValue,
        _: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let locale = this_locale(this)?;
        let system = keyword(&locale, key!("nu")).unwrap_or_else(|| {
            default_numbering_system(&locale, context.intl_provider())
                .map_or_else(|| js_string!("latn"), |nu| js_string!(nu.as_str()))
        });
        Ok(array([system], context))
    }

    /// `Intl.Locale.prototype.getTextInfo ( )`
    pub(super) fn get_text_info(
        this: &JsValue,
        _: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let locale = this_locale(this)?;
        let id = maximized(&locale, context)?;
        // `Zzzz` is the unknown script: the likely one of the language does not stand in for it.
        let direction = if locale.id.script.is_some_and(|s| s.as_str() == "Zzzz") {
            None
        } else {
            LocaleDirectionality::try_new_extended_with_buffer_provider(
                context.intl_provider().erased_provider(),
            )
            .map_err(|_| JsNativeError::typ().with_message("no data for the direction of text"))?
            // The direction is that of the likely script, as `maximize` gives it.
            .get(&id)
        };
        let direction = match direction {
            Some(Direction::LeftToRight) => js_string!("ltr").into(),
            Some(Direction::RightToLeft) => js_string!("rtl").into(),
            _ => JsValue::undefined(),
        };
        object([(js_string!("direction"), direction)], context)
    }

    /// `Intl.Locale.prototype.getTimeZones ( )`
    pub(super) fn get_time_zones(
        this: &JsValue,
        _: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let Some(region) = this_locale(this)?.id.region else {
            return Ok(JsValue::undefined());
        };
        let zones = lists::REGION_TIME_ZONES
            .iter()
            .filter(|(r, _)| *r == region.as_str())
            .map(|&(_, zone)| js_string!(zone));
        Ok(array(zones, context))
    }

    /// `Intl.Locale.prototype.getWeekInfo ( )`
    pub(super) fn get_week_info(
        this: &JsValue,
        _: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let locale = this_locale(this)?;
        let mut regional = IcuLocale::UNKNOWN;
        regional.id.region = Some(region_of(&locale, context)?);
        let info = WeekInformation::try_new_with_buffer_provider(
            context.intl_provider().erased_provider(),
            WeekPreferences::from(&regional),
        )
        .map_err(|_| JsNativeError::typ().with_message("no data for the week"))?;

        // Monday is 1 and Sunday 7, in ICU4X as in ECMA-402.
        let first_day = locale
            .extensions
            .unicode
            .keywords
            .get(&key!("fw"))
            .map(ToString::to_string)
            .and_then(|fw| WEEKDAYS.iter().position(|day| *day == fw))
            .map_or(info.first_weekday as usize, |i| i + 1);
        let mut weekend: Vec<_> = info.weekend().map(|day| day as u8).collect();
        weekend.sort_unstable();
        let weekend =
            Array::create_array_from_list(weekend.into_iter().map(JsValue::from), context);
        object(
            [
                (js_string!("firstDay"), JsValue::from(first_day)),
                (js_string!("weekend"), weekend.into()),
            ],
            context,
        )
    }
}
