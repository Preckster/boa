//! The shorter bytecode of a call and a return (topic `call-bytecode`).

use crate::{Context, Script, Source, TestAction, run_test_actions, vm::RESULTS_AT_ONCE};
use indoc::indoc;

/// The listing of the first function that `source` declares.
fn listing(source: &str) -> String {
    let context = &mut Context::default();
    // Otherwise a function is compiled at its first call.
    context.set_late_functions(false);
    let script = Script::parse(Source::from_bytes(source), None, context).expect("parses");
    let code = script.codeblock(context).expect("compiles");
    let function = code
        .constants
        .iter()
        .find_map(|constant| match constant {
            crate::vm::Constant::Function(function) => Some(function.clone()),
            _ => None,
        })
        .expect("a function");
    function.to_string()
}

fn count(listing: &str, opcode: &str) -> usize {
    listing
        .split_whitespace()
        .filter(|word| *word == opcode)
        .count()
}

#[test]
fn a_return_is_one_opcode() {
    let listing = listing("function f(a, b) { 'use strict'; if (a) { return a + b; } return; }");
    assert_eq!(count(&listing, "ReturnFrom"), 2, "{listing}");
    assert_eq!(count(&listing, "SetAccumulator"), 0, "{listing}");
    assert_eq!(count(&listing, "PushTemporary"), 0, "{listing}");
    // The one at the end of the body, which is not a `return` of the script.
    assert_eq!(count(&listing, "Return"), 1, "{listing}");
}

#[test]
fn an_argument_goes_straight_into_its_register() {
    let listing = listing("function f(a, b) { return a + b; }");
    assert_eq!(count(&listing, "GetArgument"), 2, "{listing}");
    assert_eq!(count(&listing, "Move"), 0, "{listing}");
}

#[test]
fn a_finally_and_an_iterator_are_still_done_before_the_return() {
    for source in [
        "function f() { try { return 1; } finally { g(); } }",
        "function f(x) { for (const y of x) { return y; } }",
        "function* f() { return 1; }",
        "async function f() { return 1; }",
    ] {
        let listing = listing(source);
        assert_eq!(count(&listing, "ReturnFrom"), 0, "{source}\n{listing}");
    }
}

#[test]
fn a_result_is_written_into_the_register() {
    let before = RESULTS_AT_ONCE.get();
    run_test_actions([TestAction::assert_eq(
        indoc! {r"
            function one() { return 1; }
            function nothing() {}
            function sum() {
                let total = 0;
                for (let i = 0; i < 10; i++) {
                    const x = one();
                    const y = nothing();
                    total += x + (y === undefined ? 0 : 100);
                }
                return total;
            }
            sum()
        "},
        10,
    )]);
    assert!(RESULTS_AT_ONCE.get() - before >= 20);
}

#[test]
fn returns_keep_their_values() {
    run_test_actions([
        TestAction::run(indoc! {r"
            function local(a) { let b = a + 1; return b; }
            function twice(a, a) { return a; }
            function mapped(a) { arguments[0] = 5; return a; }
            function written(a) { a = 7; return arguments[0]; }
            function captured(a) { return () => a; }
            function blocks(a) { { let b = a; { const c = () => b; return c(); } } }
            function caught(a) { try { return a.b.c; } catch { return 'caught'; } }
            function inFinally() { try { throw 1; } finally { return 2; } }
            function overridden() { try { return 1; } finally { return 3; } }
            function labelled() { a: for (;;) { switch (1) { case 1: return 4; } } }
            function nested(n) { return n === 0 ? 0 : nested(n - 1) + 1; }
        "}),
        TestAction::assert_eq("local(1)", 2),
        TestAction::assert_eq("twice(1, 2)", 2),
        TestAction::assert_eq("mapped(1)", 5),
        TestAction::assert_eq("written(1)", 7),
        TestAction::assert_eq("captured(8)()", 8),
        TestAction::assert_eq("blocks(9)", 9),
        TestAction::assert("caught(null) === 'caught'"),
        TestAction::assert_eq("caught({ b: { c: 6 } })", 6),
        TestAction::assert_eq("inFinally()", 2),
        TestAction::assert_eq("overridden()", 3),
        TestAction::assert_eq("labelled()", 4),
        TestAction::assert_eq("nested(100)", 100),
        TestAction::assert_eq("[1, 2].map(x => { return x * 2; })[1]", 4),
    ]);
}

#[test]
fn a_constructor_still_checks_what_it_returns() {
    run_test_actions([
        TestAction::run(indoc! {r"
            function Base(x) { this.x = 1; return x; }
            class Parent {}
            class Child extends Parent {
                constructor(x, early) {
                    if (!early) { super(); this.y = 2; }
                    try { return x; } catch { return { swallowed: true }; }
                }
            }
            function thrown(f) {
                try { f(); } catch (e) { return e.constructor.name; }
                return 'no';
            }
        "}),
        TestAction::assert_eq("new Base(3).x", 1),
        TestAction::assert_eq("new Base({ z: 4 }).z", 4),
        TestAction::assert_eq("Base(3)", 3),
        TestAction::assert_eq("new Child().y", 2),
        TestAction::assert_eq("new Child(undefined).y", 2),
        TestAction::assert_eq("new Child({ z: 5 }, true).z", 5),
        // The check is not part of the body: its `catch` does not see the error.
        TestAction::assert("thrown(() => new Child(1, true)) === 'TypeError'"),
        TestAction::assert("thrown(() => new Child(undefined, true)) === 'ReferenceError'"),
    ]);
}
