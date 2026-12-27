//! `x += y` and `x++` on a `var` of an outer scope write it without a locator where nothing can
//! come between the read and the write. Where something can, the write goes where the read was, as
//! the specification says. V8 looks the name up a second time in the rows that put a variable in
//! between, and all other rows give the same there.

use crate::{Context, Source};

/// What `script` gives, as text.
fn run(script: &str) -> String {
    let mut context = Context::default();
    match context.eval(Source::from_bytes(script)) {
        Ok(value) => value.display().to_string(),
        Err(error) => error.to_string(),
    }
}

#[test]
fn compound_assignments_and_updates_of_outer_variables() {
    let rows = [
        (
            "(function () { var a = 1, b = 5;
                function f() { a += 2; b++; ++b; a ||= 9; return [b++, ++b, b--, --b]; }
                return [f(), a, b].join(); })()",
            "7,9,9,7,3,7",
        ),
        // The value that is read before the right side runs is the one that counts.
        (
            "(function () { var a = 1; function f() { a += (a = 10, 1); return a; } return f(); })()",
            "2",
        ),
        // The object of a `with` has the variable.
        (
            "(function () { var a = 1, o = { a: 10 }; with (o) { (function () { a += 1; a++; })(); }
                return [a, o.a].join(); })()",
            "1,12",
        ),
        // The right side puts one on the object of the `with`: the write goes where the read was.
        (
            "(function () { var a = 1, o = {}; with (o) { a += (o.a = 100, 1); } return [a, o.a].join(); })()",
            "2,100",
        ),
        // The same in an `eval` inside a `with`.
        (
            "(function () { var a = 1, o = {}; with (o) { eval('a += (o.a = 100, 1)'); }
                return [a, o.a].join(); })()",
            "2,100",
        ),
        // A `var` that an `eval` declares on the way does not take the write.
        (
            "var r; (function () { var a = 1; (function () {
                a += (eval('var a = 100'), 1); r = a; })(); r = [r, a].join(); })(); r",
            "100,2",
        ),
        (
            "var r; (function () { var a = 1; (function () {
                var g = function () { a += 1; a++; }; g(); eval('var a = 100'); g(); r = a; })();
                r = [r, a].join(); })(); r",
            "102,3",
        ),
        // A variable of an `eval` that the right side deletes: the write goes further out.
        (
            "var x = 0; (function () { eval('var x = 1; (function () { x += (delete x, 1); })()'); })(); x",
            "2",
        ),
        // The name of a function expression is not written.
        (
            "(function named() { var t = typeof (function () { named += 1; named++; return named; })();
                return t; })()",
            "function",
        ),
        (
            "(function named() { 'use strict'; try { (function () { named += 1; })(); }
                catch (e) { return e.name; } })()",
            "TypeError",
        ),
        // A parameter that has no value yet.
        (
            "try { (function (a = (function () { b += 1; })(), b) {})(); 'none' } catch (e) { e.name }",
            "ReferenceError",
        ),
    ];
    for (script, expected) in rows {
        let expected = format!("\"{expected}\"");
        let wrapped = format!("String(eval({script:?}))");
        assert_eq!(run(&wrapped), expected, "in an eval: {script}");
        assert_eq!(run(script).trim_matches('"'), expected.trim_matches('"'), "{script}");
    }
}

#[test]
fn a_write_in_the_short_loop_of_the_machine() {
    let rows = [
        (
            "(function () { let a = 1; var b = 2; function f() { a = 3; b = a; } f(); f();
                return [a, b].join(); })()",
            "3,3",
        ),
        (
            "try { (function () { function f() { a = 1; } f(); let a; })(); 'none' } catch (e) { e.name }",
            "ReferenceError",
        ),
        (
            "(function () { var a = 1; eval(''); var o = { a: 2 }; with (o) { a = 3; } return [a, o.a].join(); })()",
            "1,3",
        ),
    ];
    for (script, expected) in rows {
        assert_eq!(run(script), format!("\"{expected}\""), "{script}");
    }
}
