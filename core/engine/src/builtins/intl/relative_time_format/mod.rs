//! `Intl.RelativeTimeFormat`: "in 3 days", "yesterday", "2 hours ago".
//!
//! More information:
//!  - [ECMAScript reference][spec]
//!  - [MDN documentation][mdn]
//!
//! [spec]: https://tc39.es/ecma402/#relativetimeformat-objects
//! [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Global_Objects/Intl/RelativeTimeFormat

use std::cell::Cell;

use boa_gc::{Finalize, Trace};
use fixed_decimal::{Decimal, FloatPrecision, Sign};
use icu_decimal::{
    DecimalFormatter, DecimalFormatterPreferences, options::DecimalFormatterOptions,
    provider::DecimalDigitsV1,
};
use icu_experimental::relativetime::{
    RelativeTimeFormatter, RelativeTimeFormatterOptions, RelativeTimeFormatterPreferences,
    options::Numeric, provider::LongDayRelativeV1,
};
use icu_locale::Locale;
use icu_provider::{
    DataError, DataMarker, DataMarkerAttributes, DataMarkerInfo, DataRequest, DataResponse,
    DynamicDataProvider,
    buf::{BufferMarker, BufferProvider},
};
use writeable::Writeable;

use crate::{
    Context, JsArgs, JsData, JsExpect, JsNativeError, JsResult, JsString, JsValue,
    builtins::{
        BuiltInBuilder, BuiltInConstructor, BuiltInObject, IntrinsicObject, OrdinaryObject,
        options::{OptionType, get_option},
    },
    context::intrinsics::{Intrinsics, StandardConstructor, StandardConstructors},
    js_string,
    object::{JsObject, internal_methods::get_prototype_from_constructor},
    property::Attribute,
    realm::Realm,
    string::StaticJsStrings,
    symbol::JsSymbol,
};

use super::{
    Service,
    locale::{canonicalize_locale_list, filter_locales, resolve_locale},
    number_format::NumberingSystemOption,
    options::{IntlOptions, coerce_options_to_object},
    parts::{ArrayPart, PartsBuffer, parts_to_array},
};

/// The `style` option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Style {
    #[default]
    Long,
    Short,
    Narrow,
}

impl Style {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Long => "long",
            Self::Short => "short",
            Self::Narrow => "narrow",
        }
    }
}

impl OptionType for Style {
    fn from_value(value: JsValue, context: &mut Context) -> JsResult<Self> {
        match value.to_string(context)?.to_std_string_escaped().as_str() {
            "long" => Ok(Self::Long),
            "short" => Ok(Self::Short),
            "narrow" => Ok(Self::Narrow),
            _ => Err(JsNativeError::range()
                .with_message("provided string was not `long`, `short` or `narrow`")
                .into()),
        }
    }
}

/// The `numeric` option of ECMA-402, as ICU4X has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NumericOption(Numeric);

impl Default for NumericOption {
    fn default() -> Self {
        Self(Numeric::Always)
    }
}

impl OptionType for NumericOption {
    fn from_value(value: JsValue, context: &mut Context) -> JsResult<Self> {
        match value.to_string(context)?.to_std_string_escaped().as_str() {
            "always" => Ok(Self(Numeric::Always)),
            "auto" => Ok(Self(Numeric::Auto)),
            _ => Err(JsNativeError::range()
                .with_message("provided string was not `always` or `auto`")
                .into()),
        }
    }
}

/// The units of `Intl.RelativeTimeFormat` (`SingularRelativeTimeUnit`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

impl Unit {
    /// [`SingularRelativeTimeUnit ( unit )`][spec]: the unit or its plural.
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-singularrelativetimeunit
    fn parse(unit: &str) -> Option<Self> {
        Some(match unit {
            "second" | "seconds" => Self::Second,
            "minute" | "minutes" => Self::Minute,
            "hour" | "hours" => Self::Hour,
            "day" | "days" => Self::Day,
            "week" | "weeks" => Self::Week,
            "month" | "months" => Self::Month,
            "quarter" | "quarters" => Self::Quarter,
            "year" | "years" => Self::Year,
            _ => return None,
        })
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Second => "second",
            Self::Minute => "minute",
            Self::Hour => "hour",
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Quarter => "quarter",
            Self::Year => "year",
        }
    }
}

/// The formatter of the unit and the style: ICU4X has one constructor for each of the 24.
fn formatter(
    unit: Unit,
    style: Style,
    prefs: RelativeTimeFormatterPreferences,
    options: RelativeTimeFormatterOptions,
    provider: &(impl BufferProvider + ?Sized),
) -> Result<RelativeTimeFormatter, DataError> {
    use RelativeTimeFormatter as F;
    use Style::{Long, Narrow, Short};
    use Unit::{Day, Hour, Minute, Month, Quarter, Second, Week, Year};
    match (style, unit) {
        (Long, Second) => F::try_new_long_second_with_buffer_provider(provider, prefs, options),
        (Short, Second) => F::try_new_short_second_with_buffer_provider(provider, prefs, options),
        (Narrow, Second) => F::try_new_narrow_second_with_buffer_provider(provider, prefs, options),
        (Long, Minute) => F::try_new_long_minute_with_buffer_provider(provider, prefs, options),
        (Short, Minute) => F::try_new_short_minute_with_buffer_provider(provider, prefs, options),
        (Narrow, Minute) => F::try_new_narrow_minute_with_buffer_provider(provider, prefs, options),
        (Long, Hour) => F::try_new_long_hour_with_buffer_provider(provider, prefs, options),
        (Short, Hour) => F::try_new_short_hour_with_buffer_provider(provider, prefs, options),
        (Narrow, Hour) => F::try_new_narrow_hour_with_buffer_provider(provider, prefs, options),
        (Long, Day) => F::try_new_long_day_with_buffer_provider(provider, prefs, options),
        (Short, Day) => F::try_new_short_day_with_buffer_provider(provider, prefs, options),
        (Narrow, Day) => F::try_new_narrow_day_with_buffer_provider(provider, prefs, options),
        (Long, Week) => F::try_new_long_week_with_buffer_provider(provider, prefs, options),
        (Short, Week) => F::try_new_short_week_with_buffer_provider(provider, prefs, options),
        (Narrow, Week) => F::try_new_narrow_week_with_buffer_provider(provider, prefs, options),
        (Long, Month) => F::try_new_long_month_with_buffer_provider(provider, prefs, options),
        (Short, Month) => F::try_new_short_month_with_buffer_provider(provider, prefs, options),
        (Narrow, Month) => F::try_new_narrow_month_with_buffer_provider(provider, prefs, options),
        (Long, Quarter) => F::try_new_long_quarter_with_buffer_provider(provider, prefs, options),
        (Short, Quarter) => F::try_new_short_quarter_with_buffer_provider(provider, prefs, options),
        (Narrow, Quarter) => {
            F::try_new_narrow_quarter_with_buffer_provider(provider, prefs, options)
        }
        (Long, Year) => F::try_new_long_year_with_buffer_provider(provider, prefs, options),
        (Short, Year) => F::try_new_short_year_with_buffer_provider(provider, prefs, options),
        (Narrow, Year) => F::try_new_narrow_year_with_buffer_provider(provider, prefs, options),
    }
}

/// `Intl.RelativeTimeFormat` objects.
#[derive(Debug, Trace, Finalize, JsData)]
// Safety: `RelativeTimeFormat` only contains non-traceable types.
#[boa_gc(unsafe_empty_trace)]
pub(crate) struct RelativeTimeFormat {
    locale: Locale,
    style: Style,
    numeric: NumericOption,
    numbering_system: String,
    /// The locale with the numbering system that came from the options, which `locale` leaves out.
    preferences: RelativeTimeFormatterPreferences,
}

impl Service for RelativeTimeFormat {
    type LangMarker = LongDayRelativeV1;

    type Preferences = DecimalFormatterPreferences;
}

/// Notes the numbering system that the provider is asked the digits of.
pub(super) struct RequestInspector<'a> {
    pub(super) inner: &'a dyn DynamicDataProvider<BufferMarker>,
    pub(super) nu: Cell<Option<Box<DataMarkerAttributes>>>,
}

impl DynamicDataProvider<BufferMarker> for RequestInspector<'_> {
    fn load_data(
        &self,
        marker: DataMarkerInfo,
        req: DataRequest<'_>,
    ) -> Result<DataResponse<BufferMarker>, DataError> {
        if marker.id == DecimalDigitsV1::INFO.id {
            self.nu.set(Some(req.id.marker_attributes.to_owned()));
        }
        self.inner.load_data(marker, req)
    }
}

impl IntrinsicObject for RelativeTimeFormat {
    fn init(realm: &Realm) {
        BuiltInBuilder::from_standard_constructor::<Self>(realm)
            .static_method(
                Self::supported_locales_of,
                js_string!("supportedLocalesOf"),
                1,
            )
            .property(
                JsSymbol::to_string_tag(),
                js_string!("Intl.RelativeTimeFormat"),
                Attribute::CONFIGURABLE,
            )
            .method(Self::format, js_string!("format"), 2)
            .method(Self::format_to_parts, js_string!("formatToParts"), 2)
            .method(Self::resolved_options, js_string!("resolvedOptions"), 0)
            .build();
    }

    fn get(intrinsics: &Intrinsics) -> JsObject {
        Self::STANDARD_CONSTRUCTOR(intrinsics.constructors()).constructor()
    }
}

impl BuiltInObject for RelativeTimeFormat {
    const NAME: JsString = StaticJsStrings::RELATIVE_TIME_FORMAT;
}

impl BuiltInConstructor for RelativeTimeFormat {
    const CONSTRUCTOR_ARGUMENTS: usize = 0;
    const PROTOTYPE_STORAGE_SLOTS: usize = 4;
    const CONSTRUCTOR_STORAGE_SLOTS: usize = 1;

    const STANDARD_CONSTRUCTOR: fn(&StandardConstructors) -> &StandardConstructor =
        StandardConstructors::relative_time_format;

    /// [`Intl.RelativeTimeFormat ( [ locales [ , options ] ] )`][spec]
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-intl.relativetimeformat
    fn constructor(
        new_target: &JsValue,
        args: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        // 1. If NewTarget is undefined, throw a TypeError exception.
        if new_target.is_undefined() {
            return Err(JsNativeError::typ()
                .with_message("cannot call `Intl.RelativeTimeFormat` constructor without `new`")
                .into());
        }

        // 3. Let requestedLocales be ? CanonicalizeLocaleList(locales).
        let requested_locales = canonicalize_locale_list(args.get_or_undefined(0), context)?;

        // 4. Set options to ? CoerceOptionsToObject(options).
        let options = coerce_options_to_object(args.get_or_undefined(1), context)?;

        // 6. Let matcher be ? GetOption(options, "localeMatcher", string, « "lookup", "best fit" », "best fit").
        let matcher =
            get_option(&options, js_string!("localeMatcher"), context)?.unwrap_or_default();

        // 8. Let numberingSystem be ? GetOption(options, "numberingSystem", string, empty, undefined).
        // 9. If numberingSystem is not undefined, then
        //     a. If numberingSystem cannot be matched by the type Unicode locale nonterminal, throw a RangeError exception.
        let numbering_system =
            get_option::<NumberingSystemOption>(&options, js_string!("numberingSystem"), context)?
                .and_then(|nu| nu.0);

        // 11. Let r be ResolveLocale(%Intl.RelativeTimeFormat%.[[AvailableLocales]], requestedLocales, opt, %Intl.RelativeTimeFormat%.[[RelevantExtensionKeys]], localeData).
        let mut intl_options = IntlOptions {
            matcher,
            preferences: {
                let mut prefs = DecimalFormatterPreferences::default();
                prefs.numbering_system = numbering_system;
                prefs
            },
        };
        let locale = resolve_locale::<Self>(
            requested_locales,
            &mut intl_options,
            context.intl_provider(),
        )?;
        let mut preferences = RelativeTimeFormatterPreferences::default();
        preferences.locale_preferences = intl_options.preferences.locale_preferences;
        preferences.numbering_system = intl_options.preferences.numbering_system;

        // 15. Let style be ? GetOption(options, "style", string, « "long", "short", "narrow" », "long").
        let style = get_option(&options, js_string!("style"), context)?.unwrap_or_default();

        // 17. Let numeric be ? GetOption(options, "numeric", string, « "always", "auto" », "always").
        let numeric = get_option(&options, js_string!("numeric"), context)?.unwrap_or_default();

        // The numbering system that the locale resolved to, which the provider tells when it is asked
        // for the digits.
        let inspector = RequestInspector {
            inner: context.intl_provider().erased_provider(),
            nu: Cell::new(None),
        };
        DecimalFormatter::try_new_with_buffer_provider(
            &inspector,
            intl_options.preferences,
            DecimalFormatterOptions::default(),
        )
        .map_err(|err| JsNativeError::typ().with_message(err.to_string()))?;
        let numbering_system = inspector
            .nu
            .into_inner()
            .map_or_else(|| "latn".to_owned(), |nu| nu.as_str().to_owned());

        // 2. Let relativeTimeFormat be ? OrdinaryCreateFromConstructor(NewTarget, "%Intl.RelativeTimeFormat.prototype%", ...).
        let prototype = get_prototype_from_constructor(
            new_target,
            StandardConstructors::relative_time_format,
            context,
        )?;
        let object = JsObject::from_proto_and_data_with_shared_shape(
            context.root_shape(),
            prototype,
            Self {
                locale,
                style,
                numeric,
                numbering_system,
                preferences,
            },
        );

        // 20. Return relativeTimeFormat.
        Ok(object.into())
    }
}

/// The text of a formatted time, its parts (the type and the bytes `start..end` of each) and the unit.
type Partition = (String, Vec<(&'static str, usize, usize)>, Unit);

impl RelativeTimeFormat {
    /// [`Intl.RelativeTimeFormat.supportedLocalesOf ( locales [ , options ] )`][spec]
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-Intl.RelativeTimeFormat.supportedLocalesOf
    fn supported_locales_of(
        _: &JsValue,
        args: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let requested_locales = canonicalize_locale_list(args.get_or_undefined(0), context)?;
        filter_locales::<Self>(requested_locales, args.get_or_undefined(1), context)
            .map(JsValue::from)
    }

    /// The text and the parts of `value` and `unit`, from the arguments of `format` and
    /// `formatToParts`.
    fn partition(
        this: &JsValue,
        args: &[JsValue],
        method: &str,
        context: &mut Context,
    ) -> JsResult<Partition> {
        // 1. Let relativeTimeFormat be the this value.
        // 2. Perform ? RequireInternalSlot(relativeTimeFormat, [[InitializedRelativeTimeFormat]]).
        let rtf = this
            .as_object()
            .and_then(|object| object.downcast::<Self>().ok())
            .ok_or_else(|| {
                JsNativeError::typ().with_message(format!(
                    "`{method}` can only be called on a `RelativeTimeFormat` object"
                ))
            })?;

        // 3. Let value be ? ToNumber(value).
        let value = args.get_or_undefined(0).to_number(context)?;
        // 4. Let unit be ? ToString(unit).
        let unit = args.get_or_undefined(1).to_string(context)?;
        // Borrowed only now: the conversions run the script's code, which may write to `this`.
        let rtf = rtf.borrow();
        let rtf = rtf.data();
        // 1. If value is not finite, throw a RangeError exception.
        if !value.is_finite() {
            return Err(JsNativeError::range()
                .with_message("`value` must be a finite number")
                .into());
        }
        // 2. Let unit be ? SingularRelativeTimeUnit(unit).
        let unit = Unit::parse(&unit.to_std_string_escaped()).ok_or_else(|| {
            JsNativeError::range().with_message("`unit` is not a unit of `RelativeTimeFormat`")
        })?;

        // The number is formatted with at most three fraction digits, as `Intl.NumberFormat` does.
        let mut rounded = Decimal::try_from_f64(value, FloatPrecision::RoundTrip)
            .map_err(|err| JsNativeError::range().with_message(err.to_string()))?
            .rounded(-3)
            .to_string();
        if rounded.contains('.') {
            rounded.truncate(rounded.trim_end_matches('0').trim_end_matches('.').len());
        }
        let decimal = Decimal::try_from_str(&rounded)
            .map_err(|err| JsNativeError::range().with_message(err.to_string()))?;

        let prefs = rtf.preferences;
        let provider = context.intl_provider().erased_provider();
        let formatter = formatter(
            unit,
            rtf.style,
            prefs,
            RelativeTimeFormatterOptions {
                numeric: rtf.numeric.0,
            },
            provider,
        )
        .map_err(|err| JsNativeError::typ().with_message(err.to_string()))?;

        let mut buffer = PartsBuffer {
            keep_narrow_spaces: true,
            ..PartsBuffer::default()
        };
        // Writing to a `String` does not fail.
        let _unused = formatter
            .format(decimal.clone())
            .write_to_parts(&mut buffer);
        let text = buffer.text;

        // The text of a special form (`yesterday`) is one literal.
        if buffer
            .spans
            .iter()
            .any(|span| span.part.category == "relativetime")
        {
            let end = text.len();
            return Ok((text, vec![("literal", 0, end)], unit));
        }

        // ICU4X does not annotate the number in the pattern: format it alone, as the formatter
        // did, and find it in the text.
        let digits = DecimalFormatter::try_new_with_buffer_provider(
            provider,
            (&prefs).into(),
            DecimalFormatterOptions::default(),
        )
        .map_err(|err| JsNativeError::typ().with_message(err.to_string()))?;
        let mut number = PartsBuffer {
            keep_narrow_spaces: true,
            ..PartsBuffer::default()
        };
        let _unused = digits
            .format(&decimal.with_sign(Sign::None))
            .write_to_parts(&mut number);

        let mut parts = Vec::new();
        match text.find(&number.text) {
            Some(at) if !number.text.is_empty() => {
                if at > 0 {
                    parts.push(("literal", 0, at));
                }
                for (start, end, part) in number.pieces(&["decimal"]) {
                    parts.push((
                        part.map_or("literal", |part| part.value),
                        at + start,
                        at + end,
                    ));
                }
                let after = at + number.text.len();
                if after < text.len() {
                    parts.push(("literal", after, text.len()));
                }
            }
            _ => parts.push(("literal", 0, text.len())),
        }
        Ok((text, parts, unit))
    }

    /// [`Intl.RelativeTimeFormat.prototype.format ( value, unit )`][spec]
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-Intl.RelativeTimeFormat.prototype.format
    fn format(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        let (text, _, _) = Self::partition(this, args, "format", context)?;
        Ok(JsString::from(text.as_str()).into())
    }

    /// [`Intl.RelativeTimeFormat.prototype.formatToParts ( value, unit )`][spec]
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-Intl.RelativeTimeFormat.prototype.formatToParts
    fn format_to_parts(
        this: &JsValue,
        args: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let (text, parts, unit) = Self::partition(this, args, "formatToParts", context)?;
        let parts: Vec<ArrayPart<'_>> = parts
            .into_iter()
            .map(|(kind, start, end)| ArrayPart {
                kind,
                value: &text[start..end],
                // The parts of the number say which unit they count.
                extra: (kind != "literal").then_some(("unit", unit.as_str())),
            })
            .collect();
        parts_to_array(parts, context)
    }

    /// [`Intl.RelativeTimeFormat.prototype.resolvedOptions ( )`][spec]
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-Intl.RelativeTimeFormat.prototype.resolvedOptions
    fn resolved_options(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        let object = this.as_object();
        let rtf = object
            .as_ref()
            .and_then(|object| object.downcast_ref::<Self>())
            .ok_or_else(|| {
                JsNativeError::typ().with_message(
                    "`resolvedOptions` can only be called on a `RelativeTimeFormat` object",
                )
            })?;

        let options = context
            .intrinsics()
            .templates()
            .ordinary_object()
            .create(OrdinaryObject, vec![]);
        let numeric = match rtf.numeric.0 {
            Numeric::Always => "always",
            Numeric::Auto => "auto",
        };
        for (name, value) in [
            ("locale", rtf.locale.to_string()),
            ("style", rtf.style.as_str().to_owned()),
            ("numeric", numeric.to_owned()),
            ("numberingSystem", rtf.numbering_system.clone()),
        ] {
            options
                .create_data_property_or_throw(js_string!(name), js_string!(value), context)
                .js_expect("operation must not fail per the spec")?;
        }
        Ok(options.into())
    }
}

#[cfg(test)]
mod tests;
