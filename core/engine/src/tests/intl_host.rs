//! `Intl` on the ICU4X line that SpiderMonkey pins, and the host's choice of the default locale and time zone
//! (topic `intl` of this fork, see `PRECK.md`).

#![cfg(feature = "intl_bundled")]

use boa_macros::js_str;

use crate::{Context, TestAction, context::HostHooks, run_test_actions, run_test_actions_with};
use std::rc::Rc;

#[test]
fn compact_notation_has_its_data() {
    // On ICU4X 2.1 the data of the compact decimal formatter is in a file of its own.
    run_test_actions([
        TestAction::assert_eq(
            "new Intl.NumberFormat('en-US', { notation: 'compact' }).format(1234)",
            js_str!("1.2K"),
        ),
        TestAction::assert_eq(
            "new Intl.NumberFormat('en-US', { notation: 'compact', compactDisplay: 'long' }).format(1234567)",
            js_str!("1.2 million"),
        ),
        TestAction::assert_eq(
            "new Intl.NumberFormat('de', { notation: 'compact', compactDisplay: 'long' }).format(2500000)",
            js_str!("2,5 Millionen"),
        ),
    ]);
}

#[test]
fn the_time_zone_that_resolved_options_gives_is_the_name_of_the_script() {
    run_test_actions([
        TestAction::assert_eq(
            "new Intl.DateTimeFormat('en-US', { timeZone: 'Europe/Stockholm' }).resolvedOptions().timeZone",
            js_str!("Europe/Stockholm"),
        ),
        // Not ICU's short forms (`utc`, `usnyc`).
        TestAction::assert_eq(
            "new Intl.DateTimeFormat('en-US', { timeZone: 'America/New_York' }).resolvedOptions().timeZone",
            js_str!("America/New_York"),
        ),
        TestAction::assert_eq(
            "new Intl.DateTimeFormat('en-US').resolvedOptions().timeZone",
            js_str!("UTC"),
        ),
    ]);
}

#[test]
fn the_text_of_a_time_has_an_ordinary_space_before_am_and_pm() {
    run_test_actions([TestAction::assert_eq(
        "new Intl.DateTimeFormat('en-US', { timeZone: 'America/New_York', hour: 'numeric', minute: '2-digit' })\
         .format(new Date(Date.UTC(2020, 0, 15, 12)))",
        js_str!("7:00 AM"),
    )]);
}

#[test]
fn a_context_without_a_choice_of_the_host_says_utc() {
    run_test_actions([TestAction::assert_eq(
        "new Intl.DateTimeFormat().resolvedOptions().timeZone",
        js_str!("UTC"),
    )]);
}

#[test]
fn the_host_chooses_the_default_locale_and_time_zone() {
    let mut context = Context::builder()
        .default_locale("sv-SE")
        .default_time_zone("Europe/Stockholm")
        .build()
        .unwrap();
    run_test_actions_with(
        [
            TestAction::assert_eq(
                "new Intl.DateTimeFormat().resolvedOptions().timeZone",
                js_str!("Europe/Stockholm"),
            ),
            TestAction::assert_eq(
                "new Intl.DateTimeFormat().resolvedOptions().locale.startsWith('sv')",
                true,
            ),
            // The locale-sensitive methods use the choice as well.
            TestAction::assert_eq("(1234.5).toLocaleString()", js_str!("1\u{a0}234,5")),
            TestAction::assert_eq(
                "new Date(Date.UTC(2020, 6, 15, 12)).toLocaleTimeString()",
                js_str!("14:00:00"),
            ),
            TestAction::assert_eq("'I'.toLocaleLowerCase()", js_str!("i")),
            // What the script names wins.
            TestAction::assert_eq(
                "new Intl.NumberFormat('en-US').format(1234.5)",
                js_str!("1,234.5"),
            ),
        ],
        &mut context,
    );

    let mut context = Context::builder().default_locale("tr").build().unwrap();
    run_test_actions_with(
        [TestAction::assert_eq(
            "'I'.toLocaleLowerCase()",
            js_str!("\u{131}"),
        )],
        &mut context,
    );
}

#[test]
fn a_default_that_is_not_valid_makes_the_build_fail() {
    assert!(
        Context::builder()
            .default_locale("not a locale!")
            .build()
            .is_err()
    );
    assert!(
        Context::builder()
            .default_time_zone("Mars/Olympus")
            .build()
            .is_err()
    );
}

/// The offsets of `Europe/Stockholm` in 2026: summer time from 29 March 01:00 to 25 October 01:00 UTC.
struct Stockholm;

impl HostHooks for Stockholm {
    fn local_timezone_offset_seconds(&self, unix_time_seconds: i64) -> i32 {
        if (1_774_746_000..1_792_890_000).contains(&unix_time_seconds) {
            7200
        } else {
            3600
        }
    }
}

fn stockholm(locale: &str) -> Context {
    Context::builder()
        .default_locale(locale)
        .default_time_zone("Europe/Stockholm")
        .host_hooks(Rc::new(Stockholm))
        .build()
        .expect("a context")
}

#[test]
fn a_local_time_around_a_change_to_or_from_summer_time() {
    run_test_actions_with(
        [
            // The clock goes from 02:00 to 03:00.
            TestAction::assert_eq(
                "new Date(2026, 2, 29, 1, 30).getTime() === Date.UTC(2026, 2, 29, 0, 30)",
                true,
            ),
            TestAction::assert_eq(
                "new Date(2026, 2, 29, 2, 30).getTime() === Date.UTC(2026, 2, 29, 1, 30)",
                true,
            ),
            TestAction::assert_eq(
                "new Date(2026, 2, 29, 3, 30).getTime() === Date.UTC(2026, 2, 29, 1, 30)",
                true,
            ),
            // The clock goes from 03:00 back to 02:00: the first 02:30 is meant.
            TestAction::assert_eq(
                "new Date(2026, 9, 25, 1, 30).getTime() === Date.UTC(2026, 9, 24, 23, 30)",
                true,
            ),
            TestAction::assert_eq(
                "new Date(2026, 9, 25, 2, 30).getTime() === Date.UTC(2026, 9, 25, 0, 30)",
                true,
            ),
            TestAction::assert_eq(
                "new Date(2026, 9, 25, 3, 30).getTime() === Date.UTC(2026, 9, 25, 2, 30)",
                true,
            ),
        ],
        &mut stockholm("en-US"),
    );
}

#[test]
fn the_texts_of_a_date_end_with_the_name_of_the_zone_of_the_host() {
    run_test_actions_with(
        [
            TestAction::assert_eq(
                "new Date(Date.UTC(2026, 0, 15, 12)).toString()",
                js_str!("Thu Jan 15 2026 13:00:00 GMT+0100 (Central European Standard Time)"),
            ),
            TestAction::assert_eq(
                "new Date(Date.UTC(2026, 6, 15, 12)).toString()",
                js_str!("Wed Jul 15 2026 14:00:00 GMT+0200 (Central European Summer Time)"),
            ),
            // The offset and the name are those of the moment, not of the local time read as UTC.
            TestAction::assert_eq(
                "new Date(Date.UTC(2026, 2, 29, 0, 30)).toTimeString()",
                js_str!("01:30:00 GMT+0100 (Central European Standard Time)"),
            ),
            TestAction::assert_eq(
                "new Intl.DateTimeFormat('en-US', { timeZoneName: 'long' }).formatToParts(Date.UTC(2026, 6, 15)).find(p => p.type === 'timeZoneName').value",
                js_str!("Central European Summer Time"),
            ),
        ],
        &mut stockholm("en-US"),
    );
}

#[test]
fn the_name_of_utc_and_of_a_zone_with_a_quarter_of_an_hour() {
    let mut utc = Context::builder()
        .default_locale("en-US")
        .default_time_zone("UTC")
        .build()
        .expect("a context");
    run_test_actions_with(
        [TestAction::assert_eq(
            "new Date(0).toString().endsWith('(Coordinated Universal Time)')",
            true,
        )],
        &mut utc,
    );
    let mut kathmandu = Context::builder()
        .default_locale("en-US")
        .default_time_zone("Asia/Kathmandu")
        .build()
        .expect("a context");
    run_test_actions_with(
        [TestAction::assert_eq(
            "new Date(0).toString().endsWith('(Nepal Time)')",
            true,
        )],
        &mut kathmandu,
    );
}

#[test]
fn a_date_of_a_context_without_a_zone_of_the_host_names_none() {
    run_test_actions([TestAction::assert_eq(
        "/GMT[+-]\\d{4}$/.test(new Date(0).toString())",
        true,
    )]);
}
