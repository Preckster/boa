//! The short way for a call of a plain function (topic `plain-call`).

use crate::{
    Context, Source,
    vm::{PLAIN_CALLS, PLAIN_CALLS_OFF},
};
use indoc::indoc;
use std::sync::{Arc, atomic::AtomicBool};

/// What `source` gives, and how many of its calls took the short way.
fn run(context: &mut Context, source: &str) -> (String, usize) {
    let before = PLAIN_CALLS.get();
    let result = match context.eval(Source::from_bytes(source)) {
        Ok(value) => value.display().to_string(),
        Err(error) => format!("threw {error}"),
    };
    (result, PLAIN_CALLS.get() - before)
}

/// The same with and without the short way, which is taken `calls` times.
fn same(context: impl Fn() -> Context, source: &str, calls: usize) -> String {
    PLAIN_CALLS_OFF.set(true);
    let (expected, none) = run(&mut context(), source);
    PLAIN_CALLS_OFF.set(false);
    let (result, taken) = run(&mut context(), source);
    assert_eq!(none, 0, "{source}");
    assert_eq!(result, expected, "{source}");
    assert_eq!(taken, calls, "{source}");
    result
}

fn gives(source: &str, calls: usize, expected: &str) {
    assert_eq!(same(Context::default, source, calls), expected, "{source}");
}

#[test]
fn a_plain_function_takes_the_short_way() {
    gives("function f(a) { return a; } f(1); f(2)", 2, "2");
    gives("const f = (a) => a; f(3)", 1, "3");
    gives("({ k: 1, m(a) { return a + this.k; } }).m(3)", 1, "4");
    gives("(function () { 'use strict'; return typeof this; })()", 1, "\"undefined\"");
    gives("Number.prototype.me = function () { return typeof this; }; (1).me()", 1, "\"object\"");
    gives("function f() {} f()", 1, "undefined");
}

#[test]
fn everything_else_goes_as_before() {
    // A native function, a bound one and a proxy.
    gives("Math.abs(-1)", 0, "1");
    gives("function f(a) { return a; } f.bind(null, 2)()", 0, "2");
    gives("new Proxy(function () { return 3; }, {})()", 0, "3");
    // Constructors.
    gives("function F() { this.a = 4; } new F().a", 0, "4");
    gives("class C {} try { C(); } catch (e) { e.name }", 0, "\"TypeError\"");
    // Generators and `async`.
    gives("function* g() { yield 1; } g().next().value", 0, "1");
    gives("async function a() {} typeof a()", 0, "\"object\"");
    gives("const a = async () => 1; typeof a()", 0, "\"object\"");
    // A function that a call with Numbers runs without a frame.
    gives("function add(a, b) { return a + b; } add(2, 3)", 0, "5");
}

#[test]
fn the_arguments_arrive() {
    gives(
        "function f(a, b, c) { return [a, b, c].join(); } f(1)",
        1,
        "\"1,,\"",
    );
    gives(
        "function f(a, b) { return [a, b].join(); } f(1, 2, 3, 4)",
        1,
        "\"1,2\"",
    );
    gives("function f(a, a) { return a; } f(1, 2)", 1, "2");
    gives(
        "function f(a) { arguments[0] = 5; return a; } f(1)",
        1,
        "5",
    );
    gives(
        "function f(a) { 'use strict'; arguments[0] = 5; return a; } f(1)",
        1,
        "1",
    );
    gives(
        "function f(a, ...r) { return a + r.join(); } f(1, 2, 3)",
        1,
        "\"12,3\"",
    );
    gives(
        "function f(a) { return function () { return a; }; } f(6)()",
        2,
        "6",
    );
    // More than a call moves itself.
    let names: Vec<String> = (0..20).map(|i| format!("a{i}")).collect();
    let values: Vec<String> = (0..20).map(|i| i.to_string()).collect();
    let source = format!(
        "function f({}) {{ return [{}].join(); }} f({})",
        names.join(),
        names.join(),
        values.join()
    );
    gives(&source, 1, &format!("\"{}\"", values.join(",")));
}

#[test]
fn errors_and_limits_are_where_they_were() {
    // Positions and stack traces.
    same(
        Context::default,
        indoc! {r"
            function inner(a) { return a.b.c; }
            function outer(a) { return inner(a); }
            try { outer({}); } catch (e) { e.message + e.stack }
        "},
        2,
    );
    let limited = || {
        let mut context = Context::default();
        context.runtime_limits_mut().set_recursion_limit(10);
        context
    };
    PLAIN_CALLS_OFF.set(true);
    let (expected, _) = run(&mut limited(), DEEP);
    PLAIN_CALLS_OFF.set(false);
    let (result, taken) = run(&mut limited(), DEEP);
    assert_eq!(result, expected);
    assert!(taken > 5, "{taken}");
    // The stop for scripts.
    let stopped = || {
        let mut context = Context::default();
        context.set_interrupt_flag(Arc::new(AtomicBool::new(true)));
        context
    };
    let result = same(stopped, "function f() {} f()", 0);
    assert!(result.starts_with("threw "), "{result}");
}

const DEEP: &str = "let depth = 0; function down() { depth++; down(); } \
                    try { down(); } catch (e) {} depth";
