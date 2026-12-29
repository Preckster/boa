//! Classes that have lost their parent, and chains of prototypes that do not end (topic `odd-prototypes`).

use crate::{TestAction, js_string, run_test_actions};

const CASES: &str = include_str!("odd_prototypes.js");

#[test]
fn a_class_without_a_parent_throws_a_type_error() {
    run_test_actions([
        TestAction::run(CASES),
        TestAction::assert_eq("wrong(noParent, 'TypeError')", js_string!()),
        TestAction::assert_eq("wrong(otherParent, '5')", js_string!()),
        TestAction::assert_eq("goesOn(noParent.without, TypeError)", js_string!("20 20")),
    ]);
}

#[test]
fn a_walk_along_a_circle_ends() {
    run_test_actions([
        TestAction::run(CASES),
        TestAction::assert_eq("wrong(over(circles, walks), 'RangeError')", js_string!()),
        TestAction::assert_eq(
            "goesOn(() => circles.object() instanceof Map, RangeError)",
            js_string!("20 20"),
        ),
    ]);
}

#[test]
fn a_walk_along_endless_prototypes_ends() {
    run_test_actions([
        TestAction::run(CASES),
        TestAction::assert_eq("wrong(over(endless, walks), 'RangeError')", js_string!()),
    ]);
}

#[test]
fn a_look_up_in_a_circle_ends() {
    run_test_actions([
        TestAction::run(CASES),
        TestAction::assert_eq("wrong(over(circles, lookUps), 'RangeError')", js_string!()),
    ]);
}

#[test]
fn a_long_chain_is_walked_to_its_end() {
    run_test_actions([
        TestAction::run(CASES),
        TestAction::assert("ordinary(150_000) instanceof Object"),
        TestAction::assert("Object.prototype.isPrototypeOf(ordinary(150_000))"),
        TestAction::assert("proxies(20_000) instanceof Object"),
        TestAction::assert("Object.prototype.isPrototypeOf(proxies(20_000))"),
        TestAction::assert_eq(
            "typeof Object.prototype.__lookupGetter__.call(proxies(20_000), '__proto__')",
            js_string!("function"),
        ),
        TestAction::assert_eq(
            "var keys = ''; for (const key in Object.setPrototypeOf({ a: 1 }, proxies(100))) keys += key; keys",
            js_string!("a"),
        ),
    ]);
}
