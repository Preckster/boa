use icu_decimal::provider::DecimalSymbolsV1;
use icu_locale::{
    Locale, extensions_unicode_key as key, extensions_unicode_value as value, locale,
    preferences::extensions::unicode::keywords::NumberingSystem,
};
use icu_plurals::provider::PluralsCardinalV1;
use icu_provider::{
    DataIdentifierBorrowed, DataLocale, DataProvider, DataRequest, DataRequestMetadata,
    prelude::icu_locale_core::{LanguageIdentifier, extensions::unicode},
};

use crate::{
    Context, TestAction,
    builtins::intl::{
        Service, ServicePreferences,
        locale::{available::LOCALES, default_locale, is_cldr_locale, resolve_locale},
        options::{IntlOptions, LocaleMatcher},
    },
    context::icu::IntlProvider,
    js_string, run_test_actions, run_test_actions_with,
};

#[derive(Debug, Copy, Clone)]
struct TestPreferences {
    nu: Option<NumberingSystem>,
}

impl From<&Locale> for TestPreferences {
    fn from(value: &Locale) -> Self {
        Self {
            nu: value
                .extensions
                .unicode
                .keywords
                .get(&unicode::key!("nu"))
                .and_then(|nu| NumberingSystem::try_from(nu.clone()).ok()),
        }
    }
}

impl ServicePreferences for TestPreferences {
    fn validate(&mut self, id: &LanguageIdentifier, provider: &IntlProvider) {
        if self.nu.is_some() {
            return;
        }

        let locale = &DataLocale::from(id);
        let req = DataRequest {
            id: DataIdentifierBorrowed::for_locale(locale),
            metadata: DataRequestMetadata::default(),
        };
        let data = DataProvider::<DecimalSymbolsV1>::load(provider, req).unwrap();
        let preferred = data.payload.get().numsys();
        self.nu = Some(
            NumberingSystem::try_from(unicode::Value::try_from_str(preferred).unwrap()).unwrap(),
        );
    }

    fn as_unicode(&self) -> unicode::Unicode {
        let mut exts = unicode::Unicode::new();
        if let Some(nu) = self.nu {
            exts.keywords.set(unicode::key!("nu"), nu.into());
        }
        exts
    }

    fn extended(&self, other: &Self) -> Self {
        let mut result = *self;
        if result.nu.is_none() {
            result.nu = other.nu;
        }
        result
    }

    fn intersection(&self, other: &Self) -> Self {
        let mut inter = *self;
        if inter.nu != other.nu {
            inter.nu.take();
        }
        inter
    }
}

struct TestService;

impl Service for TestService {
    type LangMarker = PluralsCardinalV1;

    type Preferences = TestPreferences;
}

#[test]
fn locale_resolution() {
    let provider = IntlProvider::try_new_buffer(boa_icu_provider::buffer());
    let mut default = default_locale(provider.locale_canonicalizer().unwrap());

    default
        .extensions
        .unicode
        .keywords
        .set(key!("nu"), value!("latn"));

    // test lookup
    let mut options = IntlOptions {
        matcher: LocaleMatcher::Lookup,
        preferences: TestPreferences {
            nu: Some(NumberingSystem::try_from(value!("latn")).unwrap()),
        },
    };
    let locale = resolve_locale::<TestService>([], &mut options, &provider).unwrap();
    assert_eq!(locale, default);

    // test best fit
    let mut options = IntlOptions {
        matcher: LocaleMatcher::BestFit,
        preferences: TestPreferences {
            nu: Some(NumberingSystem::try_from(value!("latn")).unwrap()),
        },
    };

    let locale = resolve_locale::<TestService>([], &mut options, &provider).unwrap();
    assert_eq!(locale, default);

    // requested: [es-ES]
    let mut options = IntlOptions {
        matcher: LocaleMatcher::Lookup,
        preferences: TestPreferences { nu: None },
    };

    let locale =
        resolve_locale::<TestService>([locale!("bn-Arab")], &mut options, &provider).unwrap();
    assert_eq!(locale, "bn-u-nu-beng".parse().unwrap());
}

#[test]
fn cldr_locales_are_sorted() {
    assert!(LOCALES.is_sorted());
    for name in LOCALES {
        assert!(is_cldr_locale(&name.parse().unwrap()), "{name}");
    }
    assert!(!is_cldr_locale(&"de-US".parse().unwrap()));
}

const SERVICES: &str = r#"
    const resolved = (name, locale, options) =>
        new Intl[name](locale, { type: name === "DisplayNames" ? "region" : undefined, ...options })
            .resolvedOptions().locale;
    const services = ["NumberFormat", "DateTimeFormat", "PluralRules", "ListFormat", "RelativeTimeFormat",
        "DurationFormat", "Segmenter", "DisplayNames"];
    const everywhere = (locale, options) =>
        [...new Set(services.map(name => resolved(name, locale, options)))].join();
"#;

// What SpiderMonkey 153 and V8 give, but for `PluralRules` and `ListFormat`, where V8 has shorter lists.
#[test]
fn resolved_locale_keeps_the_region() {
    for (locale, expected) in [
        ("de-DE", "de-DE"),
        ("fa-IR", "fa-IR"),
        ("hi-IN", "hi-IN"),
        ("my-MM", "my-MM"),
        ("es-ES", "es-ES"),
        ("de-AT", "de-AT"),
        ("en-AU", "en-AU"),
        ("pt-PT", "pt-PT"),
        ("ar-001", "ar-001"),
        ("nb-NO", "nb-NO"),
        ("zh-TW", "zh-TW"),
        ("zh-CN", "zh-CN"),
        ("zh-Hans-CN", "zh-Hans-CN"),
        ("sr-RS", "sr-RS"),
        ("yue-MO", "yue-MO"),
        // Not in CLDR's list: the longest prefix that is.
        ("de-US", "de"),
        ("zh-US", "zh"),
        ("de-Latn-DE", "de"),
        ("de-DE-1996", "de-DE"),
        ("xx-DE", "en-US"),
        ("und", "en-US"),
    ] {
        for matcher in ["lookup", "best fit"] {
            let mut context = Context::builder().default_locale("en-US").build().unwrap();
            run_test_actions_with(
                [
                    TestAction::run(SERVICES),
                    TestAction::assert_eq(
                        format!("everywhere('{locale}', {{ localeMatcher: '{matcher}' }})"),
                        crate::JsString::from(expected),
                    ),
                ],
                &mut context,
            );
        }
    }
}

// ICU's list for collations names few regions, so that both engines give `de` for `de-DE`.
#[test]
fn resolved_locale_of_collator() {
    for (locale, expected) in [
        ("de-DE", "de"),
        ("de-AT", "de-AT"),
        ("en-US", "en-US"),
        ("fr-CA", "fr-CA"),
        // Not in ICU's list, but the data has an entry of its own.
        ("yue-Hans", "yue-Hans"),
        ("nb", "nb"),
        ("nb-NO", "nb-NO"),
        ("sr-Latn-RS", "sr-Latn-RS"),
        ("zh-CN", "zh-CN"),
        ("zh-TW", "zh-TW"),
    ] {
        run_test_actions([TestAction::assert_eq(
            format!("new Intl.Collator('{locale}').resolvedOptions().locale"),
            crate::JsString::from(expected),
        )]);
    }
}

#[test]
fn supported_locales_of_every_service() {
    run_test_actions([
        TestAction::run(SERVICES),
        TestAction::assert_eq(
            "[...new Set(services.map(name => Intl[name].supportedLocalesOf(\
             ['de-DE', 'de-US', 'sd-IN', 'zh-TW', 'bn-Arab', 'de-DE-u-nu-arab', 'xx-DE', 'und']).join()))].join(' ')",
            js_string!("de-DE,de-US,sd-IN,zh-TW,bn-Arab,de-DE-u-nu-arab"),
        ),
    ]);
}

// The region was lost where the numbers of a locale are its parent's, and its dates with it.
#[test]
fn formats_of_a_region() {
    for (source, expected) in [
        (
            "new Intl.DisplayNames('zh-CN', { type: 'region' }).of('DE')",
            "德国",
        ),
        (
            "new Intl.NumberFormat('de-AT').format(1234567.5)",
            "1\u{a0}234\u{a0}567,5",
        ),
        (
            "new Intl.NumberFormat('de-CH').format(1234567.5)",
            "1'234'567.5",
        ),
        (
            "new Intl.NumberFormat('en-IN').format(1234567.5)",
            "12,34,567.5",
        ),
        (
            "new Intl.NumberFormat('pt-PT').format(1234567.5)",
            "1\u{a0}234\u{a0}567,5",
        ),
        (
            "new Intl.NumberFormat('es-MX').format(1234567.5)",
            "1,234,567.5",
        ),
        (
            "new Intl.DateTimeFormat('de-AT', { month: 'long', timeZone: 'UTC' }).format(0)",
            "Jänner",
        ),
        (
            "new Intl.DateTimeFormat('en-AU', { timeZone: 'UTC' }).format(0)",
            "01/01/1970",
        ),
    ] {
        run_test_actions([TestAction::assert_eq(
            source,
            crate::JsString::from(expected),
        )]);
    }
}
