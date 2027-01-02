use std::cell::Cell;

use boa_gc::{Finalize, Trace, custom_trace};
use fixed_decimal::{
    CompactDecimal, Decimal, FloatPrecision, Sign, SignDisplay, SignedRoundingMode,
    UnsignedRoundingMode,
};
use icu_decimal::{
    DecimalFormatter, DecimalFormatterPreferences,
    options::{DecimalFormatterOptions, GroupingStrategy},
    preferences::NumberingSystem,
    provider::{DecimalDigitsV1, DecimalSymbolsV1},
};

use icu_experimental::compactdecimal::{
    CompactDecimalFormatter, CompactDecimalFormatterPreferences,
};
use icu_locale::{Locale, extensions::unicode::Value};
use icu_provider::{DataMarker, DataMarkerAttributes, DynamicDataProvider, buf::BufferMarker};
use num_bigint::BigInt;
use num_traits::Num;
use writeable::Writeable;

use super::{
    Service, ServicePreferences,
    locale::{canonicalize_locale_list, filter_locales, resolve_locale},
    options::{IntlOptions, coerce_options_to_object},
    parts::{ArrayPart, PartsBuffer, parts_to_array},
};
use crate::{
    Context, JsArgs, JsData, JsNativeError, JsObject, JsResult, JsString, JsSymbol, JsValue,
    NativeFunction,
    builtins::{
        BuiltInConstructor, BuiltInObject, IntrinsicObject, builder::BuiltInBuilder,
        options::get_option,
    },
    context::intrinsics::{Intrinsics, StandardConstructor, StandardConstructors},
    js_string,
    object::{
        FunctionObjectBuilder, JsFunction, ObjectInitializer,
        internal_methods::get_prototype_from_constructor,
    },
    property::{Attribute, PropertyDescriptor},
    realm::Realm,
    string::StaticJsStrings,
    value::PreferredType,
};
use crate::{js_error, value::JsVariant};

mod options;
pub(super) use options::NumberingSystemOption;
pub(super) use options::SANCTIONED_UNITS;
pub(crate) use options::*;

#[cfg(test)]
mod tests;

mod currency_digits;
mod non_finite;
pub(crate) use non_finite::NonFinite;
mod patterns;
mod range;
mod styled;
pub(crate) use styled::FormattedNumber;
use styled::{NumberPart, StyleFormatter};

#[derive(Debug)]
enum Formatter {
    Standard(DecimalFormatter),
    Scientific(DecimalFormatter),
    Engineering(DecimalFormatter),
    Compact {
        // Boxed: on ICU4X 2.1 this formatter is several times the size of the others.
        inner: Box<CompactDecimalFormatter>,
        display: CompactDisplay,
    },
}

impl Formatter {
    /// The number as text and parts. `exponent` is the power of ten that [`Self::exponent`] took
    /// out of the number; the compact notation writes its name.
    fn format(&self, decimal: &Decimal, exponent: i16) -> FormattedNumber {
        match self {
            Formatter::Standard(fmt) | Formatter::Scientific(fmt) | Formatter::Engineering(fmt) => {
                let mut buffer = PartsBuffer {
                    keep_narrow_spaces: true,
                    ..PartsBuffer::default()
                };
                // Writing to a `String` does not fail.
                let _unused = fmt.format(decimal).write_to_parts(&mut buffer);
                let parts = buffer
                    .pieces(&["decimal"])
                    .into_iter()
                    .map(|(start, end, part)| NumberPart {
                        start,
                        end,
                        kind: part.map_or("literal", |part| part.value),
                    })
                    .collect();
                FormattedNumber {
                    text: buffer.text,
                    parts,
                }
            }
            Formatter::Compact { inner, .. } => {
                // ICU4X does not annotate the parts of the compact notation.
                // The number is rounded already: `format_fixed_decimal` would round it again, in
                // its own way (`0.16` to `0`).
                let compact = CompactDecimal::from_significand_and_exponent(
                    decimal.clone(),
                    u8::try_from(exponent).unwrap_or(0),
                );
                let text = match inner.format_compact_decimal(&compact) {
                    Ok(formatted) => formatted.write_to_string().into_owned(),
                    // Rounding left a number that has another compact name.
                    Err(_) => {
                        let mut whole = decimal.clone();
                        whole.multiply_pow10(exponent);
                        inner
                            .format_fixed_decimal(&whole)
                            .write_to_string()
                            .into_owned()
                    }
                };
                let parts = compact_parts(&text, decimal);
                FormattedNumber { text, parts }
            }
        }
    }
}

impl Formatter {
    /// The power of ten that `scientific`, `engineering` and `compact` notation take out of the
    /// number: [`ComputeExponent ( numberFormat, x )`][spec].
    ///
    /// `None` in the standard notation.
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-computeexponent
    fn exponent(&self, number: &Decimal, digit_options: &DigitFormatOptions) -> Option<i16> {
        if matches!(self, Formatter::Standard(_)) {
            return None;
        }
        if number.is_zero() {
            return Some(0);
        }
        let of_magnitude = |magnitude: i16| match self {
            Formatter::Standard(_) => 0,
            Formatter::Scientific(_) => magnitude,
            Formatter::Engineering(_) => magnitude.div_euclid(3).saturating_mul(3),
            Formatter::Compact { inner, .. } => {
                i16::from(inner.compact_exponent_for_magnitude(magnitude))
            }
        };
        let magnitude = number.nonzero_magnitude_start();
        let exponent = of_magnitude(magnitude);

        // Rounding can carry into one more digit: 9.9999 is 10, which is written `1E1`.
        let mut rounded = number.clone();
        rounded.multiply_pow10(exponent.saturating_neg());
        digit_options.format_fixed_decimal(&mut rounded);
        if !rounded.is_zero()
            && rounded.nonzero_magnitude_start() != magnitude.saturating_sub(exponent)
        {
            return Some(of_magnitude(magnitude.saturating_add(1)));
        }
        Some(exponent)
    }

    /// What `scientific` and `engineering` notation write after the number: `E-4`.
    ///
    /// The data of ICU4X has no exponent separator, so it is `E` in every locale.
    fn exponent_suffix(&self, exponent: i16) -> FormattedNumber {
        let mut suffix = FormattedNumber::symbol("E", "exponentSeparator");
        // The digits and the minus sign are those of the locale, without grouping.
        let formatted = self.format(&Decimal::from(exponent), 0);
        let mut digits = String::new();
        for part in &formatted.parts {
            let text = &formatted.text[part.start..part.end];
            match part.kind {
                "integer" => digits.push_str(text),
                "group" => {}
                "minusSign" => {
                    suffix.extend(&FormattedNumber::symbol(text, "exponentMinusSign"));
                }
                kind => suffix.extend(&FormattedNumber::symbol(text, kind)),
            }
        }
        suffix.extend(&FormattedNumber::symbol(&digits, "exponentInteger"));
        suffix
    }
}

/// Whether the character is a digit of a numbering system. Those of `hanidec` are letters to Unicode.
fn is_digit(c: char) -> bool {
    c.is_numeric() || "一二三四五六七八九".contains(c)
}

/// The parts of a number in the compact notation, `-1.2K`: the sign, the digits of `decimal` with
/// their separators, and the rest, which is the compact name (`K`, ` thousand`).
fn compact_parts(text: &str, decimal: &Decimal) -> Vec<NumberPart> {
    let part = |start, end, kind| NumberPart { start, end, kind };
    let mut parts = Vec::new();
    let first_digit = text.find(is_digit).unwrap_or(text.len());
    if first_digit > 0 {
        let sign = if decimal.sign() == Sign::Positive {
            "plusSign"
        } else {
            "minusSign"
        };
        parts.push(part(0, first_digit, sign));
    }
    // Which separators group the digits and which one is the decimal separator follows from the
    // number: German writes `98.765`, as it has no short name for a thousand.
    let magnitudes = decimal.absolute.magnitude_range();
    let mut integer_digits = usize::try_from(*magnitudes.end()).map_or(1, |end| end + 1);
    let mut has_fraction = *magnitudes.start() < 0;
    let mut at = first_digit;
    let mut kind = "integer";
    while at < text.len() {
        let run = text[at..]
            .find(|c: char| !is_digit(c))
            .unwrap_or(text.len() - at);
        if run == 0 {
            break;
        }
        parts.push(part(at, at + run, kind));
        if kind == "integer" {
            integer_digits = integer_digits.saturating_sub(text[at..at + run].chars().count());
        }
        at += run;
        let mut next = text[at..].chars();
        let (Some(separator), Some(digit)) = (next.next(), next.next()) else {
            break;
        };
        if !is_digit(digit) || separator.is_alphabetic() {
            break;
        }
        let end = at + separator.len_utf8();
        if integer_digits > 0 {
            parts.push(part(at, end, "group"));
        } else if has_fraction {
            parts.push(part(at, end, "decimal"));
            has_fraction = false;
            kind = "fraction";
        } else {
            break;
        }
        at = end;
    }
    if at < text.len() {
        let name = text[at..]
            .find(|c: char| !c.is_whitespace())
            .map_or(text.len(), |offset| at + offset);
        if name > at {
            parts.push(part(at, name, "literal"));
        }
        if name < text.len() {
            parts.push(part(name, text.len(), "compact"));
        }
    }
    parts
}

#[derive(Debug, Finalize, JsData)]
// Safety: `NumberFormat` only contains non-traceable types.
pub(crate) struct NumberFormat {
    locale: Locale,
    formatter: Formatter,
    style: StyleFormatter,
    numbering_system: NumberingSystem,
    unit_options: UnitFormatOptions,
    digit_options: DigitFormatOptions,
    use_grouping: GroupingStrategy,
    sign_display: SignDisplay,
    /// The number that is formatted where the value is `NaN` or infinite.
    stand_in: Decimal,
    bound_format: Option<JsFunction>,
}

// SAFETY: the implementation correctly traces the only field
// that needs tracing.
unsafe impl Trace for NumberFormat {
    custom_trace!(this, mark, {
        if let Some(f) = &this.bound_format {
            mark(f);
        }
    });
}

impl NumberFormat {
    /// [`FormatNumeric ( numberFormat, x )`][full] and [`FormatNumericToParts ( numberFormat, x )`][parts].
    ///
    /// The returned value has the text and the parts of the number, and implements `Writeable`, so that
    /// the text can be written as a string.
    ///
    /// [full]: https://tc39.es/ecma402/#sec-formatnumber
    /// [parts]: https://tc39.es/ecma402/#sec-formatnumbertoparts
    pub(crate) fn format(&self, value: &mut IntlMathematicalValue) -> FormattedNumber {
        let value = match value {
            IntlMathematicalValue::Finite(value) => value,
            IntlMathematicalValue::NonFinite(value) => return self.format_non_finite(*value),
        };

        // A percentage of 0.256 is 25.6, which is what is rounded.
        if self.style.is_percent() {
            value.multiply_pow10(2);
        }
        let exponent = self.formatter.exponent(value, &self.digit_options);
        if let Some(exponent) = exponent {
            value.multiply_pow10(exponent.saturating_neg());
        }
        self.digit_options.format_fixed_decimal(value);
        value.apply_sign_display(self.sign_display);

        let mut number = value.clone();
        // The sign is the style's: it goes before the symbol, as in `-$1,234.50`.
        if !self.style.is_decimal() {
            number.set_sign(Sign::None);
        }
        let mut formatted = self.formatter.format(&number, exponent.unwrap_or(0));
        if let Some(exponent) = exponent {
            if !matches!(self.formatter, Formatter::Compact { .. }) {
                formatted.extend(&self.formatter.exponent_suffix(exponent));
            }
            // The style picks the form of its name by the whole value: `1E4 bits`.
            value.multiply_pow10(exponent);
        }
        if self.style.is_decimal() {
            return formatted;
        }
        self.style.wrap(value, formatted)
    }
}

impl Service for NumberFormat {
    type LangMarker = DecimalSymbolsV1;

    type Preferences = DecimalFormatterPreferences;
}

impl IntrinsicObject for NumberFormat {
    fn init(realm: &Realm) {
        let get_format = BuiltInBuilder::callable(realm, Self::get_format)
            .name(js_string!("get format"))
            .build();

        BuiltInBuilder::from_standard_constructor::<Self>(realm)
            .static_method(
                Self::supported_locales_of,
                js_string!("supportedLocalesOf"),
                1,
            )
            .property(
                JsSymbol::to_string_tag(),
                js_string!("Intl.NumberFormat"),
                Attribute::CONFIGURABLE,
            )
            .accessor(
                js_string!("format"),
                Some(get_format),
                None,
                Attribute::CONFIGURABLE,
            )
            .method(Self::resolved_options, js_string!("resolvedOptions"), 0)
            .method(Self::format_to_parts, js_string!("formatToParts"), 1)
            .method(Self::format_range, js_string!("formatRange"), 2)
            .method(
                Self::format_range_to_parts,
                js_string!("formatRangeToParts"),
                2,
            )
            .build();
    }

    fn get(intrinsics: &Intrinsics) -> JsObject {
        Self::STANDARD_CONSTRUCTOR(intrinsics.constructors()).constructor()
    }
}

impl BuiltInObject for NumberFormat {
    const NAME: JsString = StaticJsStrings::NUMBER_FORMAT;
}

impl BuiltInConstructor for NumberFormat {
    const CONSTRUCTOR_ARGUMENTS: usize = 0;
    const PROTOTYPE_STORAGE_SLOTS: usize = 7;
    const CONSTRUCTOR_STORAGE_SLOTS: usize = 1;

    const STANDARD_CONSTRUCTOR: fn(&StandardConstructors) -> &StandardConstructor =
        StandardConstructors::number_format;

    /// [`Intl.NumberFormat ( [ locales [ , options ] ] )`][spec].
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-intl.numberformat
    fn constructor(
        new_target: &JsValue,
        args: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let locales = args.get_or_undefined(0);
        let options = args.get_or_undefined(1);

        // 1. If NewTarget is undefined, let newTarget be the active function object, else let newTarget be NewTarget.
        let new_target_inner = &if new_target.is_undefined() {
            context
                .active_function_object()
                .unwrap_or_else(|| {
                    context
                        .intrinsics()
                        .constructors()
                        .number_format()
                        .constructor()
                })
                .into()
        } else {
            new_target.clone()
        };

        // 2. Let numberFormat be ? OrdinaryCreateFromConstructor(newTarget, "%Intl.NumberFormat.prototype%", « [[InitializedNumberFormat]], [[Locale]], [[DataLocale]], [[NumberingSystem]], [[Style]], [[Unit]], [[UnitDisplay]], [[Currency]], [[CurrencyDisplay]], [[CurrencySign]], [[MinimumIntegerDigits]], [[MinimumFractionDigits]], [[MaximumFractionDigits]], [[MinimumSignificantDigits]], [[MaximumSignificantDigits]], [[RoundingType]], [[Notation]], [[CompactDisplay]], [[UseGrouping]], [[SignDisplay]], [[RoundingIncrement]], [[RoundingMode]], [[ComputedRoundingPriority]], [[TrailingZeroDisplay]], [[BoundFormat]] »).
        let prototype = get_prototype_from_constructor(
            new_target_inner,
            StandardConstructors::number_format,
            context,
        )?;

        let number_format = Self::new(locales, options, context)?;

        let number_format = JsObject::from_proto_and_data_with_shared_shape(
            context.root_shape(),
            prototype,
            number_format,
        );

        // 31. Return unused.

        // 4. If the implementation supports the normative optional constructor mode of 4.3 Note 1, then
        //     a. Let this be the this value.
        //     b. Return ? ChainNumberFormat(numberFormat, NewTarget, this).
        // ChainNumberFormat ( numberFormat, newTarget, this )
        // <https://tc39.es/ecma402/#sec-chainnumberformat>

        let this = context.vm.stack.get_this(context.vm.frame());
        let Some(this_obj) = this.as_object() else {
            return Ok(number_format.into());
        };

        let constructor = context
            .intrinsics()
            .constructors()
            .number_format()
            .constructor();

        // 1. If newTarget is undefined and ? OrdinaryHasInstance(%Intl.NumberFormat%, this) is true, then
        if new_target.is_undefined()
            && JsValue::ordinary_has_instance(&constructor.into(), &this, context)?
        {
            let fallback_symbol = context
                .intrinsics()
                .objects()
                .intl()
                .borrow()
                .data()
                .fallback_symbol();

            // a. Perform ? DefinePropertyOrThrow(this, %Intl%.[[FallbackSymbol]], PropertyDescriptor{ [[Value]]: numberFormat, [[Writable]]: false, [[Enumerable]]: false, [[Configurable]]: false }).
            this_obj.define_property_or_throw(
                fallback_symbol,
                PropertyDescriptor::builder()
                    .value(number_format)
                    .writable(false)
                    .enumerable(false)
                    .configurable(false),
                context,
            )?;
            // b. Return this.
            Ok(this)
        } else {
            // 2. Return numberFormat.
            Ok(number_format.into())
        }
    }
}

impl NumberFormat {
    /// Creates a new instance of `NumberFormat`.
    pub(crate) fn new(
        locales: &JsValue,
        options: &JsValue,
        context: &mut Context,
    ) -> JsResult<Self> {
        // 3. Perform ? InitializeNumberFormat(numberFormat, locales, options).

        // `InitializeNumberFormat ( numberFormat, locales, options )`
        // https://tc39.es/ecma402/#sec-initializenumberformat

        // 1. Let requestedLocales be ? CanonicalizeLocaleList(locales).
        let requested_locales = canonicalize_locale_list(locales, context)?;
        // 2. Set options to ? CoerceOptionsToObject(options).
        let options = coerce_options_to_object(options, context)?;

        // 3. Let opt be a new Record.

        // 4. Let matcher be ? GetOption(options, "localeMatcher", string, « "lookup", "best fit" », "best fit").
        // 5. Set opt.[[localeMatcher]] to matcher.
        let matcher =
            get_option(&options, js_string!("localeMatcher"), context)?.unwrap_or_default();

        // 6. Let numberingSystem be ? GetOption(options, "numberingSystem", string, empty, undefined).
        // 7. If numberingSystem is not undefined, then
        //     a. If numberingSystem cannot be matched by the type Unicode locale nonterminal, throw a RangeError exception.
        // 8. Set opt.[[nu]] to numberingSystem.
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

        // 9. Let localeData be %Intl.NumberFormat%.[[LocaleData]].
        // 10. Let r be ResolveLocale(%Intl.NumberFormat%.[[AvailableLocales]], requestedLocales, opt, %Intl.NumberFormat%.[[RelevantExtensionKeys]], localeData).
        let locale = resolve_locale::<Self>(
            requested_locales,
            &mut intl_options,
            context.intl_provider(),
        )?;

        // 11. Set numberFormat.[[Locale]] to r.[[locale]].
        // 12. Set numberFormat.[[DataLocale]] to r.[[dataLocale]].
        // 13. Set numberFormat.[[NumberingSystem]] to r.[[nu]].

        // 14. Perform ? SetNumberFormatUnitOptions(numberFormat, options).
        let unit_options = UnitFormatOptions::from_options(&options, context)?;

        // 15. Let style be numberFormat.[[Style]].
        // 16. If style is "currency", then
        let (min_fractional, max_fractional) =
            if let UnitFormatOptions::Currency { currency, .. } = &unit_options {
                // a. Let currency be numberFormat.[[Currency]].
                // b. Let cDigits be CurrencyDigits(currency).
                let digits = styled::currency_digits(currency.as_tiny_str().as_str());
                // c. Let mnfdDefault be cDigits.
                // d. Let mxfdDefault be cDigits.
                (digits, digits)
            } else {
                // 17. Else,
                (
                    // a. Let mnfdDefault be 0.
                    0,
                    // b. If style is "percent", then
                    if unit_options.style() == Style::Percent {
                        // i. Let mxfdDefault be 0.
                        0
                    } else {
                        // c. Else,
                        //    i. Let mxfdDefault be 3.
                        3
                    },
                )
            };

        // 18. Let notation be ? GetOption(options, "notation", string, « "standard", "scientific", "engineering", "compact" », "standard").
        // 19. Set numberFormat.[[Notation]] to notation.
        let notation = get_option(&options, js_string!("notation"), context)?.unwrap_or_default();

        // A currency's own number of digits is for the standard notation only: `$1.234E3`, `$1K`.
        let (min_fractional, max_fractional) = match (notation, &unit_options) {
            (
                NotationKind::Scientific | NotationKind::Engineering | NotationKind::Compact,
                UnitFormatOptions::Currency { .. },
            ) => (0, 3),
            _ => (min_fractional, max_fractional),
        };

        // 20. Perform ? SetNumberFormatDigitOptions(numberFormat, options, mnfdDefault, mxfdDefault, notation).
        let digit_options = DigitFormatOptions::from_options(
            &options,
            min_fractional,
            max_fractional,
            notation,
            context,
        )?;

        // 21. Let compactDisplay be ? GetOption(options, "compactDisplay", string, « "short", "long" », "short").
        let compact_display =
            get_option(&options, js_string!("compactDisplay"), context)?.unwrap_or_default();

        // 22. Let defaultUseGrouping be "auto".
        // 23. If notation is "compact", then
        //     b. Set defaultUseGrouping to "min2".
        //     a. Set numberFormat.[[CompactDisplay]] to compactDisplay.
        let default_use_grouping = if notation == NotationKind::Compact {
            GroupingStrategy::Min2
        } else {
            GroupingStrategy::Auto
        };

        // 24. NOTE: For historical reasons, the strings "true" and "false" are accepted and replaced with the default value.
        // 25. Let useGrouping be ? GetBooleanOrStringNumberFormatOption(options, "useGrouping",
        //     « "min2", "auto", "always", "true", "false" », defaultUseGrouping).
        // 26. If useGrouping is "true" or useGrouping is "false", set useGrouping to defaultUseGrouping.
        // 27. If useGrouping is true, set useGrouping to "always".
        // 28. Set numberFormat.[[UseGrouping]] to useGrouping.
        // useGrouping requires special handling because of the "true" and "false" exceptions.
        // We could also modify the `OptionType` interface but it complicates it a lot just for
        // a single exception.
        let use_grouping = 'block: {
            // GetBooleanOrStringNumberFormatOption ( options, property, stringValues, fallback )
            // <https://tc39.es/ecma402/#sec-getbooleanorstringnumberformatoption>

            // 1. Let value be ? Get(options, property).
            let value = options.get(js_string!("useGrouping"), context)?;

            // 2. If value is undefined, return fallback.
            if value.is_undefined() {
                break 'block default_use_grouping;
            }
            // 3. If value is true, return true.
            if let Some(true) = value.as_boolean() {
                break 'block GroupingStrategy::Always;
            }

            // 4. If ToBoolean(value) is false, return false.
            if !value.to_boolean() {
                break 'block GroupingStrategy::Never;
            }

            // 5. Set value to ? ToString(value).
            // 6. If stringValues does not contain value, throw a RangeError exception.
            // 7. Return value.
            match value.to_string(context)?.to_std_string_escaped().as_str() {
                "min2" => GroupingStrategy::Min2,
                "auto" => GroupingStrategy::Auto,
                "always" => GroupingStrategy::Always,
                // special handling for historical reasons
                "true" | "false" => default_use_grouping,
                _ => {
                    return Err(JsNativeError::range()
                        .with_message(
                            "expected one of `min2`, `auto`, `always`, `true`, or `false`",
                        )
                        .into());
                }
            }
        };

        // 29. Let signDisplay be ? GetOption(options, "signDisplay", string, « "auto", "never", "always", "exceptZero", "negative" », "auto").
        // 30. Set numberFormat.[[SignDisplay]] to signDisplay.
        let sign_display =
            get_option(&options, js_string!("signDisplay"), context)?.unwrap_or(SignDisplay::Auto);

        let mut options = DecimalFormatterOptions::default();
        options.grouping_strategy = Some(use_grouping);

        let (formatter, style, stand_in, numbering_system) = {
            struct RequestInspector<'a> {
                inner: &'a dyn DynamicDataProvider<BufferMarker>,
                nu: Cell<Option<Box<DataMarkerAttributes>>>,
            }
            impl DynamicDataProvider<BufferMarker> for RequestInspector<'_> {
                fn load_data(
                    &self,
                    marker: icu_provider::DataMarkerInfo,
                    req: icu_provider::DataRequest<'_>,
                ) -> Result<icu_provider::DataResponse<BufferMarker>, icu_provider::DataError>
                {
                    if marker.id == DecimalDigitsV1::INFO.id {
                        self.nu.set(Some(req.id.marker_attributes.to_owned()));
                    }
                    self.inner.load_data(marker, req)
                }
            }

            let inspector = RequestInspector {
                inner: context.intl_provider().erased_provider(),
                nu: Cell::new(None),
            };

            let mut compact_prefs = CompactDecimalFormatterPreferences::default();
            compact_prefs.locale_preferences = intl_options.preferences.locale_preferences;
            compact_prefs.numbering_system = intl_options.preferences.numbering_system;

            let formatter = match (notation, compact_display) {
                (NotationKind::Standard, _) => Formatter::Standard(
                    DecimalFormatter::try_new_with_buffer_provider(
                        &inspector,
                        intl_options.preferences,
                        options,
                    )
                    .map_err(|err| js_error!(TypeError: "{}", err.to_string()))?,
                ),
                (NotationKind::Scientific, _) => Formatter::Scientific(
                    DecimalFormatter::try_new_with_buffer_provider(
                        &inspector,
                        intl_options.preferences,
                        options,
                    )
                    .map_err(|err| js_error!(TypeError: "{}", err.to_string()))?,
                ),
                (NotationKind::Engineering, _) => Formatter::Engineering(
                    DecimalFormatter::try_new_with_buffer_provider(
                        &inspector,
                        intl_options.preferences,
                        options,
                    )
                    .map_err(|err| js_error!(TypeError: "{}", err.to_string()))?,
                ),
                (NotationKind::Compact, CompactDisplay::Long) => Formatter::Compact {
                    inner: Box::new(
                        CompactDecimalFormatter::try_new_long_with_buffer_provider(
                            &inspector,
                            compact_prefs,
                            options.into(),
                        )
                        .map_err(|err| js_error!(TypeError: "{}", err.to_string()))?,
                    ),
                    display: CompactDisplay::Long,
                },
                (NotationKind::Compact, CompactDisplay::Short) => Formatter::Compact {
                    inner: Box::new(
                        CompactDecimalFormatter::try_new_short_with_buffer_provider(
                            &inspector,
                            compact_prefs,
                            options.into(),
                        )
                        .map_err(|err| js_error!(TypeError: "{}", err.to_string()))?,
                    ),
                    display: CompactDisplay::Short,
                },
            };

            // `locale` leaves out a numbering system that came from the options. The formatters of
            // the styles get one that has it: the sign is theirs, and it belongs to the digits.
            let mut digits_locale = locale.clone();
            digits_locale.extensions.unicode = intl_options.preferences.as_unicode();
            let style = StyleFormatter::try_new(&digits_locale, &unit_options, &inspector)
                .map_err(|err| js_error!(TypeError: "{}", err.to_string()))?;

            let stand_in = non_finite::stand_in(&locale, &inspector)
                .map_err(|err| js_error!(TypeError: "{}", err.to_string()))?;

            let nu = (|| {
                let nu = inspector.nu.into_inner()?;
                let nu = Value::try_from_str(&nu).ok()?;
                NumberingSystem::try_from(nu).ok()
            })()
            .ok_or_else(|| {
                js_error!(
                    TypeError: "could not obtain resolved numbering system from Intl provider"
                )
            })?;

            (formatter, style, stand_in, nu)
        };

        Ok(NumberFormat {
            locale,
            numbering_system,
            formatter,
            style,
            unit_options,
            digit_options,
            use_grouping,
            sign_display,
            stand_in,
            bound_format: None,
        })
    }

    /// [`Intl.NumberFormat.supportedLocalesOf ( locales [ , options ] )`][spec].
    ///
    /// Returns an array containing those of the provided locales that are supported in number format
    /// without having to fall back to the runtime's default locale.
    ///
    /// More information:
    ///  - [MDN documentation][mdn]
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-intl.numberformat.supportedlocalesof
    /// [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Global_Objects/Intl/NumberFormat/supportedLocalesOf
    fn supported_locales_of(
        _: &JsValue,
        args: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let locales = args.get_or_undefined(0);
        let options = args.get_or_undefined(1);

        // 1. Let availableLocales be %Intl.NumberFormat%.[[AvailableLocales]].
        // 2. Let requestedLocales be ? CanonicalizeLocaleList(locales).
        let requested_locales = canonicalize_locale_list(locales, context)?;

        // 3. Return ? FilterLocales(availableLocales, requestedLocales, options).
        filter_locales::<Self>(requested_locales, options, context).map(JsValue::from)
    }

    /// [`get Intl.NumberFormat.prototype.format`][spec].
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-intl.numberformat.prototype.format
    fn get_format(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        // 1. Let nf be the this value.
        // 2. If the implementation supports the normative optional constructor mode of 4.3 Note 1, then
        //     a. Set nf to ? UnwrapNumberFormat(nf).
        // 3. Perform ? RequireInternalSlot(nf, [[InitializedNumberFormat]]).
        let nf = unwrap_number_format(this, context)?;
        let nf_clone = nf.clone();
        let mut nf = nf.borrow_mut();

        let bound_format = if let Some(f) = nf.data_mut().bound_format.clone() {
            f
        } else {
            // 4. If nf.[[BoundFormat]] is undefined, then
            //     a. Let F be a new built-in function object as defined in Number Format Functions (15.5.2).
            //     b. Set F.[[NumberFormat]] to nf.
            //     c. Set nf.[[BoundFormat]] to F.
            let bound_format = FunctionObjectBuilder::new(
                context.realm(),
                // Number Format Functions
                // <https://tc39.es/ecma402/#sec-number-format-functions>
                NativeFunction::from_copy_closure_with_captures(
                    |_, args, nf, context| {
                        // 1. Let nf be F.[[NumberFormat]].
                        // 2. Assert: Type(nf) is Object and nf has an [[InitializedNumberFormat]] internal slot.

                        // 3. If value is not provided, let value be undefined.
                        let value = args.get_or_undefined(0);

                        // 4. Let x be ? ToIntlMathematicalValue(value).
                        let mut x = to_intl_mathematical_value(value, context)?;

                        // 5. Return FormatNumeric(nf, x).
                        Ok(js_string!(nf.borrow().data().format(&mut x).write_to_string()).into())
                    },
                    nf_clone,
                ),
            )
            .length(1)
            .build();

            nf.data_mut().bound_format = Some(bound_format.clone());
            bound_format
        };

        // 5. Return nf.[[BoundFormat]].
        Ok(bound_format.into())
    }

    /// [`Intl.NumberFormat.prototype.formatToParts ( value )`][spec].
    ///
    /// Returns an array of `{ type, value }` objects that make up the formatted number.
    ///
    /// More information:
    ///  - [MDN documentation][mdn]
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-intl.numberformat.prototype.formattoparts
    /// [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Global_Objects/Intl/NumberFormat/formatToParts
    fn format_to_parts(
        this: &JsValue,
        args: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        // 1. Let nf be the this value.
        // 2. Perform ? RequireInternalSlot(nf, [[InitializedNumberFormat]]).
        let nf = this
            .as_object()
            .and_then(|object| object.downcast::<NumberFormat>().ok())
            .ok_or_else(|| {
                JsNativeError::typ().with_message(
                    "`formatToParts` can only be called on an `Intl.NumberFormat` object",
                )
            })?;

        // 3. Let x be ? ToIntlMathematicalValue(value).
        let mut x = to_intl_mathematical_value(args.get_or_undefined(0), context)?;

        // 4. Return FormatNumericToParts(nf, x).
        let formatted = nf.borrow().data().format(&mut x);
        parts_to_array(
            formatted
                .parts
                .iter()
                .map(|part| ArrayPart::new(part.kind, &formatted.text[part.start..part.end])),
            context,
        )
    }

    /// [`Intl.NumberFormat.prototype.formatRange ( start, end )`][spec].
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-intl.numberformat.prototype.formatrange
    fn format_range(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        let range = Self::range_of_arguments(this, args, "formatRange", context)?;
        Ok(js_string!(range.number.text).into())
    }

    /// [`Intl.NumberFormat.prototype.formatRangeToParts ( start, end )`][spec].
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-intl.numberformat.prototype.formatrangetoparts
    fn format_range_to_parts(
        this: &JsValue,
        args: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let range = Self::range_of_arguments(this, args, "formatRangeToParts", context)?;
        let number = &range.number;
        parts_to_array(
            number
                .parts
                .iter()
                .zip(&range.sources)
                .map(|(part, source)| ArrayPart {
                    kind: part.kind,
                    value: &number.text[part.start..part.end],
                    extra: Some(("source", *source)),
                }),
            context,
        )
    }

    /// The steps that `formatRange` and `formatRangeToParts` have in common.
    fn range_of_arguments(
        this: &JsValue,
        args: &[JsValue],
        method: &str,
        context: &mut Context,
    ) -> JsResult<range::FormattedRange> {
        // 1. Let nf be the this value.
        // 2. Perform ? RequireInternalSlot(nf, [[InitializedNumberFormat]]).
        let nf = this
            .as_object()
            .and_then(|object| object.downcast::<NumberFormat>().ok())
            .ok_or_else(|| {
                JsNativeError::typ().with_message(format!(
                    "`{method}` can only be called on an `Intl.NumberFormat` object"
                ))
            })?;

        // 3. If start is undefined or end is undefined, throw a TypeError exception.
        let (start, end) = (args.get_or_undefined(0), args.get_or_undefined(1));
        if start.is_undefined() || end.is_undefined() {
            return Err(JsNativeError::typ()
                .with_message(format!("`{method}` needs a start and an end"))
                .into());
        }

        // 4. Let x be ? ToIntlMathematicalValue(start).
        // 5. Let y be ? ToIntlMathematicalValue(end).
        let mut x = to_intl_mathematical_value(start, context)?;
        let mut y = to_intl_mathematical_value(end, context)?;
        if matches!(x, IntlMathematicalValue::NonFinite(NonFinite::NaN))
            || matches!(y, IntlMathematicalValue::NonFinite(NonFinite::NaN))
        {
            return Err(JsNativeError::range()
                .with_message(format!("`{method}` cannot format a range of `NaN`"))
                .into());
        }

        Ok(nf.borrow().data().format_range_of(&mut x, &mut y))
    }

    /// [`Intl.NumberFormat.prototype.resolvedOptions ( )`][spec].
    ///
    /// Returns a new object with properties reflecting the locale and options computed during the
    /// construction of the current `Intl.NumberFormat` object.
    ///
    /// More information:
    ///  - [MDN documentation][mdn]
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-intl.numberformat.prototype.resolvedoptions
    /// [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Global_Objects/Intl/NumberFormat/resolvedOptions
    fn resolved_options(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        // This function provides access to the locale and options computed during initialization of the object.

        // 1. Let nf be the this value.
        // 2. If the implementation supports the normative optional constructor mode of 4.3 Note 1, then
        //     a. Set nf to ? UnwrapNumberFormat(nf).
        // 3. Perform ? RequireInternalSlot(nf, [[InitializedNumberFormat]]).
        let nf = unwrap_number_format(this, context)?;
        let nf = nf.borrow();
        let nf = nf.data();

        // 4. Let options be OrdinaryObjectCreate(%Object.prototype%).
        // 5. For each row of Table 12, except the header row, in table order, do
        //     a. Let p be the Property value of the current row.
        //     b. Let v be the value of nf's internal slot whose name is the Internal Slot value of the current row.
        //     c. If v is not undefined, then
        //         i. If there is a Conversion value in the current row, then
        //             1. Assert: The Conversion value of the current row is number.
        //             2. Set v to 𝔽(v).
        //         ii. Perform ! CreateDataPropertyOrThrow(options, p, v).
        let mut options = ObjectInitializer::new(context);
        options.property(
            js_string!("locale"),
            js_string!(nf.locale.to_string()),
            Attribute::all(),
        );
        options.property(
            js_string!("numberingSystem"),
            js_string!(nf.numbering_system.as_str()),
            Attribute::all(),
        );

        options.property(
            js_string!("style"),
            nf.unit_options.style().to_js_string(),
            Attribute::all(),
        );

        match &nf.unit_options {
            UnitFormatOptions::Currency {
                currency,
                display,
                sign,
            } => {
                options.property(
                    js_string!("currency"),
                    currency.to_js_string(),
                    Attribute::all(),
                );
                options.property(
                    js_string!("currencyDisplay"),
                    display.to_js_string(),
                    Attribute::all(),
                );
                options.property(
                    js_string!("currencySign"),
                    sign.to_js_string(),
                    Attribute::all(),
                );
            }
            UnitFormatOptions::Unit { unit, display } => {
                options.property(js_string!("unit"), unit.to_js_string(), Attribute::all());
                options.property(
                    js_string!("unitDisplay"),
                    display.to_js_string(),
                    Attribute::all(),
                );
            }
            UnitFormatOptions::Decimal | UnitFormatOptions::Percent => {}
        }

        options.property(
            js_string!("minimumIntegerDigits"),
            nf.digit_options.minimum_integer_digits,
            Attribute::all(),
        );

        if let Some(Extrema { minimum, maximum }) = nf.digit_options.rounding_type.fraction_digits()
        {
            options
                .property(
                    js_string!("minimumFractionDigits"),
                    minimum,
                    Attribute::all(),
                )
                .property(
                    js_string!("maximumFractionDigits"),
                    maximum,
                    Attribute::all(),
                );
        }

        if let Some(Extrema { minimum, maximum }) =
            nf.digit_options.rounding_type.significant_digits()
        {
            options
                .property(
                    js_string!("minimumSignificantDigits"),
                    minimum,
                    Attribute::all(),
                )
                .property(
                    js_string!("maximumSignificantDigits"),
                    maximum,
                    Attribute::all(),
                );
        }

        let use_grouping = match nf.use_grouping {
            GroupingStrategy::Auto => js_string!("auto").into(),
            GroupingStrategy::Never => JsValue::from(false),
            GroupingStrategy::Always => js_string!("always").into(),
            GroupingStrategy::Min2 => js_string!("min2").into(),
            _ => {
                return Err(JsNativeError::typ()
                    .with_message("unsupported useGrouping value")
                    .into());
            }
        };

        options.property(js_string!("useGrouping"), use_grouping, Attribute::all());

        let (notation, compact_display) = match &nf.formatter {
            Formatter::Standard(_) => (NotationKind::Standard, None),
            Formatter::Scientific(_) => (NotationKind::Scientific, None),
            Formatter::Engineering(_) => (NotationKind::Engineering, None),
            Formatter::Compact { display, .. } => (NotationKind::Compact, Some(*display)),
        };

        options.property(
            js_string!("notation"),
            notation.to_js_string(),
            Attribute::all(),
        );

        if let Some(display) = compact_display {
            options.property(
                js_string!("compactDisplay"),
                display.to_js_string(),
                Attribute::all(),
            );
        }

        let sign_display = match nf.sign_display {
            SignDisplay::Auto => js_string!("auto"),
            SignDisplay::Never => js_string!("never"),
            SignDisplay::Always => js_string!("always"),
            SignDisplay::ExceptZero => js_string!("exceptZero"),
            SignDisplay::Negative => js_string!("negative"),
            _ => {
                return Err(JsNativeError::typ()
                    .with_message("unsupported signDisplay value")
                    .into());
            }
        };

        options
            .property(js_string!("signDisplay"), sign_display, Attribute::all())
            .property(
                js_string!("roundingIncrement"),
                nf.digit_options.rounding_increment.to_u16(),
                Attribute::all(),
            )
            .property(
                js_string!("roundingMode"),
                rounding_mode_name(nf.digit_options.rounding_mode),
                Attribute::all(),
            )
            .property(
                js_string!("roundingPriority"),
                nf.digit_options.rounding_priority.to_js_string(),
                Attribute::all(),
            )
            .property(
                js_string!("trailingZeroDisplay"),
                nf.digit_options.trailing_zero_display.to_js_string(),
                Attribute::all(),
            );

        // 6. Return options.
        Ok(options.build().into())
    }
}

/// The name of the rounding mode in the option `roundingMode`.
fn rounding_mode_name(mode: SignedRoundingMode) -> JsString {
    match mode {
        SignedRoundingMode::Ceil => js_string!("ceil"),
        SignedRoundingMode::Floor => js_string!("floor"),
        SignedRoundingMode::HalfCeil => js_string!("halfCeil"),
        SignedRoundingMode::HalfFloor => js_string!("halfFloor"),
        SignedRoundingMode::Unsigned(mode) => match mode {
            UnsignedRoundingMode::Trunc => js_string!("trunc"),
            UnsignedRoundingMode::HalfExpand => js_string!("halfExpand"),
            UnsignedRoundingMode::HalfTrunc => js_string!("halfTrunc"),
            UnsignedRoundingMode::HalfEven => js_string!("halfEven"),
            // `Expand`, the only other one that `from_value` makes.
            _ => js_string!("expand"),
        },
        // `from_value` makes no other.
        _ => js_string!("halfExpand"),
    }
}

/// Abstract operation [`UnwrapNumberFormat ( nf )`][spec].
///
/// This also checks that the returned object is a `NumberFormat`, which skips the
/// call to `RequireInternalSlot`.
///
/// [spec]: https://tc39.es/ecma402/#sec-unwrapnumberformat
fn unwrap_number_format(nf: &JsValue, context: &mut Context) -> JsResult<JsObject<NumberFormat>> {
    // 1. If Type(nf) is not Object, throw a TypeError exception.
    let nf_o = nf.as_object().ok_or_else(|| {
        JsNativeError::typ().with_message("value was not an `Intl.NumberFormat` object")
    })?;

    if let Ok(nf) = nf_o.clone().downcast::<NumberFormat>() {
        // 3. Return nf.
        return Ok(nf);
    }

    // 2. If nf does not have an [[InitializedNumberFormat]] internal slot and ? OrdinaryHasInstance(%Intl.NumberFormat%, nf)
    //    is true, then
    let constructor = context
        .intrinsics()
        .constructors()
        .number_format()
        .constructor();
    if JsValue::ordinary_has_instance(&constructor.into(), nf, context)? {
        let fallback_symbol = context
            .intrinsics()
            .objects()
            .intl()
            .borrow()
            .data()
            .fallback_symbol();

        //    a. Return ? Get(nf, %Intl%.[[FallbackSymbol]]).
        if let Some(nf) = nf_o
            .get(fallback_symbol, context)?
            .as_object()
            .and_then(|o| o.downcast::<NumberFormat>().ok())
        {
            return Ok(nf);
        }
    }

    Err(JsNativeError::typ()
        .with_message("object was not an `Intl.NumberFormat` object")
        .into())
}

/// What [`ToIntlMathematicalValue`][spec] returns: a mathematical value, `not-a-number` or one of
/// the infinities.
///
/// [spec]: https://tc39.es/ecma402/#sec-tointlmathematicalvalue
pub(crate) enum IntlMathematicalValue {
    /// A finite number, with all of its digits.
    Finite(Decimal),
    /// `NaN`, `Infinity` or `-Infinity`.
    NonFinite(NonFinite),
}

impl IntlMathematicalValue {
    /// The value of a Number.
    pub(crate) fn from_f64(x: f64) -> JsResult<Self> {
        Ok(if x.is_nan() {
            Self::NonFinite(NonFinite::NaN)
        } else if x == f64::INFINITY {
            Self::NonFinite(NonFinite::Infinity)
        } else if x == f64::NEG_INFINITY {
            Self::NonFinite(NonFinite::NegativeInfinity)
        } else {
            Self::Finite(
                Decimal::try_from_f64(x, FloatPrecision::RoundTrip)
                    .map_err(|err| JsNativeError::range().with_message(err.to_string()))?,
            )
        })
    }
}

/// Abstract operation [`ToIntlMathematicalValue ( value )`][spec].
///
/// [spec]: https://tc39.es/ecma402/#sec-tointlmathematicalvalue
pub(crate) fn to_intl_mathematical_value(
    value: &JsValue,
    context: &mut Context,
) -> JsResult<IntlMathematicalValue> {
    // 1. Let primValue be ? ToPrimitive(value, number).
    let prim_value = value.to_primitive(context, PreferredType::Number)?;

    match prim_value.variant() {
        // 2. If Type(primValue) is BigInt, return ℝ(primValue).
        JsVariant::BigInt(bi) => Decimal::try_from_str(&bi.to_text(10, context)?)
            .map(IntlMathematicalValue::Finite)
            .map_err(|err| JsNativeError::range().with_message(err.to_string()).into()),
        // 3. If Type(primValue) is String, then
        //     a. Let str be primValue.
        JsVariant::String(s) => {
            // 5. Let text be StringToCodePoints(str).
            // 6. Let literal be ParseText(text, StringNumericLiteral).
            // 7. If literal is a List of errors, return not-a-number.
            // 8. Let intlMV be the StringIntlMV of literal.
            // 9. If intlMV is a mathematical value, then
            //     a. Let rounded be RoundMVResult(abs(intlMV)).
            //     b. If rounded is +∞𝔽 and intlMV < 0, return negative-infinity.
            //     c. If rounded is +∞𝔽, return positive-infinity.
            //     d. If rounded is +0𝔽 and intlMV < 0, return negative-zero.
            //     e. If rounded is +0𝔽, return 0.
            let number = s.to_number();
            // The exact value does not count then, and of a long text in another base it takes the
            // square of its length to work out.
            if !number.is_finite() {
                return IntlMathematicalValue::from_f64(number);
            }
            match js_string_to_fixed_decimal(&s) {
                // The text has more digits than a Number keeps.
                Some(exact) => Ok(IntlMathematicalValue::Finite(exact)),
                None => IntlMathematicalValue::from_f64(number),
            }
        }
        // 4. Else,
        _ => {
            // a. Let x be ? ToNumber(primValue).
            // b. If x is -0𝔽, return negative-zero.
            // c. Let str be Number::toString(x, 10).
            let x = prim_value.to_number(context)?;

            IntlMathematicalValue::from_f64(x)
        }
    }
}

/// The exact value of a string that [`StringToNumber ( str )`][spec] reads as a finite number, or
/// `None` where a `Decimal` cannot hold it.
///
/// [spec]: https://tc39.es/ecma262/#sec-stringtonumber
pub(crate) fn js_string_to_fixed_decimal(string: &JsString) -> Option<Decimal> {
    // 1. Let text be ! StringToCodePoints(str).
    // 2. Let literal be ParseText(text, StringNumericLiteral).
    let Ok(string) = string.trim().to_std_string() else {
        // 3. If literal is a List of errors, return NaN.
        return None;
    };
    // 4. Return StringNumericValue of literal.
    if string.is_empty() {
        return Some(Decimal::from(0));
    }

    let mut s = string.bytes();
    let base = match (s.next(), s.next()) {
        (Some(b'0'), Some(b'b' | b'B')) => Some(2),
        (Some(b'0'), Some(b'o' | b'O')) => Some(8),
        (Some(b'0'), Some(b'x' | b'X')) => Some(16),
        _ => None,
    };

    // Parse numbers that begin with `0b`, `0o` and `0x`.
    let s = if let Some(base) = base {
        let string = &string[2..];
        if string.is_empty() {
            return None;
        }
        let int = BigInt::from_str_radix(string, base).ok()?;

        int.to_string()
    } else {
        string
    };

    Decimal::try_from_str(&s).ok()
}
