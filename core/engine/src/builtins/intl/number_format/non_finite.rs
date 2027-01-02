//! `NaN` and the two infinities, which a `Decimal` of ICU4X cannot hold.
//!
//! They are not rounded and have no digits, but the sign, the currency symbol, the unit and the
//! percent sign stand around them as around any number: `-$∞`, `NaN%`. A number that the locale
//! writes is formatted in their place, and its digits are then replaced by the symbol.

use fixed_decimal::{Decimal, Sign, SignDisplay};
use icu_locale::{
    Locale,
    subtags::{Region, Script},
};
use icu_plurals::{PluralCategory, PluralRules};
use icu_provider::{DataError, buf::BufferProvider};

use super::{FormattedNumber, NumberFormat};

/// A value that is not a finite number.
#[derive(Debug, Clone, Copy)]
pub(crate) enum NonFinite {
    NaN,
    Infinity,
    NegativeInfinity,
}

/// The number that is formatted in the place of a value that is not finite. The name of a unit
/// depends on the plural category of the number, and `NaN` and `∞` are of the category `other`:
/// 100 is of it in most locales, 1.5 in those where it is the category of the fractions.
pub(super) fn stand_in(
    locale: &Locale,
    provider: &(impl BufferProvider + ?Sized),
) -> Result<Decimal, DataError> {
    let rules = PluralRules::try_new_cardinal_with_buffer_provider(provider, locale.into())?;
    let hundred = Decimal::from(100);
    let mut one_and_a_half = Decimal::from(15);
    one_and_a_half.multiply_pow10(-1);
    Ok(
        if rules.category_for(&hundred) != PluralCategory::Other
            && rules.category_for(&one_and_a_half) == PluralCategory::Other
        {
            one_and_a_half
        } else {
            hundred
        },
    )
}

/// The `nan` symbol of CLDR 48, which the data of ICU4X does not have. The locales that are not
/// here write `NaN`.
fn nan_symbol(locale: &Locale) -> &'static str {
    let script = locale.id.script.as_ref().map(Script::as_str);
    let region = locale.id.region.as_ref().map(Region::as_str);
    // Chinese and Cantonese have the same word, in two scripts.
    let traditional = match script {
        Some(script) => script == "Hant",
        None => matches!(region, Some("TW" | "HK" | "MO")),
    };

    match locale.id.language.as_str() {
        "am" => "በቁጥር\u{a0}ሊገለጽ\u{a0}የማይችል",
        "ar" => "ليس\u{a0}رقمًا",
        "ast" => "ND",
        "bo" => "ཨང་མེན་",
        "ce" => "Терхьаш\u{a0}дац",
        "cv" => "хисеп\u{a0}мар",
        "dz" => "ཨང་མད",
        "ee" => "mnn",
        "fa" => "ناعدد",
        "fi" => "epäluku",
        "ga" => "Nuimh",
        "hy" => "ՈչԹ",
        "ka" => "არ\u{a0}არის\u{a0}რიცხვი",
        "kk" if script == Some("Arab") => "سان\u{a0}ەمەس",
        "kk" => "сан\u{a0}емес",
        "kok" if script != Some("Latn") => "0/0",
        "ky" => "сан\u{a0}эмес",
        "lo" => "ບໍ່\u{200b}ແມ່ນ\u{200b}ໂຕ\u{200b}ເລກ",
        "lv" => "NS",
        "my" => "ဂဏန်းမဟုတ်သော",
        "os" => "НН",
        "ru" => "не\u{a0}число",
        "sah" => "чыыһыла\u{a0}буотах",
        "smn" => "epiloho",
        "so" => "MaL",
        "syr" => "ܠܝܬ\u{a0}ܡܢܝܢܐ",
        "tk" => "san\u{a0}däl",
        "to" => "TF",
        "uz" if script == Some("Cyrl") => "ҳақиқий\u{a0}сон\u{a0}эмас",
        "uz" if script != Some("Arab") => "son\u{a0}emas",
        "yue" if script == Some("Hans") || region == Some("CN") && script.is_none() => "非数值",
        "yue" => "非數值",
        "zh" if traditional => "非數值",
        _ => "NaN",
    }
}

impl NumberFormat {
    /// [`PartitionNumberPattern`][spec] of a value that is not finite.
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-partitionnumberpattern
    pub(super) fn format_non_finite(&self, value: NonFinite) -> FormattedNumber {
        let (symbol, kind) = match value {
            NonFinite::NaN => (nan_symbol(&self.locale), "nan"),
            NonFinite::Infinity | NonFinite::NegativeInfinity => {
                let symbol = if self.locale.id.language.as_str() == "dz" {
                    "གྲངས་མེད"
                } else {
                    "∞"
                };
                (symbol, "infinity")
            }
        };

        let mut signed = self.stand_in.clone();
        match value {
            // `NaN` has no sign, but `signDisplay: "always"` gives it a plus.
            NonFinite::NaN => signed.set_sign(if self.sign_display == SignDisplay::Always {
                Sign::Positive
            } else {
                Sign::None
            }),
            NonFinite::Infinity => signed.apply_sign_display(self.sign_display),
            NonFinite::NegativeInfinity => {
                signed.set_sign(Sign::Negative);
                signed.apply_sign_display(self.sign_display);
            }
        }

        let number = FormattedNumber::symbol(symbol, kind);
        if self.style.is_decimal() {
            return self.formatter.format(&signed, 0).replace_digits(&number);
        }
        self.style.wrap(&signed, number)
    }
}
