//! `Intl.DisplayNames`: the names of languages, regions, scripts, currencies, calendars and the
//! fields of a date.
//!
//! More information:
//!  - [ECMAScript reference][spec]
//!  - [MDN documentation][mdn]
//!
//! [spec]: https://tc39.es/ecma402/#intl-displaynames-objects
//! [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Global_Objects/Intl/DisplayNames

use boa_gc::{Finalize, Trace};
use cow_utils::CowUtils;
use icu_locale::{
    LanguageIdentifier, Locale, langid as language_identifier,
    subtags::{Region, Script},
};
use smallvec::smallvec;

use crate::{
    Context, JsArgs, JsData, JsExpect, JsNativeError, JsResult, JsString, JsValue,
    builtins::{
        Array, BuiltInBuilder, BuiltInConstructor, BuiltInObject, IntrinsicObject, OrdinaryObject,
        intl::options::LocaleMatcher,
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

use super::{locale::canonicalize_locale_list, options::coerce_options_to_object};

mod names;
use names::{Names, best_available};

/// An option that is one of a list of strings.
macro_rules! string_option {
    ($(#[$doc:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum $name {
            $($variant),+
        }

        impl $name {
            const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }
        }

        impl OptionType for $name {
            fn from_value(value: JsValue, context: &mut Context) -> JsResult<Self> {
                match value.to_string(context)?.to_std_string_escaped().as_str() {
                    $($text => Ok(Self::$variant),)+
                    other => Err(JsNativeError::range()
                        .with_message(format!(
                            "`{other}` is not a value of the option `{}`",
                            stringify!($name)
                        ))
                        .into()),
                }
            }
        }
    };
}

string_option!(
    /// The `style` option.
    Style { Long => "long", Short => "short", Narrow => "narrow" }
);
string_option!(
    /// The `type` option.
    Type {
        Language => "language",
        Region => "region",
        Script => "script",
        Currency => "currency",
        Calendar => "calendar",
        DateTimeField => "dateTimeField",
    }
);
string_option!(
    /// The `fallback` option.
    Fallback { Code => "code", None => "none" }
);
string_option!(
    /// The `languageDisplay` option.
    LanguageDisplay { Dialect => "dialect", Standard => "standard" }
);

/// `Intl.DisplayNames` objects.
#[derive(Debug, Trace, Finalize, JsData)]
// Safety: `DisplayNames` only contains non-traceable types.
#[boa_gc(unsafe_empty_trace)]
pub(crate) struct DisplayNames {
    locale: Locale,
    style: Style,
    typ: Type,
    fallback: Fallback,
    language_display: LanguageDisplay,
    names: Names,
}

impl IntrinsicObject for DisplayNames {
    fn init(realm: &Realm) {
        BuiltInBuilder::from_standard_constructor::<Self>(realm)
            .static_method(
                Self::supported_locales_of,
                js_string!("supportedLocalesOf"),
                1,
            )
            .property(
                JsSymbol::to_string_tag(),
                js_string!("Intl.DisplayNames"),
                Attribute::CONFIGURABLE,
            )
            .method(Self::of, js_string!("of"), 1)
            .method(Self::resolved_options, js_string!("resolvedOptions"), 0)
            .build();
    }

    fn get(intrinsics: &Intrinsics) -> JsObject {
        Self::STANDARD_CONSTRUCTOR(intrinsics.constructors()).constructor()
    }
}

impl BuiltInObject for DisplayNames {
    const NAME: JsString = StaticJsStrings::DISPLAY_NAMES;
}

impl BuiltInConstructor for DisplayNames {
    const CONSTRUCTOR_ARGUMENTS: usize = 2;
    const PROTOTYPE_STORAGE_SLOTS: usize = 3;
    const CONSTRUCTOR_STORAGE_SLOTS: usize = 1;

    const STANDARD_CONSTRUCTOR: fn(&StandardConstructors) -> &StandardConstructor =
        StandardConstructors::display_names;

    /// [`Intl.DisplayNames ( locales, options )`][spec]
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-Intl.DisplayNames
    fn constructor(
        new_target: &JsValue,
        args: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        // 1. If NewTarget is undefined, throw a TypeError exception.
        if new_target.is_undefined() {
            return Err(JsNativeError::typ()
                .with_message("cannot call `Intl.DisplayNames` constructor without `new`")
                .into());
        }

        // 2. Let displayNames be ? OrdinaryCreateFromConstructor(NewTarget, "%Intl.DisplayNames.prototype%", ...).
        let prototype = get_prototype_from_constructor(
            new_target,
            StandardConstructors::display_names,
            context,
        )?;

        // 3. Let requestedLocales be ? CanonicalizeLocaleList(locales).
        let requested_locales = canonicalize_locale_list(args.get_or_undefined(0), context)?;

        // 4. If options is undefined, throw a TypeError exception.
        // 5. Set options to ? GetOptionsObject(options).
        let options = args.get_or_undefined(1);
        if options.is_undefined() {
            return Err(JsNativeError::typ()
                .with_message("`Intl.DisplayNames` requires an options object")
                .into());
        }
        let options = get_options_object(options)?;

        // 7. Let matcher be ? GetOption(options, "localeMatcher", string, « "lookup", "best fit" », "best fit").
        // Both are the lookup here.
        get_option::<LocaleMatcher>(&options, js_string!("localeMatcher"), context)?;
        // 9. Let r be ResolveLocale(...): the locales are those that the names are in.
        let locale = match requested_locales.iter().find_map(best_available) {
            Some(locale) => locale,
            None => best_available(&context.intl_provider().default_locale()?)
                .unwrap_or_else(|| Locale::from(language_identifier!("en"))),
        };

        // 10. Let style be ? GetOption(options, "style", string, « "narrow", "short", "long" », "long").
        let style = get_option(&options, js_string!("style"), context)?.unwrap_or(Style::Long);
        // 12. Let type be ? GetOption(options, "type", string, « ... », undefined).
        // 13. If type is undefined, throw a TypeError exception.
        let typ = get_option(&options, js_string!("type"), context)?.ok_or_else(|| {
            JsNativeError::typ().with_message("`Intl.DisplayNames` requires the option `type`")
        })?;
        // 15. Let fallback be ? GetOption(options, "fallback", string, « "code", "none" », "code").
        let fallback =
            get_option(&options, js_string!("fallback"), context)?.unwrap_or(Fallback::Code);
        // 24. Let languageDisplay be ? GetOption(options, "languageDisplay", string, « "dialect", "standard" », "dialect").
        let language_display = get_option(&options, js_string!("languageDisplay"), context)?
            .unwrap_or(LanguageDisplay::Dialect);

        let names = Names::of_locale(&locale);
        Ok(JsObject::from_proto_and_data_with_shared_shape(
            context.root_shape(),
            prototype,
            Self {
                locale,
                style,
                typ,
                fallback,
                language_display,
                names,
            },
        )
        .into())
    }
}

/// The canonical code, and its name if the locale has one.
type Named<'a> = (String, Option<std::borrow::Cow<'a, str>>);

impl DisplayNames {
    /// [`Intl.DisplayNames.supportedLocalesOf ( locales [ , options ] )`][spec]
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-Intl.DisplayNames.supportedLocalesOf
    fn supported_locales_of(
        _: &JsValue,
        args: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let requested_locales = canonicalize_locale_list(args.get_or_undefined(0), context)?;
        let options = coerce_options_to_object(args.get_or_undefined(1), context)?;
        get_option::<LocaleMatcher>(&options, js_string!("localeMatcher"), context)?;
        let supported: Vec<JsValue> = requested_locales
            .into_iter()
            .filter(|locale| best_available(locale).is_some())
            .map(|locale| js_string!(locale.to_string()).into())
            .collect();
        Ok(Array::create_array_from_list(supported, context).into())
    }

    /// [`Intl.DisplayNames.prototype.of ( code )`][spec]
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-Intl.DisplayNames.prototype.of
    fn of(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        let object = this.as_object();
        let object = object
            .as_ref()
            .filter(|object| object.is::<Self>())
            .ok_or_else(|| {
                JsNativeError::typ()
                    .with_message("`of` can only be called on a `DisplayNames` object")
            })?;

        // 3. Let code be ? ToString(code).
        let code = args.get_or_undefined(0).to_string(context)?;
        let code = code.to_std_string_escaped();

        // Borrowed only now: the conversion runs the page's code, which may write to the object.
        let display_names = object
            .downcast_ref::<Self>()
            .js_expect("the type was checked above")?;

        // 4. Let code be ? CanonicalCodeForDisplayNames(displayNames.[[Type]], code).
        let named = match display_names.typ {
            Type::Language => display_names.language(&code, context)?,
            Type::Region => display_names.region(&code, context)?,
            Type::Script => display_names.script(&code),
            Type::Currency => display_names.currency(&code),
            Type::Calendar => display_names.calendar(&code),
            Type::DateTimeField => display_names.date_time_field(&code),
        };
        let Some((code, name)) = named else {
            return Err(JsNativeError::range()
                .with_message(format!(
                    "invalid value \"{code}\" for option {}",
                    display_names.typ.as_str()
                ))
                .into());
        };

        Ok(match (name, display_names.fallback) {
            (Some(name), _) => JsString::from(&*name).into(),
            (None, Fallback::Code) => JsString::from(code.as_str()).into(),
            (None, Fallback::None) => JsValue::undefined(),
        })
    }

    /// The tables of the names for the style, the one of the style first.
    fn tables(&self, long: &'static str, short: &'static str) -> Vec<&'static str> {
        match self.style {
            Style::Long => vec![long],
            Style::Short | Style::Narrow => vec![short, long],
        }
    }

    /// `None` where `code` is not a `unicode_language_id`.
    fn language(&self, code: &str, context: &mut Context) -> JsResult<Option<Named<'_>>> {
        let Ok(id) = code.parse::<LanguageIdentifier>() else {
            return Ok(None);
        };
        let mut locale = Locale::from(id);
        context
            .intl_provider()
            .locale_canonicalizer()?
            .canonicalize(&mut locale);
        let id = locale.id;
        let code = id.to_string();

        let language = id.language.as_str();
        let script = id.script.as_ref().map(Script::as_str);
        let region = id.region.as_ref().map(Region::as_str);
        let tables = self.tables("l", "ls");

        // A dialect has a name of its own (`en-GB`, "British English").
        let mut base = id.clone();
        base.variants.clear();
        let dialect = (self.language_display == LanguageDisplay::Dialect
            && (script.is_some() || region.is_some()))
        .then(|| self.names.first(&tables, &base.to_string()))
        .flatten();
        let (name, script, region) = match dialect {
            Some(name) => (Some(name), None, None),
            None => (
                self.names
                    .first(&tables, language)
                    .filter(|_| language != "und"),
                script,
                region,
            ),
        };
        let Some(name) = name else {
            return Ok(Some((code, None)));
        };

        // The rest of the code, in parentheses after the name. A part with no name makes the
        // whole code have none.
        let script = script.map(|script| self.names.first(&self.tables("s", "ss"), script));
        let region = region.map(|region| self.names.first(&self.tables("r", "rs"), region));
        let variants = id.variants.iter().map(|variant| {
            self.names
                .get("v", &variant.as_str().cow_to_ascii_uppercase())
        });
        let Some(qualifiers) = script
            .into_iter()
            .chain(region)
            .chain(variants)
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(Some((code, None)));
        };
        if qualifiers.is_empty() {
            return Ok(Some((code, Some(name.into()))));
        }

        // Parentheses in a name become brackets inside the parentheses of the pattern.
        let brackets = |text: &str| {
            text.chars()
                .map(|c| match c {
                    '(' => '[',
                    ')' => ']',
                    '（' => '［',
                    '）' => '］',
                    other => other,
                })
                .collect::<String>()
        };
        let separator = self.names.get("q", "").unwrap_or("{0}, {1}");
        let qualifiers = qualifiers
            .into_iter()
            .map(brackets)
            .reduce(|all, next| {
                separator
                    .cow_replace("{0}", &all)
                    .cow_replace("{1}", &next)
                    .into_owned()
            })
            .unwrap_or_default();
        let name = self
            .names
            .get("p", "")
            .unwrap_or("{0} ({1})")
            .cow_replace("{0}", &brackets(name))
            .cow_replace("{1}", &qualifiers)
            .into_owned();
        Ok(Some((code, Some(name.into()))))
    }

    /// `None` where `code` is not a `unicode_region_subtag`.
    fn region(&self, code: &str, context: &mut Context) -> JsResult<Option<Named<'_>>> {
        let alpha = code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic());
        let digit = code.len() == 3 && code.bytes().all(|b| b.is_ascii_digit());
        if !alpha && !digit {
            return Ok(None);
        }
        let mut code = code.cow_to_ascii_uppercase().into_owned();
        // A region that was renamed or split (`BU`, `SU`) has the name of its successor.
        if let Ok(mut locale) = format!("und-{code}").parse::<Locale>() {
            context
                .intl_provider()
                .locale_canonicalizer()?
                .canonicalize(&mut locale);
            if let Some(region) = locale.id.region {
                region.as_str().clone_into(&mut code);
            }
        }
        let name = self.names.first(&self.tables("r", "rs"), &code);
        Ok(Some((code, name.map(Into::into))))
    }

    /// `None` where `code` is not a `unicode_script_subtag`.
    fn script(&self, code: &str) -> Option<Named<'_>> {
        if code.len() != 4 || !code.bytes().all(|b| b.is_ascii_alphabetic()) {
            return None;
        }
        let mut code = code.cow_to_ascii_lowercase().into_owned();
        code[..1].make_ascii_uppercase();
        // The name of a script that stands alone differs from the name in a language's: "Simplified
        // Han", and "Chinese (Simplified)". SpiderMonkey has the first only in the long style.
        let tables: &[&str] = match self.style {
            Style::Long => &["sa", "s"],
            Style::Short | Style::Narrow => &["ss", "s"],
        };
        let name = self.names.first(tables, &code);
        Some((code, name.map(Into::into)))
    }

    /// `None` where `code` is not three letters.
    fn currency(&self, code: &str) -> Option<Named<'_>> {
        if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_alphabetic()) {
            return None;
        }
        let code = code.cow_to_ascii_uppercase().into_owned();
        // The short and narrow styles give the symbol.
        let tables: &[&str] = match self.style {
            Style::Long => &["c"],
            Style::Short => &["cs"],
            Style::Narrow => &["cn", "cs"],
        };
        let name = self.names.first(tables, &code);
        Some((code, name.map(Into::into)))
    }

    /// `None` where `code` does not match the type of a Unicode locale extension.
    fn calendar(&self, code: &str) -> Option<Named<'_>> {
        let part = |part: &str| {
            (3..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
        };
        if !code.split('-').all(part) {
            return None;
        }
        let code = code.cow_to_ascii_lowercase().into_owned();
        // CLDR's JSON files have the old names of two calendars.
        let key = match code.as_str() {
            "gregory" => "gregorian",
            "ethioaa" => "ethiopic-amete-alem",
            "islamicc" => "islamic-civil",
            // SpiderMonkey has no name for it.
            "islamic-rgsa" => "",
            other => other,
        };
        let name = self.names.get("k", key);
        Some((code, name.map(Into::into)))
    }

    /// `None` where `code` is not one of the fields.
    fn date_time_field(&self, code: &str) -> Option<Named<'_>> {
        let field = match code {
            "era" | "year" | "quarter" | "month" | "weekday" | "day" | "hour" | "minute"
            | "second" => code,
            "weekOfYear" => "week",
            "dayPeriod" => "dayperiod",
            "timeZoneName" => "zone",
            _ => return None,
        };
        let tables: &[&str] = match self.style {
            Style::Long => &["f"],
            Style::Short => &["fs", "f"],
            Style::Narrow => &["fn", "f"],
        };
        let name = self.names.first(tables, field);
        Some((code.to_owned(), name.map(Into::into)))
    }

    /// [`Intl.DisplayNames.prototype.resolvedOptions ( )`][spec]
    ///
    /// [spec]: https://tc39.es/ecma402/#sec-Intl.DisplayNames.prototype.resolvedOptions
    fn resolved_options(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        let object = this.as_object();
        let display_names = object
            .as_ref()
            .and_then(|object| object.downcast_ref::<Self>())
            .ok_or_else(|| {
                JsNativeError::typ()
                    .with_message("`resolvedOptions` can only be called on a `DisplayNames` object")
            })?;

        let options = context
            .intrinsics()
            .templates()
            .ordinary_object()
            .create(OrdinaryObject, smallvec![]);
        let language_display = (display_names.typ == Type::Language)
            .then(|| ("languageDisplay", display_names.language_display.as_str()));
        let locale = display_names.locale.to_string();
        for (name, value) in [
            ("locale", locale.as_str()),
            ("style", display_names.style.as_str()),
            ("type", display_names.typ.as_str()),
            ("fallback", display_names.fallback.as_str()),
        ]
        .into_iter()
        .chain(language_display)
        {
            options
                .create_data_property_or_throw(js_string!(name), js_string!(value), context)
                .js_expect("operation must not fail per the spec")?;
        }
        Ok(options.into())
    }
}

#[cfg(test)]
mod tests;
