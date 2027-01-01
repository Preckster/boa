//! `Intl.supportedValuesOf` and what an `Intl.Locale` says about its locale.
#![allow(unused_crate_dependencies)]
#![cfg(feature = "intl_bundled")]

use boa_engine::{Context, Source};

/// Runs `script`, which gives the empty text if all is well and says what is wrong if not.
fn check(script: &str) {
    let mut context = Context::default();
    let result = context
        .eval(Source::from_bytes(script))
        .expect("the script runs");
    let result = result.as_string().expect("a text").to_std_string_escaped();
    assert_eq!(result, "");
}

#[test]
fn every_supported_value_is_taken() {
    check(
        r#"
        const wrong = [];
        const locales = ["en", "ar", "bn", "de", "es", "fi", "ja", "kn", "ko", "ln", "si", "sv", "vi", "zh"];
        const takes = {
            calendar: v => new Intl.DateTimeFormat("en", {calendar: v}).resolvedOptions().calendar === v,
            collation: v => locales.some(l => new Intl.Collator(l, {collation: v}).resolvedOptions().collation === v),
            currency: v => typeof new Intl.DisplayNames("en", {type: "currency", fallback: "none"}).of(v) === "string",
            numberingSystem: v => [Intl.DateTimeFormat, Intl.NumberFormat, Intl.RelativeTimeFormat]
                .every(F => new F("en", {numberingSystem: v}).resolvedOptions().numberingSystem === v),
            timeZone: v => new Intl.DateTimeFormat("en", {timeZone: v}).resolvedOptions().timeZone === v,
            unit: v => new Intl.NumberFormat("en", {style: "unit", unit: v}).format(1).length > 0,
        };
        // The formatters have the digits of fewer numbering systems than the standard lists, and
        // `Intl.DateTimeFormat` does not have these two calendars yet.
        const digits = ["arab", "arabext", "beng", "deva", "latn", "mymr", "thai"];
        const checked = {
            calendar: vs => vs.filter(v => v !== "ethioaa" && v !== "iso8601"),
            numberingSystem: vs => digits.filter(v => vs.includes(v) || wrong.push("no " + v) === 0),
        };
        for (const [key, take] of Object.entries(takes)) {
            const values = Intl.supportedValuesOf(key);
            if (values.length < 5) wrong.push(key + " is short");
            if (String(values) !== String([...new Set(values)].sort())) wrong.push(key + " is not sorted");
            for (const v of (checked[key] ?? (vs => vs))(values)) {
                try { if (!take(v)) wrong.push(key + " " + v); } catch (e) { wrong.push(key + " " + v + " " + e); }
            }
        }
        try { Intl.supportedValuesOf("calendars"); wrong.push("no RangeError"); }
        catch (e) { if (!(e instanceof RangeError)) wrong.push(String(e)); }
        wrong.join("; ")
        "#,
    );
}

#[test]
fn a_locale_says_what_is_in_use() {
    check(
        r#"
        const wrong = [];
        const is = (what, want) => {
            const got = JSON.stringify(eval(what)) ?? "undefined";
            if (got !== want) wrong.push(what + " is " + got);
        };
        const L = tag => `new Intl.Locale("${tag}")`;
        is(L("th") + ".getCalendars()", '["buddhist","gregory"]');
        is(L("en-US-u-rg-thzzzz") + ".getCalendars()", '["buddhist","gregory"]');
        is(L("fa-u-sd-inka") + ".getCalendars()", '["gregory","indian"]');
        is(L("en-u-ca-hebrew") + ".getCalendars()", '["hebrew"]');
        is(L("und") + ".getCollations()", '["emoji","eor"]');
        is(L("de") + ".getCollations()", '["emoji","eor","phonebk"]');
        is(L("en-u-co") + ".getCollations()", '[""]');
        is(L("en-u-co") + ".collation", '""');
        is(L("en-US") + ".getHourCycles()", '["h12"]');
        is(L("en-GB") + ".getHourCycles()", '["h23"]');
        is(L("en-US-u-hc-h11") + ".getHourCycles()", '["h11"]');
        is(L("en") + ".getNumberingSystems()", '["latn"]');
        is(L("en-u-nu-thai") + ".getNumberingSystems()", '["thai"]');
        is(L("he") + ".getTextInfo()", '{"direction":"rtl"}');
        is(L("en") + ".getTextInfo()", '{"direction":"ltr"}');
        is(L("ar-Zzzz") + ".getTextInfo().direction", "undefined");
        is(L("und") + ".getTextInfo().direction", '"ltr"');
        is(L("pa-PK") + ".getTextInfo().direction", '"rtl"');
        is(L("en-AT") + ".getTimeZones()", '["Europe/Vienna"]');
        is(L("en") + ".getTimeZones()", "undefined");
        is(L("en-US") + ".getWeekInfo()", '{"firstDay":7,"weekend":[6,7]}');
        is(L("de-DE") + ".getWeekInfo()", '{"firstDay":1,"weekend":[6,7]}');
        is(L("de-DE-u-fw-wed") + ".getWeekInfo().firstDay", "3");
        is(L("de") + ".firstDayOfWeek", "undefined");
        is('new Intl.Locale("en", {firstDayOfWeek: 0}).toString()', '"en-u-fw-sun"');
        is('new Intl.Locale("en", {firstDayOfWeek: "5"}).firstDayOfWeek', '"fri"');
        for (const day of ["", "m", 8, "mo", -1, "abc-de"]) {
            try { new Intl.Locale("en", {firstDayOfWeek: day}); wrong.push("took " + day); }
            catch (e) { if (!(e instanceof RangeError)) wrong.push(String(e)); }
        }
        for (const name of ["getCalendars", "getCollations", "getHourCycles", "getNumberingSystems",
                            "getTextInfo", "getTimeZones", "getWeekInfo"]) {
            try { Intl.Locale.prototype[name].call({}); wrong.push(name + " took an object"); }
            catch (e) { if (!(e instanceof TypeError)) wrong.push(String(e)); }
        }
        wrong.join("; ")
        "#,
    );
}
