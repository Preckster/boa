//! A `switch` over integer literals jumps by a table; it has to choose as `===` does.

use crate::{TestAction, run_test_actions};
use indoc::indoc;

/// The same cases twice: `table` has literals, `compared` has the same numbers as bindings,
/// which the compiler compares one after the other.
const BOTH: &str = indoc! {r#"
    const [m2, c0, c1, c2, c3, c5] = [-2, 0, 1, 2, 3, 5];
    function table(v) {
        let out = "";
        switch (v) {
            case 1: out += "a";
            case 2: out += "b"; break;
            default: out += "d";
            case 3: out += "c"; break;
            case 0: return "zero";
            case 5: out += "f"; break;
            case 1: out += "second one"; break;
        }
        return out;
    }
    function compared(v) {
        let out = "";
        switch (v) {
            case c1: out += "a";
            case c2: out += "b"; break;
            default: out += "d";
            case c3: out += "c"; break;
            case c0: return "zero";
            case c5: out += "f"; break;
            case c1: out += "second one"; break;
        }
        return out;
    }
    const values = [-1, 0, -0, 1, 1.0, 1.5, 2, 3, 4, 5, 6, 2 ** 31 - 1, -(2 ** 31),
        2 ** 32 + 1, 2 ** 64, NaN, Infinity, -Infinity, "1", 1n, true, null, undefined, {},
        { valueOf() { return 1; } }];
    const chosen = (f) => values.map((v) => f(v)).join();
"#};

#[test]
fn a_table_chooses_as_strict_equality_does() {
    run_test_actions([
        TestAction::run(BOTH),
        TestAction::assert("chosen(table) === chosen(compared)"),
        TestAction::assert_eq("table(-0)", crate::js_str!("zero")),
        TestAction::assert_eq("table(6 / 3)", crate::js_str!("b")),
        TestAction::assert_eq("table(0.5 + 0.5)", crate::js_str!("ab")),
        TestAction::assert_eq("table(4)", crate::js_str!("dc")),
        TestAction::assert_eq("table(-7)", crate::js_str!("dc")),
        TestAction::assert_eq("table(\'1\')", crate::js_str!("dc")),
    ]);
}

#[test]
fn a_table_without_a_default_and_in_a_loop() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            let seen = "";
            for (let i = 0; i < 14; i++) {
                switch (i) {
                    case 2: seen += "a"; continue;
                    case 3: seen += "b"; break;
                    case 5: seen += "c"; break;
                    case 6: seen += "d"; break;
                    case 7: seen += "e"; break;
                }
                seen += ".";
            }
        "#}),
        TestAction::assert_eq("seen", crate::js_str!("..ab..c.d.e.......")),
    ]);
}

#[test]
fn a_table_gives_the_value_of_the_switch() {
    run_test_actions([
        TestAction::assert_eq(
            "eval('switch (3) { case 1: 1; case 2: 2; case 3: 30; case 4: 40; break; case 5: 5 }')",
            40,
        ),
        // Nothing matches and there is no default: what a compared switch gives.
        TestAction::run("const [a, b, c, d, e] = [1, 2, 3, 4, 5];"),
        TestAction::assert(
            "Object.is(eval('7; switch (9) { case 1: case 2: case 3: case 4: case 5: 5 }'), \
             eval('7; switch (9) { case a: case b: case c: case d: case e: 5 }'))",
        ),
    ]);
}
