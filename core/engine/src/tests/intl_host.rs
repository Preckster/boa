//! `Intl` on the ICU4X line that SpiderMonkey pins, and the host's choice of the default locale and time zone
//! (topic `intl` of this fork, see `PRECK.md`).

#![cfg(feature = "intl_bundled")]

use std::rc::Rc;

use boa_macros::js_str;

use crate::context::HostHooks;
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

/// The offsets of a zone in 2026: summer time from `start` to `end`.
struct SummerTime {
    start: i64,
    end: i64,
    standard: i32,
    summer: i32,
}

impl HostHooks for SummerTime {
    fn local_timezone_offset_seconds(&self, unix_time_seconds: i64) -> i32 {
        if (self.start..self.end).contains(&unix_time_seconds) {
            self.summer
        } else {
            self.standard
        }
    }
}

/// From 29 March 01:00 to 25 October 01:00 UTC.
const BERLIN: SummerTime = SummerTime {
    start: 1_774_746_000,
    end: 1_792_890_000,
    standard: 3600,
    summer: 7200,
};

/// From 8 March 10:00 to 1 November 09:00 UTC.
const LOS_ANGELES: SummerTime = SummerTime {
    start: 1_772_964_000,
    end: 1_793_523_600,
    standard: -28_800,
    summer: -25_200,
};

fn zone_context(zone: &str, hooks: SummerTime) -> Context {
    Context::builder()
        .default_locale("en-US")
        .default_time_zone(zone)
        .host_hooks(Rc::new(hooks))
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
        &mut zone_context("Europe/Berlin", BERLIN),
    );
}

#[test]
fn a_local_time_after_a_change_west_of_utc() {
    run_test_actions_with(
        [TestAction::assert_eq(
            "new Date(2026, 2, 8, 4, 0).getTime() === Date.UTC(2026, 2, 8, 11, 0)",
            true,
        )],
        &mut zone_context("America/Los_Angeles", LOS_ANGELES),
    );
}

#[test]
fn the_name_of_a_named_zone_has_the_offset_of_the_moment() {
    run_test_actions_with(
        [TestAction::assert_eq(
            "new Intl.DateTimeFormat('en-US', { timeZoneName: 'long' }).formatToParts(Date.UTC(2026, 6, 15)).find(p => p.type === 'timeZoneName').value",
            js_str!("Central European Summer Time"),
        )],
        &mut zone_context("Europe/Berlin", BERLIN),
    );
}

/// A host whose offset is the same at every time.
struct FixedOffset(i32);

impl HostHooks for FixedOffset {
    fn local_timezone_offset_seconds(&self, _: i64) -> i32 {
        self.0
    }
}

#[test]
fn the_name_of_utc_and_of_a_zone_with_a_quarter_of_an_hour() {
    for (zone, offset, code) in [
        (
            "UTC",
            0,
            "new Date(0).toString().endsWith('(Coordinated Universal Time)')",
        ),
        // Nepal was 5:30 before UTC in 1970.
        (
            "Asia/Kathmandu",
            19_800,
            "new Date(0).toString().endsWith('(Nepal Time)')",
        ),
    ] {
        let mut context = Context::builder()
            .default_locale("en-US")
            .default_time_zone(zone)
            .host_hooks(Rc::new(FixedOffset(offset)))
            .build()
            .expect("a context");
        run_test_actions_with([TestAction::assert_eq(code, true)], &mut context);
    }
}
