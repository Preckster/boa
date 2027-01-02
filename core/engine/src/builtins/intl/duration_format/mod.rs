//! `Intl.DurationFormat`: "1 hr, 2 min, 3 sec", "1:02:03".
//!
//! The specification puts it together from `Intl.NumberFormat` and `Intl.ListFormat`, and so
//! does this: it needs no data of its own.
//!
//! More information:
//!  - [ECMAScript reference][spec]
//!  - [MDN documentation][mdn]
//!
//! [spec]: https://tc39.es/ecma402/#durationformat-objects
//! [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Global_Objects/Intl/DurationFormat

use std::cell::Cell;

use boa_gc::{Finalize, Trace};
use fixed_decimal::Decimal;
use icu_decimal::{
    DecimalFormatter, DecimalFormatterPreferences, options::DecimalFormatterOptions,
};
use icu_list::options::ListLength;
use icu_list::{ListFormatter, ListFormatterPreferences, options::ListFormatterOptions};
use icu_locale::Locale;

use crate::{
    Context, JsArgs, JsData, JsExpect, JsNativeError, JsResult, JsString, JsValue,
    builtins::{
        BuiltInBuilder, BuiltInConstructor, BuiltInObject, IntrinsicObject, OrdinaryObject,
        options::{OptionType, get_option, get_options_object},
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
    NumberFormat, Service,
    locale::{canonicalize_locale_list, filter_locales, resolve_locale},
    number_format::{IntlMathematicalValue, NumberingSystemOption},
    options::IntlOptions,
    parts::{ArrayPart, parts_to_array},
    relative_time_format::RequestInspector,
};

/// The units of a duration, the largest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Years,
    Months,
    Weeks,
    Days,
    Hours,
    Minutes,
    Seconds,
    Milliseconds,
    Microseconds,
    Nanoseconds,
}

const UNITS: [Unit; 10] = [
    Unit::Years,
    Unit::Months,
    Unit::Weeks,
    Unit::Days,
    Unit::Hours,
    Unit::Minutes,
    Unit::Seconds,
    Unit::Milliseconds,
    Unit::Microseconds,
    Unit::Nanoseconds,
];

impl Unit {
    /// The name of the property of a duration.
    const fn plural(self) -> &'static str {
        match self {
            Self::Years => "years",
            Self::Months => "months",
            Self::Weeks => "weeks",
            Self::Days => "days",
            Self::Hours => "hours",
            Self::Minutes => "minutes",
            Self::Seconds => "seconds",
            Self::Milliseconds => "milliseconds",
            Self::Microseconds => "microseconds",
            Self::Nanoseconds => "nanoseconds",
        }
    }

    /// The unit of `Intl.NumberFormat`.
    fn singular(self) -> &'static str {
        let plural = self.plural();
        &plural[..plural.len() - 1]
    }

    const fn display_property(self) -> &'static str {
        match self {
            Self::Years => "yearsDisplay",
            Self::Months => "monthsDisplay",
            Self::Weeks => "weeksDisplay",
            Self::Days => "daysDisplay",
            Self::Hours => "hoursDisplay",
            Self::Minutes => "minutesDisplay",
            Self::Seconds => "secondsDisplay",
            Self::Milliseconds => "millisecondsDisplay",
            Self::Microseconds => "microsecondsDisplay",
            Self::Nanoseconds => "nanosecondsDisplay",
        }
    }
}

/// The `style` option, of the format or of one unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Style {
    Long,
    Short,
    Narrow,
    Digital,
    Numeric,
    TwoDigit,
    /// A part of a second written as the fraction of the unit above it.
    Fractional,
}

impl Style {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Long => "long",
            Self::Short => "short",
            Self::Narrow => "narrow",
            Self::Digital => "digital",
            Self::Numeric | Self::Fractional => "numeric",
            Self::TwoDigit => "2-digit",
        }
    }

    const fn is_numeric(self) -> bool {
        matches!(self, Self::Numeric | Self::TwoDigit | Self::Fractional)
    }
}

impl OptionType for Style {
    fn from_value(value: JsValue, context: &mut Context) -> JsResult<Self> {
        match value.to_string(context)?.to_std_string_escaped().as_str() {
            "long" => Ok(Self::Long),
            "short" => Ok(Self::Short),
            "narrow" => Ok(Self::Narrow),
            "digital" => Ok(Self::Digital),
            "numeric" => Ok(Self::Numeric),
            "2-digit" => Ok(Self::TwoDigit),
            _ => Err(invalid_style()),
        }
    }
}

fn invalid_style() -> crate::JsError {
    JsNativeError::range()
        .with_message("invalid style of `Intl.DurationFormat`")
        .into()
}

/// The `…Display` options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Display {
    Auto,
    Always,
}

impl Display {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Always => "always",
        }
    }
}

impl OptionType for Display {
    fn from_value(value: JsValue, context: &mut Context) -> JsResult<Self> {
        match value.to_string(context)?.to_std_string_escaped().as_str() {
            "auto" => Ok(Self::Auto),
            "always" => Ok(Self::Always),
            _ => Err(JsNativeError::range()
                .with_message("provided string was not `auto` or `always`")
                .into()),
        }
    }
}

/// [`GetDurationUnitOptions`][spec] for every unit.
///
/// [spec]: https://tc39.es/ecma402/#sec-getdurationunitoptions
fn unit_options(
    options: &JsObject,
    base: Style,
    context: &mut Context,
) -> JsResult<[(Style, Display); 10]> {
    let mut result = [(Style::Short, Display::Auto); 10];
    let mut previous: Option<Style> = None;
    for (slot, unit) in result.iter_mut().zip(UNITS) {
        let clock = matches!(unit, Unit::Hours | Unit::Minutes | Unit::Seconds);
        let subsecond = matches!(
            unit,
            Unit::Milliseconds | Unit::Microseconds | Unit::Nanoseconds
        );
        let given: Option<Style> = get_option(options, js_string!(unit.plural()), context)?;
        // Each unit takes only some of the styles.
        match given {
            Some(Style::Digital | Style::Fractional) => return Err(invalid_style()),
            Some(Style::Numeric) if !clock && !subsecond => return Err(invalid_style()),
            Some(Style::TwoDigit) if !clock => return Err(invalid_style()),
            _ => {}
        }

        let mut display = Display::Always;
        let mut style = match given {
            Some(style) => style,
            None if base == Style::Digital => {
                if !clock {
                    display = Display::Auto;
                }
                if clock || subsecond {
                    Style::Numeric
                } else {
                    Style::Short
                }
            }
            None if previous.is_some_and(Style::is_numeric) => {
                if !matches!(unit, Unit::Minutes | Unit::Seconds) {
                    display = Display::Auto;
                }
                Style::Numeric
            }
            None => {
                display = Display::Auto;
                base
            }
        };
        if style == Style::Numeric && subsecond {
            style = Style::Fractional;
            display = Display::Auto;
        }
        let display =
            get_option(options, js_string!(unit.display_property()), context)?.unwrap_or(display);

        if display == Display::Always && style == Style::Fractional {
            return Err(JsNativeError::range()
                .with_message("a unit written as a fraction cannot always be displayed")
                .into());
        }
        if previous == Some(Style::Fractional) && style != Style::Fractional {
            return Err(invalid_style());
        }
        if matches!(previous, Some(Style::Numeric | Style::TwoDigit)) {
            if !style.is_numeric() {
                return Err(invalid_style());
            }
            if matches!(unit, Unit::Minutes | Unit::Seconds) {
                style = Style::TwoDigit;
            }
        }
        *slot = (style, display);
        // The units above the hours do not make the ones below them numbers.
        if clock || subsecond {
            previous = Some(style);
        }
    }
    Ok(result)
}

/// [`ToDurationRecord`][spec]: the ten values of a duration.
///
/// [spec]: https://tc39.es/ecma402/#sec-todurationrecord
fn duration_record(input: &JsValue, context: &mut Context) -> JsResult<[i128; 10]> {
    let Some(object) = input.as_object() else {
        if input.is_string() {
            return Err(JsNativeError::range()
                .with_message("a duration cannot be given as a string")
                .into());
        }
        return Err(JsNativeError::typ()
            .with_message("a duration must be an object")
            .into());
    };

    let mut values = [0_i128; 10];
    let mut any = false;
    let invalid = || JsNativeError::range().with_message("invalid duration");
    // The properties are read in the order of their names.
    for index in [3, 4, 8, 7, 5, 1, 9, 6, 2, 0] {
        let value = object.get(js_string!(UNITS[index].plural()), context)?;
        if value.is_undefined() {
            continue;
        }
        any = true;
        let number = value.to_number(context)?;
        // Every number that is valid is far below 2^100.
        if number.fract() != 0.0 || number.abs() >= 2_f64.powi(100) {
            return Err(invalid().into());
        }
        values[index] = number as i128;
    }
    if !any {
        return Err(JsNativeError::typ()
            .with_message("a duration needs at least one unit")
            .into());
    }

    // `IsValidDuration`.
    if values.iter().any(|v| *v > 0) && values.iter().any(|v| *v < 0) {
        return Err(invalid().into());
    }
    if values[..3].iter().any(|v| v.unsigned_abs() >= 1 << 32) {
        return Err(invalid().into());
    }
    let nanoseconds = [
        86_400_000_000_000_i128,
        3_600_000_000_000,
        60_000_000_000,
        1_000_000_000,
        1_000_000,
        1_000,
        1,
    ]
    .into_iter()
    .zip(&values[3..])
    .try_fold(0_i128, |total, (factor, value)| {
        total.checked_add(value.checked_mul(factor)?)
    });
    if nanoseconds.is_none_or(|total| total.unsigned_abs() >= (1 << 53) * 1_000_000_000) {
        return Err(invalid().into());
    }
    Ok(values)
}

/// One part of the text: the type, the text and the unit that it counts.
type Piece = (&'static str, String, Option<&'static str>);

/// The separator between hours, minutes and seconds: `timeSeparator` of CLDR 48 where it is not a
/// colon.
fn time_separator(locale: &Locale, numbering_system: &str) -> &'static str {
    let language = locale.id.language.as_str();
    let region = locale
        .id
        .region
        .as_ref()
        .map(icu_locale::subtags::Region::as_str);
    match (numbering_system, language, region) {
        ("latn", "da" | "fi" | "id" | "si" | "smn" | "su", _)
        | ("latn", "en", Some("DK" | "FI"))
        | ("latn", "sv", Some("FI"))
        | ("latn", "ms", Some("ID")) => ".",
        ("arabext", "ur" | "ug", _) => "\u{66b}",
        _ => ":",
    }
}

/// `Intl.DurationFormat` objects.
#[derive(Debug, Trace, Finalize, JsData)]
// Safety: `DurationFormat` only contains non-traceable types.
#[boa_gc(unsafe_empty_trace)]
pub(crate) struct DurationFormat {
    locale: Locale,
    numbering_system: String,
    style: Style,
    units: [(Style, Display); 10],
    fractional_digits: Option<u8>,
}

impl Service for DurationFormat {
    type LangMarker = icu_decimal::provider::DecimalSymbolsV1;

    type Preferences = DecimalFormatterPreferences;
}

impl IntrinsicObject for DurationFormat {
    fn init(realm: &Realm) {
        BuiltInBuilder::from_standard_constructor::<Self>(realm)
            .static_method(
                Self::supported_locales_of,
                js_string!("supportedLocalesOf"),
                1,
            )
            .property(
                JsSymbol::to_string_tag(),
                js_string!("Intl.DurationFormat"),
                Attribute::CONFIGURABLE,
            )
            .method(Self::format, js_string!("format"), 1)
            .method(Self::format_to_parts, js_string!("formatToParts"), 1)
            .method(Self::resolved_options, js_string!("resolvedOptions"), 0)
            .build();
    }

    fn get(intrinsics: &Intrinsics) -> JsObject {
        Self::STANDARD_CONSTRUCTOR(intrinsics.constructors()).constructor()
    }
}

impl BuiltInObject for DurationFormat {
    const NAME: JsString = StaticJsStrings::DURATION_FORMAT;
}

impl BuiltInConstructor for DurationFormat {
    const CONSTRUCTOR_ARGUMENTS: usize = 0;
    const PROTOTYPE_STORAGE_SLOTS: usize = 4;
    const CONSTRUCTOR_STORAGE_SLOTS: usize = 1;

    const STANDARD_CONSTRUCTOR: fn(&StandardConstructors) -> &StandardConstructor =
        StandardConstructors::duration_format;

    /// [`Intl.DurationFormat ( [ locales [ , options ] ] )`][spec]
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-Intl.DurationFormat
    fn constructor(
        new_target: &JsValue,
        args: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        if new_target.is_undefined() {
            return Err(JsNativeError::typ()
                .with_message("cannot call `Intl.DurationFormat` constructor without `new`")
                .into());
        }
        let prototype = get_prototype_from_constructor(
            new_target,
            StandardConstructors::duration_format,
            context,
        )?;

        let requested_locales = canonicalize_locale_list(args.get_or_undefined(0), context)?;
        let options = get_options_object(args.get_or_undefined(1))?;
        let matcher =
            get_option(&options, js_string!("localeMatcher"), context)?.unwrap_or_default();
        let numbering_system =
            get_option::<NumberingSystemOption>(&options, js_string!("numberingSystem"), context)?
                .and_then(|nu| nu.0);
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
        // The numbering system that the locale resolved to.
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

        let style = get_option(&options, js_string!("style"), context)?.unwrap_or(Style::Short);
        if style.is_numeric() {
            return Err(invalid_style());
        }
        let units = unit_options(&options, style, context)?;
        let fractional_digits =
            get_option::<f64>(&options, js_string!("fractionalDigits"), context)?
                .map(|digits| {
                    if (0.0..=9.0).contains(&digits) {
                        Ok(digits.floor() as u8)
                    } else {
                        Err(JsNativeError::range()
                            .with_message("`fractionalDigits` must be from 0 to 9"))
                    }
                })
                .transpose()?;

        Ok(JsObject::from_proto_and_data_with_shared_shape(
            context.root_shape(),
            prototype,
            Self {
                locale,
                numbering_system,
                style,
                units,
                fractional_digits,
            },
        )
        .into())
    }
}

impl DurationFormat {
    /// [`Intl.DurationFormat.supportedLocalesOf ( locales [ , options ] )`][spec]
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-Intl.DurationFormat.supportedLocalesOf
    fn supported_locales_of(
        _: &JsValue,
        args: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let requested_locales = canonicalize_locale_list(args.get_or_undefined(0), context)?;
        filter_locales::<Self>(requested_locales, args.get_or_undefined(1), context)
            .map(JsValue::from)
    }

    /// The `Intl.NumberFormat` of `options` in the locale of the duration, formatting `value`.
    fn number(
        &self,
        value: Decimal,
        options: &[(&str, JsValue)],
        context: &mut Context,
    ) -> JsResult<Vec<(&'static str, String)>> {
        let object = JsObject::with_null_proto();
        let numbering_system = JsString::from(self.numbering_system.as_str()).into();
        for (name, value) in options
            .iter()
            .chain(&[("numberingSystem", numbering_system)])
        {
            object
                .create_data_property_or_throw(JsString::from(*name), value.clone(), context)
                .js_expect("operation must not fail per the spec")?;
        }
        let locale = JsString::from(self.locale.to_string().as_str()).into();
        let mut value = IntlMathematicalValue::Finite(value);
        let formatted = NumberFormat::new(&locale, &object.into(), context)?.format(&mut value);
        Ok(formatted
            .parts
            .iter()
            .map(|part| (part.kind, formatted.text[part.start..part.end].to_owned()))
            .collect())
    }

    /// [`PartitionDurationFormatPattern`][spec]: the text in parts.
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-partitiondurationformatpattern
    fn partition(&self, duration: &[i128; 10], context: &mut Context) -> JsResult<Vec<Piece>> {
        let negative = duration.iter().any(|value| *value < 0);
        let mut sign_written = false;
        // Each element of the list: one unit, or the units of a clock joined by colons.
        let mut elements: Vec<Vec<Piece>> = Vec::new();
        // Whether the last element is a clock that the next number continues.
        let mut clock = false;

        for (index, unit) in UNITS.into_iter().enumerate() {
            let (style, display) = self.units[index];
            let mut value = duration[index];
            // The smaller units are the fraction of this one.
            let fraction = (6..9).contains(&index) && self.units[index + 1].0 == Style::Fractional;
            let mut scale = 0_i16;
            if fraction {
                for smaller in &duration[index + 1..] {
                    value = value * 1000 + smaller;
                    scale += 3;
                }
            }

            // The minutes of a clock that has hours and seconds are written though they are zero.
            let required = unit == Unit::Minutes
                && clock
                && (self.units[6].1 == Display::Always || duration[6..].iter().any(|v| *v != 0));

            if value != 0 || display == Display::Always || required {
                let mut decimal = Decimal::from(value);
                decimal.multiply_pow10(-scale);
                let mut options: Vec<(&str, JsValue)> = Vec::new();
                if sign_written {
                    options.push(("signDisplay", js_string!("never").into()));
                } else {
                    sign_written = true;
                    if value == 0 && negative {
                        decimal.set_sign(fixed_decimal::Sign::Negative);
                    }
                }
                let numeric = matches!(style, Style::Numeric | Style::TwoDigit);
                if numeric {
                    options.push(("useGrouping", false.into()));
                    if style == Style::TwoDigit {
                        options.push(("minimumIntegerDigits", 2.into()));
                    }
                } else {
                    options.push(("style", js_string!("unit").into()));
                    options.push(("unit", JsString::from(unit.singular()).into()));
                    options.push(("unitDisplay", JsString::from(style.as_str()).into()));
                }
                if fraction {
                    let (minimum, maximum) = self
                        .fractional_digits
                        .map_or((0, 9), |digits| (digits, digits));
                    options.push(("minimumFractionDigits", i32::from(minimum).into()));
                    options.push(("maximumFractionDigits", i32::from(maximum).into()));
                    options.push(("roundingMode", js_string!("trunc").into()));
                }
                let pieces = self
                    .number(decimal, &options, context)?
                    .into_iter()
                    .map(|(kind, text)| (kind, text, Some(unit.singular())));

                match elements.last_mut() {
                    Some(element) if numeric && clock => {
                        let separator = time_separator(&self.locale, &self.numbering_system);
                        element.push(("literal", separator.to_owned(), None));
                        element.extend(pieces);
                    }
                    _ => elements.push(pieces.collect()),
                }
                clock = numeric;
            }
            if fraction {
                break;
            }
        }

        // `ListFormat` with the type "unit"; the digital style takes the short list.
        let length = match self.style {
            Style::Long => ListLength::Wide,
            Style::Narrow => ListLength::Narrow,
            _ => ListLength::Short,
        };
        let list = ListFormatter::try_new_unit_with_buffer_provider(
            context.intl_provider().erased_provider(),
            ListFormatterPreferences::from(&self.locale),
            ListFormatterOptions::default().with_length(length),
        )
        .map_err(|err| JsNativeError::typ().with_message(err.to_string()))?;
        let texts: Vec<String> = elements
            .iter()
            .map(|element| element.iter().map(|piece| piece.1.as_str()).collect())
            .collect();
        let text = list.format_to_string(texts.iter());

        // What is between the elements in the text of the list are its literals.
        let mut pieces = Vec::new();
        let mut at = 0;
        for (element, part) in elements.into_iter().zip(&texts) {
            if let Some(found) = text[at..].find(part.as_str()) {
                if found > 0 {
                    pieces.push(("literal", text[at..at + found].to_owned(), None));
                }
                at += found + part.len();
            }
            pieces.extend(element);
        }
        if at < text.len() {
            pieces.push(("literal", text[at..].to_owned(), None));
        }
        Ok(pieces)
    }

    /// The pieces of the duration that is the first argument, for `method`.
    fn pieces(
        this: &JsValue,
        args: &[JsValue],
        method: &str,
        context: &mut Context,
    ) -> JsResult<Vec<Piece>> {
        let object = this.as_object();
        let object = object
            .as_ref()
            .filter(|object| object.is::<Self>())
            .ok_or_else(|| {
                JsNativeError::typ().with_message(format!(
                    "`{method}` can only be called on a `DurationFormat` object"
                ))
            })?;
        let duration = duration_record(args.get_or_undefined(0), context)?;
        // Borrowed only now: reading the duration runs the page's code, which may write to
        // the object.
        object
            .downcast_ref::<Self>()
            .js_expect("the type was checked above")?
            .partition(&duration, context)
    }

    /// [`Intl.DurationFormat.prototype.format ( duration )`][spec]
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-Intl.DurationFormat.prototype.format
    fn format(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        let text: String = Self::pieces(this, args, "format", context)?
            .into_iter()
            .map(|piece| piece.1)
            .collect();
        Ok(JsString::from(text.as_str()).into())
    }

    /// [`Intl.DurationFormat.prototype.formatToParts ( duration )`][spec]
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-Intl.DurationFormat.prototype.formatToParts
    fn format_to_parts(
        this: &JsValue,
        args: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let pieces = Self::pieces(this, args, "formatToParts", context)?;
        parts_to_array(
            pieces.iter().map(|(kind, value, unit)| ArrayPart {
                kind,
                value,
                extra: unit.map(|unit| ("unit", unit)),
            }),
            context,
        )
    }

    /// [`Intl.DurationFormat.prototype.resolvedOptions ( )`][spec]
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-Intl.DurationFormat.prototype.resolvedOptions
    fn resolved_options(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        let object = this.as_object();
        let duration_format = object
            .as_ref()
            .and_then(|object| object.downcast_ref::<Self>())
            .ok_or_else(|| {
                JsNativeError::typ().with_message(
                    "`resolvedOptions` can only be called on a `DurationFormat` object",
                )
            })?;

        let options = context
            .intrinsics()
            .templates()
            .ordinary_object()
            .create(OrdinaryObject, vec![]);
        let string = |text: &str| JsValue::from(JsString::from(text));
        let mut properties = vec![
            ("locale", string(&duration_format.locale.to_string())),
            ("numberingSystem", string(&duration_format.numbering_system)),
            ("style", string(duration_format.style.as_str())),
        ];
        for (unit, (style, display)) in UNITS.into_iter().zip(duration_format.units) {
            properties.push((unit.plural(), string(style.as_str())));
            properties.push((unit.display_property(), string(display.as_str())));
        }
        if let Some(digits) = duration_format.fractional_digits {
            properties.push(("fractionalDigits", i32::from(digits).into()));
        }
        for (name, value) in properties {
            options
                .create_data_property_or_throw(JsString::from(name), value, context)
                .js_expect("operation must not fail per the spec")?;
        }
        Ok(options.into())
    }
}

#[cfg(test)]
mod tests;
