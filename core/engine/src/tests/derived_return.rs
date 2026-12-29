//! What a constructor may return (topic `derived-return`).

use crate::{TestAction, js_string, run_test_actions};

const CLASSES: &str = include_str!("derived_return.js");

#[test]
fn a_derived_constructor_returns_an_object_or_undefined() {
    run_test_actions([
        TestAction::run(CLASSES),
        TestAction::assert_eq("wrongWays()", js_string!()),
    ]);
}

#[test]
fn the_error_comes_however_the_constructor_is_reached() {
    run_test_actions([
        TestAction::run(CLASSES),
        TestAction::assert_eq(
            "outcome(() => Reflect.construct(ways.afterReadingThis(1), []))",
            js_string!("TypeError"),
        ),
        TestAction::assert_eq(
            "outcome(() => new (class extends ways.afterReadingThis(1) {})())",
            js_string!("TypeError"),
        ),
        TestAction::assert_eq(
            "outcome(() => new (ways.afterReadingThis(1).bind(null))())",
            js_string!("TypeError"),
        ),
    ]);
}

#[test]
fn a_derived_constructor_without_a_value_gives_this() {
    run_test_actions([
        TestAction::run(CLASSES),
        TestAction::assert_eq("wrongWithout()", js_string!()),
        TestAction::assert_eq(
            "outcome(() => new (ways.withoutSuper(undefined))())",
            js_string!("another ReferenceError"),
        ),
    ]);
}

#[test]
fn a_base_constructor_leaves_out_what_is_no_object() {
    run_test_actions([
        TestAction::run(CLASSES),
        TestAction::assert_eq("wrongBases()", js_string!()),
    ]);
}
