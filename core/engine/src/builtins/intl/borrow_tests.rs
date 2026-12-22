//! Built-ins of `Intl` borrow their object only after the script's code has run.

use indoc::indoc;

use crate::{TestAction, run_test_actions};

/// Each script writes to (or reads) the object while one of its methods converts an argument.
/// With a borrow held across the conversion, the engine panics.
fn check(script: &'static str) {
    run_test_actions([TestAction::assert(script)]);
}

#[test]
fn plural_rules_select() {
    check(indoc! {r#"
        var d = new Intl.PluralRules('en');
        d.select({ valueOf() { d.x = 1; return 1; } }) === 'one' && d.x === 1
    "#});
}

#[test]
fn plural_rules_select_range() {
    check(indoc! {r#"
        var d = new Intl.PluralRules('en');
        d.selectRange({ valueOf() { d.x = 1; return 1; } }, { valueOf() { d.y = 1; return 2; } })
            === 'other' && d.x === 1 && d.y === 1
    "#});
}

#[test]
fn list_format_format() {
    check(indoc! {r#"
        var f = new Intl.ListFormat('en');
        f.format({ *[Symbol.iterator]() { f.x = 1; yield 'a'; yield 'b'; } }) === 'a and b'
    "#});
}

#[test]
fn list_format_format_to_parts() {
    check(indoc! {r#"
        var f = new Intl.ListFormat('en');
        f.formatToParts({ *[Symbol.iterator]() { f.x = 1; yield 'a'; } })[0].value === 'a'
    "#});
}

#[test]
fn relative_time_format_format() {
    check(indoc! {r#"
        var f = new Intl.RelativeTimeFormat('en');
        f.format({ valueOf() { f.x = 1; return 1; } }, { toString() { f.y = 1; return 'day'; } })
            === 'in 1 day' && f.x === 1 && f.y === 1
    "#});
}

#[test]
fn relative_time_format_format_to_parts() {
    check(indoc! {r#"
        var f = new Intl.RelativeTimeFormat('en');
        f.formatToParts({ valueOf() { f.x = 1; return 1; } }, 'day')[0].value === 'in '
    "#});
}

#[test]
fn collator_compare() {
    check(indoc! {r#"
        var c = new Intl.Collator('en');
        c.compare({ toString() { c.x = 1; return 'a'; } }, { toString() { c.y = 1; return 'b'; } })
            === -1 && c.x === 1 && c.y === 1
    "#});
}

#[test]
fn segments_containing() {
    check(indoc! {r#"
        var s = new Intl.Segmenter('en', { granularity: 'word' });
        var t = s.segment('one two');
        t.containing({ valueOf() { t.x = 1; s.x = 1; return 5; } }).segment === 'two'
    "#});
}

#[test]
fn segmenter_segment() {
    check(indoc! {r#"
        var s = new Intl.Segmenter('en');
        s.segment({ toString() { s.x = 1; return 'a'; } }).containing(0).segment === 'a'
    "#});
}
