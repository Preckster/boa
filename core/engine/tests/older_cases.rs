//! Older cases that the parser got wrong (issue 1398 of the browser): a call as a target,
//! `for (l\u0065t of b)`, and a label `arguments` in a class field or a static block.

#![allow(unused_crate_dependencies)]

use boa_engine::{Context, Source};

/// What `a`, `b` and `async` record.
const PRELUDE: &str = "var log = []; \
     function a() { log.push('a'); return {}; } \
     function b() { log.push('b'); return 1; } \
     function async() { log.push('async'); return {}; }";

/// Runs the script and its jobs and gives `log`. With `late`, functions are parsed when they are
/// first called.
fn run(script: &str, late: bool) -> Result<String, String> {
    let context = &mut Context::default();
    context.set_late_functions(late);
    // A directive counts only at the start, so it goes before the prelude.
    let (directive, rest) = match script.strip_prefix("'use strict'; ") {
        Some(rest) => ("'use strict'; ", rest),
        None => ("", script),
    };
    let script = format!("{directive}{PRELUDE}\n{rest}");
    context
        .eval(Source::from_bytes(&script))
        .map_err(|error| error.to_string())?;
    context.run_jobs().map_err(|error| error.to_string())?;
    let log = context
        .eval(Source::from_bytes("log.join()"))
        .map_err(|error| error.to_string())?;
    let log = log.to_string(context).map_err(|error| error.to_string())?;
    Ok(log.to_std_string_escaped())
}

/// The body as a script, as the text of an `eval`, and in a function that is called once.
fn places(body: &str) -> [String; 3] {
    let caught = "catch (e) { log.push(e.name); }";
    [
        format!("try {{ {body} }} {caught}"),
        format!("try {{ eval({body:?}); }} {caught}"),
        format!("function f() {{ try {{ {body} }} {caught} }} f();"),
    ]
}

/// Each body leaves the log beside it, in every place.
#[track_caller]
fn check(cases: &[(&str, &str)]) {
    let mut wrong = Vec::new();
    for &(body, expected) in cases {
        for script in places(body) {
            for late in [false, true] {
                let got = run(&script, late);
                if got.as_deref() != Ok(expected) {
                    wrong.push(format!(
                        "{script:?} (late: {late}): expected {expected}, got {got:?}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Each script is an early `SyntaxError`: nothing of it runs, also inside a function that is
/// never called. In an `eval` it is a `SyntaxError` that the caller can catch.
#[track_caller]
fn check_refused(scripts: &[&str]) {
    let mut accepted = Vec::new();
    for &script in scripts {
        // A directive counts only at the start, so it goes before the line that records.
        let (directive, rest) = match script.strip_prefix("'use strict'; ") {
            Some(rest) => ("'use strict'; ", rest),
            None => ("", script),
        };
        for late in [false, true] {
            for whole in [
                format!("{directive}log.push('ran');\n{rest}"),
                format!("{directive}log.push('ran');\nfunction never() {{\n{rest}\n}}"),
            ] {
                // An error of the run would be an `Err` too: only the early one counts.
                if !run(&whole, late).is_err_and(|error| error.starts_with("SyntaxError")) {
                    accepted.push((whole, late));
                }
            }
            let eval = format!("try {{ eval({script:?}); }} catch (e) {{ log.push(e.name); }}");
            let got = run(&eval, late);
            if got.as_deref() != Ok("SyntaxError") {
                accepted.push((eval, late));
            }
        }
    }
    assert!(
        accepted.is_empty(),
        "not refused (script, late): {accepted:#?}"
    );
}

#[test]
fn a_call_as_a_target_throws_when_it_runs() {
    check(&[
        // The value on the right is not evaluated.
        ("a() = b();", "a,ReferenceError"),
        ("(a()) = b();", "a,ReferenceError"),
        ("a() += b();", "a,ReferenceError"),
        ("((a())) >>>= b();", "a,ReferenceError"),
        ("a()++;", "a,ReferenceError"),
        ("a()--;", "a,ReferenceError"),
        ("++a();", "a,ReferenceError"),
        ("--(a());", "a,ReferenceError"),
        ("async(a)++;", "async,ReferenceError"),
        ("async(a) = b();", "async,ReferenceError"),
        ("for (a() of [b()]);", "b,a,ReferenceError"),
        ("for ((a()) of [b()]);", "b,a,ReferenceError"),
        ("for (a() in { x: 1 });", "a,ReferenceError"),
        // No turn of the loop, no call and no error.
        ("for (a() of []); for (a() in {});", ""),
        // The call itself throws first.
        ("null() = b();", "TypeError"),
        // The iterator is closed.
        (
            "for (a() of { [Symbol.iterator]() { var turns = 0; return { \
             next() { return { done: turns++ > 2 }; }, \
             return() { log.push('closed'); return {}; } }; } });",
            "a,closed,ReferenceError",
        ),
    ]);
}

#[test]
fn a_call_as_a_target_sees_the_names_of_the_code_around_it() {
    check(&[
        (
            "(function() { var g = a; (() => { g() = 1; })(); })();",
            "a,ReferenceError",
        ),
        (
            "(function() { var g = a; (() => { g()++; })(); })();",
            "a,ReferenceError",
        ),
        (
            "(function() { var g = a; (() => { for (g() of [1]); })(); })();",
            "a,ReferenceError",
        ),
        // A direct `eval` stays one.
        (
            "(function() { try { eval('var y = 2') = 1; } catch (e) {} log.push(y); })();",
            "2",
        ),
    ]);
}

#[test]
fn a_call_as_a_target_in_functions_that_pause() {
    for late in [false, true] {
        assert_eq!(
            run(
                "async function f() { for await (a() of [1]); } \
                 f().catch(e => log.push(e.name));",
                late
            )
            .as_deref(),
            Ok("a,ReferenceError")
        );
        assert_eq!(
            run(
                "function* g() { a() = yield 1; } \
                 try { g().next(); } catch (e) { log.push(e.name); }",
                late
            )
            .as_deref(),
            Ok("a,ReferenceError")
        );
    }
}

#[test]
fn a_call_as_a_target_wrong_neighbours() {
    check_refused(&[
        // Strict code has no old pages to run.
        "'use strict'; a() = 1",
        "'use strict'; (a()) += 1",
        "'use strict'; a()++",
        "'use strict'; --a()",
        "'use strict'; for (a() of b);",
        "'use strict'; for ((a()) in b);",
        "function s() { 'use strict'; a() = 1 }",
        "class c { m() { a() = 1 } }",
        // Newer operators.
        "a() &&= 1",
        "a() ||= 1",
        "a() ??= 1",
        // No part of a pattern.
        "[a()] = 1",
        "[...a()] = 1",
        "[a() = 1] = []",
        "({ x: a() } = 1)",
        "({ x: a() = 1 } = 1)",
        "({ ...a() } = 1)",
        "for ([a()] of b);",
        // No parameter.
        "(a()) => 1",
        "(a() = 1) => 1",
        "async(a() = 1) => 1",
        // Other things that look like a call.
        "new a() = 1",
        "a?.() = 1",
        "a?.b()++",
        "a`` = 1",
        "import('x') = 1",
        "for (var a() of b);",
        // What is in the call is looked at too.
        "a(super.x) = 1",
        "a(super.x)++",
        "for (a(super.x) in b);",
    ]);
}

#[test]
fn let_with_an_escape_starts_a_for_of() {
    check(&[
        ("for (l\\u0065t of [1, 2]); log.push(let);", "2"),
        ("for ((let) of [3]); log.push(let);", "3"),
    ]);
    check_refused(&[
        "for (let of b);",
        "for (let.a of b);",
        "'use strict'; for (l\\u0065t of b);",
    ]);
}

#[test]
fn a_label_arguments_in_a_class_field_or_static_block() {
    check_refused(&[
        "class c { static y = () => { arguments: 1 } }",
        "class c { y = () => { arguments: 1 } }",
        "class c { #y = () => { arguments:; } }",
        "class c { static #y = async () => { arguments:; } }",
        "class c { static { arguments:; } }",
        "class c { y = () => { x: { arguments: for (;;) break arguments } } }",
    ]);
    check(&[
        ("arguments: log.push(1);", "1"),
        (
            "class c { m() { arguments: log.push(1); } } new c().m();",
            "1",
        ),
        (
            "class c { y = function () { arguments: log.push(1); } } new c().y();",
            "1",
        ),
        (
            "class c { y = () => { x: log.push(1); } } new c().y();",
            "1",
        ),
        (
            "class c { y = { arguments: 1 } } log.push(new c().y.arguments);",
            "1",
        ),
        // In the text of a direct `eval` inside a field it is an error when the field is set.
        (
            "class c { y = eval('arguments: 1') } new c();",
            "SyntaxError",
        ),
        // The same in a static block.
        ("class c { static { eval('arguments: ;') } }", "SyntaxError"),
        (
            "class c { static { (() => eval('arguments: ;'))(); } }",
            "SyntaxError",
        ),
        ("class c { static { eval('arguments') } }", "SyntaxError"),
        // Not in an ordinary function inside the block, nor in an indirect `eval` there.
        (
            "class c { static { (function () { eval('arguments: log.push(1);') })(); } }",
            "1",
        ),
        (
            "class c { static { (0, eval)('arguments: log.push(2);'); } }",
            "2",
        ),
    ]);
}
