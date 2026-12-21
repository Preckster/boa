//! `Intl` on the ICU4X line that SpiderMonkey pins, and the host's choice of the default locale and time zone
//! (topic `intl` of this fork, see `PRECK.md`).

#![cfg(feature = "intl_bundled")]

use boa_macros::js_str;

use crate::{Context, TestAction, run_test_actions, run_test_actions_with};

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
