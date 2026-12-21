//! The styles of `Intl.NumberFormat` that are not plain numbers: `percent`, `currency` and `unit`.
//!
//! ICU4X has the formatters in `icu_experimental::dimension`; they take the value and give the text
//! with the symbol, the sign and the number in one piece, without the parts, and in their own way of
//! writing the number (the default grouping, the digits the value has). `StyleFormatter` asks one of
//! them for the text of the value, finds the number in it by formatting the value with a plain
//! `DecimalFormatter` as well, and puts what the script asked for (`useGrouping`, the digits,
//! `notation: "compact"`, the sign) in the place of the number. What is left on each side, the
//! symbol, the name of the unit or the percent sign and the spaces around it, are the parts
//! `currency`, `unit` or `percentSign` and `literal`.

use std::fmt;

use fixed_decimal::{Decimal, Sign};
use icu_decimal::{DecimalFormatter, options::DecimalFormatterOptions};
use icu_experimental::dimension::{
    currency::{
        CurrencyCode,
        formatter::CurrencyFormatter,
        options::{CurrencyFormatterOptions, Width as CurrencyWidth},
    },
    percent::{formatter::PercentFormatter, options::PercentFormatterOptions},
    units::{
        formatter::UnitsFormatter,
        options::{UnitsFormatterOptions, Width as UnitWidth},
    },
};
use icu_locale::Locale;
use icu_provider::{DataError, buf::BufferProvider};
use writeable::Writeable;

use super::currency_sign::SIGN_AFTER_SYMBOL;
use super::{CurrencyDisplay, UnitDisplay, UnitFormatOptions};

/// A piece of a formatted number: the bytes `start..end` of the text, and the type that
/// `formatToParts` gives it (`"integer"`, `"group"`, `"decimal"`, `"fraction"`, `"minusSign"`,
/// `"plusSign"`, `"percentSign"`, `"currency"`, `"unit"`, `"compact"` or `"literal"`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct NumberPart {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) kind: &'static str,
}

/// The text of a formatted number and its parts, which cover the text without a gap.
#[derive(Debug, Default)]
pub(crate) struct FormattedNumber {
    pub(crate) text: String,
    pub(crate) parts: Vec<NumberPart>,
}

impl FormattedNumber {
    /// Appends the text, as one part, or as the parts that `segments` has.
    fn push(&mut self, text: &str, kind: &'static str) {
        if text.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(text);
        // Two literals side by side are one part, as in V8: the mark of direction before the sign.
        if kind == "literal"
            && let Some(last) = self.parts.last_mut()
            && last.kind == "literal"
            && last.end == start
        {
            last.end = self.text.len();
            return;
        }
        self.parts.push(NumberPart {
            start,
            end: self.text.len(),
            kind,
        });
    }

    /// Appends the parts of another formatted number.
    pub(super) fn extend(&mut self, other: &Self) {
        let shift = self.text.len();
        self.text.push_str(&other.text);
        self.parts.extend(other.parts.iter().map(|part| NumberPart {
            start: part.start + shift,
            end: part.end + shift,
            kind: part.kind,
        }));
    }
}

impl Writeable for FormattedNumber {
    fn write_to<W: fmt::Write + ?Sized>(&self, sink: &mut W) -> fmt::Result {
        sink.write_str(&self.text)
    }

    fn writeable_length_hint(&self) -> writeable::LengthHint {
        writeable::LengthHint::exact(self.text.len())
    }

    fn writeable_borrow(&self) -> Option<&str> {
        Some(&self.text)
    }
}

/// The one-in-a-hundred reading of `style: "percent"`, and the formatters of the other two styles.
pub(super) enum StyleFormatter {
    /// `style: "decimal"`: what `Intl.NumberFormat` does by itself.
    Decimal,
    Percent {
        formatter: PercentFormatter<DecimalFormatter>,
        plain: DecimalFormatter,
    },
    Currency {
        formatter: CurrencyFormatter,
        code: CurrencyCode,
        display: CurrencyDisplay,
        placement: SignPlacement,
        plain: DecimalFormatter,
    },
    Unit {
        formatter: UnitKind,
        plain: DecimalFormatter,
    },
}

/// Where the sign of a negative currency goes, which ICU4X does not tell: its formatter has the
/// positive pattern only (see `currency_sign.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SignPlacement {
    /// In front of the whole text, `-$1,234.50`: the pattern of most locales.
    Front,
    /// Right after what the pattern has before the number, `€ -1.234,57` in `nl`.
    AfterSymbol,
    /// The same, with the spaces before the number taken out, `EUR-1'234.57` in `de-CH`.
    AfterSymbolTight,
}

impl SignPlacement {
    /// The placement that CLDR has for the currency patterns of the locale: the entry of the most
    /// specific of `language-script-region`, `language-region`, `language-script` and `language`.
    fn of(locale: &Locale) -> Self {
        let id = &locale.id;
        let language = id.language.as_str();
        let mut candidates = Vec::with_capacity(4);
        if let (Some(script), Some(region)) = (id.script, id.region) {
            candidates.push(format!("{language}-{script}-{region}"));
        }
        if let Some(region) = id.region {
            candidates.push(format!("{language}-{region}"));
        }
        if let Some(script) = id.script {
            candidates.push(format!("{language}-{script}"));
        }
        candidates.push(language.to_owned());
        for candidate in &candidates {
            let key = candidate.as_str();
            if let Ok(index) = SIGN_AFTER_SYMBOL.binary_search_by_key(&key, |(tag, _)| tag) {
                return match SIGN_AFTER_SYMBOL[index].1 {
                    1 => Self::AfterSymbol,
                    2 => Self::AfterSymbolTight,
                    _ => Self::Front,
                };
            }
        }
        Self::Front
    }
}

impl fmt::Debug for StyleFormatter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Decimal => "StyleFormatter::Decimal",
            Self::Percent { .. } => "StyleFormatter::Percent",
            Self::Currency { .. } => "StyleFormatter::Currency",
            Self::Unit { .. } => "StyleFormatter::Unit",
        })
    }
}

/// The formatter of a unit. Boxed: a `UnitsFormatter` of ICU4X 2.1 is 264 bytes.
pub(super) enum UnitKind {
    Simple(Box<UnitsFormatter>),
    /// A unit that has no entry of its own in the data, for example `meter-per-second` in a locale
    /// that has none: the numerator and the denominator, with a slash or `per`.
    Compound {
        numerator: Box<UnitsFormatter>,
        denominator: Box<UnitsFormatter>,
        long: bool,
    },
}

impl StyleFormatter {
    /// The formatter of the style; `Decimal` for `style: "decimal"`.
    pub(super) fn try_new(
        locale: &Locale,
        style: &UnitFormatOptions,
        provider: &(impl BufferProvider + ?Sized),
    ) -> Result<Self, DataError> {
        let plain = || {
            DecimalFormatter::try_new_with_buffer_provider(
                provider,
                locale.into(),
                DecimalFormatterOptions::default(),
            )
        };
        Ok(match style {
            UnitFormatOptions::Decimal => Self::Decimal,
            UnitFormatOptions::Percent => Self::Percent {
                formatter: PercentFormatter::try_new_with_buffer_provider(
                    provider,
                    locale.into(),
                    PercentFormatterOptions::default(),
                )?,
                plain: plain()?,
            },
            UnitFormatOptions::Currency {
                currency, display, ..
            } => {
                let code = CurrencyCode(currency.as_tiny_str());
                // The name of the currency (`1,234.50 US dollars`) needs the extended data and the
                // patterns of `LongCurrencyFormatter`, which the data of this fork does not have: it is
                // the code that the name falls back to.
                let width = match display {
                    CurrencyDisplay::NarrowSymbol => CurrencyWidth::Narrow,
                    CurrencyDisplay::Symbol | CurrencyDisplay::Code | CurrencyDisplay::Name => {
                        CurrencyWidth::Short
                    }
                };
                let formatter = CurrencyFormatter::try_new_with_buffer_provider(
                    provider,
                    locale.into(),
                    CurrencyFormatterOptions::from(width),
                )?;
                Self::Currency {
                    formatter,
                    code,
                    display: *display,
                    placement: SignPlacement::of(locale),
                    plain: plain()?,
                }
            }
            UnitFormatOptions::Unit { unit, display } => {
                let width = match display {
                    UnitDisplay::Short => UnitWidth::Short,
                    UnitDisplay::Narrow => UnitWidth::Narrow,
                    UnitDisplay::Long => UnitWidth::Long,
                };
                let options = UnitsFormatterOptions::from(width);
                let simple = |name: &str| {
                    UnitsFormatter::try_new_with_buffer_provider(
                        provider,
                        locale.into(),
                        name,
                        options,
                    )
                };
                let formatter = match simple(&unit.to_js_string().to_std_string_escaped()) {
                    Ok(formatter) => UnitKind::Simple(Box::new(formatter)),
                    Err(error) => match unit.parts() {
                        (numerator, Some(denominator)) => UnitKind::Compound {
                            numerator: Box::new(simple(&numerator)?),
                            denominator: Box::new(simple(&denominator)?),
                            long: width == UnitWidth::Long,
                        },
                        (_, None) => return Err(error),
                    },
                };
                Self::Unit {
                    formatter,
                    plain: plain()?,
                }
            }
        })
    }

    /// Whether the value is read as a percentage, so that 0.256 is 25.6.
    pub(super) fn is_percent(&self) -> bool {
        matches!(self, Self::Percent { .. })
    }

    /// Whether the number formatter writes the whole text.
    pub(super) fn is_decimal(&self) -> bool {
        matches!(self, Self::Decimal)
    }

    /// The text of the style around the number.
    ///
    /// `signed` is the value that is formatted, with the sign that `signDisplay` gave it, and `number`
    /// the formatted number without the sign (in the notation that the script asked for).
    pub(super) fn wrap(&self, signed: &Decimal, number: FormattedNumber) -> FormattedNumber {
        let mut abs = signed.clone();
        abs.set_sign(Sign::None);
        let (plain, icu_text) = match self {
            Self::Decimal => return number,
            Self::Percent { formatter, plain } => {
                (plain, formatter.format(&abs).write_to_string().into_owned())
            }
            Self::Currency {
                formatter,
                plain,
                code,
                ..
            } => (
                plain,
                formatter
                    .format_fixed_decimal(&abs, CurrencyCode(code.0))
                    .write_to_string()
                    .into_owned(),
            ),
            Self::Unit { formatter, plain } => (
                plain,
                match formatter {
                    UnitKind::Simple(formatter) => formatter
                        .format_fixed_decimal(&abs)
                        .write_to_string()
                        .into_owned(),
                    UnitKind::Compound {
                        numerator,
                        denominator,
                        long,
                    } => {
                        let numerator_text = numerator
                            .format_fixed_decimal(&abs)
                            .write_to_string()
                            .into_owned();
                        let one = Decimal::from(1);
                        let one_plain = plain.format(&one).write_to_string().into_owned();
                        let denominator_text = denominator
                            .format_fixed_decimal(&one)
                            .write_to_string()
                            .into_owned();
                        let denominator_name = cow_utils::CowUtils::cow_replacen(
                            denominator_text.as_str(),
                            one_plain.as_str(),
                            "",
                            1,
                        )
                        .trim_matches(is_padding)
                        .to_owned();
                        format!(
                            "{numerator_text}{}{denominator_name}",
                            if *long { " per " } else { "/" }
                        )
                    }
                },
            ),
        };

        let plain_text = plain.format(&abs).write_to_string().into_owned();
        let mut result = FormattedNumber::default();

        // The sign is the text that the sign adds to the plain number.
        let signed_text = plain.format(signed).write_to_string().into_owned();
        let sign_text = signed_text
            .strip_suffix(plain_text.as_str())
            .unwrap_or_default();
        let sign_kind = match signed.sign() {
            Sign::Negative => "minusSign",
            _ => "plusSign",
        };
        let placement = match self {
            Self::Currency { placement, .. } => *placement,
            _ => SignPlacement::Front,
        };

        let Some(at) = icu_text.find(&plain_text) else {
            // The number is not in the text, so that there is nothing to put the script's number in.
            affix(&mut result, sign_text, sign_kind);
            result.push(&icu_text, "literal");
            return result;
        };
        let mut prefix = icu_text[..at].to_owned();
        let mut suffix = icu_text[at + plain_text.len()..].to_owned();
        let kind = match self {
            Self::Decimal => "literal",
            Self::Percent { .. } => "percentSign",
            Self::Currency { .. } => "currency",
            Self::Unit { .. } => "unit",
        };
        if let Self::Currency {
            display: CurrencyDisplay::Code,
            code,
            ..
        } = self
        {
            (prefix, suffix) = with_code(&prefix, &suffix, code.0.as_str());
        }
        if placement == SignPlacement::AfterSymbolTight {
            prefix.truncate(prefix.trim_end_matches(is_padding).len());
        }
        if placement == SignPlacement::Front {
            affix(&mut result, sign_text, sign_kind);
        }
        affix(&mut result, &prefix, kind);
        if placement != SignPlacement::Front {
            affix(&mut result, sign_text, sign_kind);
        }
        result.extend(&number);
        affix(&mut result, &suffix, kind);
        result
    }
}

/// The number of digits in the fraction of the currency: [`CurrencyDigits ( currency )`][spec].
///
/// [spec]: https://tc39.es/ecma402/#sec-currencydigits
pub(super) fn currency_digits(code: &str) -> u8 {
    super::currency_digits::CURRENCY_DIGITS
        .binary_search_by_key(&code, |(currency, _)| currency)
        .map_or(2, |index| super::currency_digits::CURRENCY_DIGITS[index].1)
}

/// Whether the character is only space or a mark of direction around a symbol.
fn is_padding(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{061c}')
}

/// Appends the text beside the number: the symbol or the name as the part `kind`, and the spaces and
/// marks around it as literals.
fn affix(result: &mut FormattedNumber, text: &str, kind: &'static str) {
    let Some(start) = text.find(|c| !is_padding(c)) else {
        result.push(text, "literal");
        return;
    };
    let end = text.rfind(|c| !is_padding(c)).map_or(text.len(), |at| {
        at + text[at..].chars().next().map_or(1, char::len_utf8)
    });
    result.push(&text[..start], "literal");
    result.push(&text[start..end], kind);
    result.push(&text[end..], "literal");
}

/// The affixes with the symbol of the currency taken out and the code put in its place. A code is
/// letters, so that when it touches the number a no-break space goes between, as CLDR's
/// `currencySpacing` has it.
fn with_code(prefix: &str, suffix: &str, code: &str) -> (String, String) {
    let replace = |affix: &str, before_number: bool| -> Option<String> {
        let start = affix.find(|c| !is_padding(c))?;
        let end = affix
            .rfind(|c| !is_padding(c))
            .map(|at| at + affix[at..].chars().next().map_or(1, char::len_utf8))?;
        let (lead, trail) = (&affix[..start], &affix[end..]);
        Some(if before_number {
            let trail = if trail.is_empty() { "\u{a0}" } else { trail };
            format!("{lead}{code}{trail}")
        } else {
            let lead = if lead.is_empty() { "\u{a0}" } else { lead };
            format!("{lead}{code}{trail}")
        })
    };
    if let Some(prefix) = replace(prefix, true) {
        (prefix, suffix.to_owned())
    } else if let Some(suffix) = replace(suffix, false) {
        (prefix.to_owned(), suffix)
    } else {
        (prefix.to_owned(), suffix.to_owned())
    }
}
