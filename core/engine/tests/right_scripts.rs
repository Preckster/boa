//! Scripts that are right by the specification and that the parser of Boa 0.22.0 refused
//! (issue 694 of the browser), each with its wrong neighbours.

#![allow(unused_crate_dependencies)]

use boa_engine::{Context, Script, Source};

/// Runs the script and its jobs. It gives the global `r`, or if there is none the value of the
/// script, as a string.
fn run(script: &str) -> Result<String, String> {
    let context = &mut Context::default();
    let value = context
        .eval(Source::from_bytes(script))
        .map_err(|error| error.to_string())?;
    context.run_jobs().map_err(|error| error.to_string())?;
    let global = context
        .eval(Source::from_bytes(
            "typeof r === 'undefined' ? undefined : r",
        ))
        .map_err(|error| error.to_string())?;
    let value = if global.is_undefined() { value } else { global };
    let string = value
        .to_string(context)
        .map_err(|error| error.to_string())?;
    Ok(string.to_std_string_escaped())
}

/// Each script runs and gives the string beside it.
#[track_caller]
fn check_right(cases: &[(&str, &str)]) {
    let wrong: Vec<_> = cases
        .iter()
        .filter_map(|&(script, expected)| {
            let got = run(script);
            (got.as_deref() != Ok(expected))
                .then(|| format!("{script:?}: expected {expected}, got {got:?}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Each script is refused before anything of it runs.
#[track_caller]
fn check_refused(scripts: &[&str]) {
    let accepted: Vec<_> = scripts
        .iter()
        .filter(|script| {
            Script::parse(Source::from_bytes(script), None, &mut Context::default()).is_ok()
        })
        .collect();
    assert!(accepted.is_empty(), "accepted: {accepted:#?}");
}

#[test]
fn using_is_a_name() {
    check_right(&[
        ("var using = 1; using", "1"),
        ("var using; using = 2; using", "2"),
        ("function using(a) { return a } using(3)", "3"),
        ("var using = [4]; using[0]", "4"),
        ("var using = [4]; using\n[0]", "4"),
        ("var using = 1, a = 5; using\na", "5"),
        ("var using, a = [6]; for (using of a); using", "6"),
        ("var using; for (using of [1, 7]) ; using", "7"),
        ("var using, of = [8]; for (using of of) ; using", "8"),
        ("var using = {}; for (using.a of [9]) ; using.a", "9"),
        (
            "var using = [10]; async function f() { r = await using[0] } f()",
            "10",
        ),
        (
            "var using = 11; async function f() { await using\n r = using } f()",
            "11",
        ),
        (
            "var using = 11; async function f() {\n await using\n r = using } f()",
            "11",
        ),
        ("var using = 12; ({ using }).using", "12"),
        ("var using = [0, 0]; using [0, 1] = 19; using[1]", "19"),
        ("let using = 13; using", "13"),
        ("using: for (;;) break using; 14", "14"),
        ("(using => using)(15)", "15"),
        ("(async using => { r = using })(16)", "16"),
        ("var using = 'a'; using in { a: 1 }", "true"),
        ("var using = []; using instanceof Array", "true"),
        ("var using = s => s[0]; using`b`", "b"),
        ("var using = 34; using / 2", "17"),
        ("us\\u0069ng = 18; us\\u0069ng", "18"),
        ("var using, x = 19; using\nx = 20; x", "20"),
        ("var using = 1; if (using) using\n else 0; 21", "21"),
        ("'use strict'; var using = 22; using", "22"),
    ]);
}

#[test]
fn using_still_declares() {
    check_right(&[
        ("{ using x = null; String(x) }", "null"),
        ("{ 0\n using x = null; String(x) }", "null"),
        ("{ 0;\n using x = null\n String(x) }", "null"),
        ("{ using of = null; String(of) }", "null"),
        ("{ using yield = null; String(yield) }", "null"),
        ("{ using let_ = null, b = null; String(b) }", "null"),
        // Inside a block: a `using` that stands directly in a function body makes the engine
        // panic, which is a fault of its own.
        (
            "(function () { { using x = undefined; return 'ok' } })()",
            "ok",
        ),
        (
            "(async function () { { await using x = null; r = String(x) } })()",
            "null",
        ),
        (
            "(async function () { { 0\n await using x = null; r = String(x) } })()",
            "null",
        ),
        (
            "(async function () { { 0;\n await using x = null\n r = String(x) } })()",
            "null",
        ),
    ]);
}

#[test]
fn using_wrong_neighbours() {
    check_refused(&[
        "{ using x }",
        "{ us\\u0069ng x = null }",
        "{ using {a} = null }",
        "using 1",
        "using 'a'",
        "using if (1) ;",
        "x = using y",
        "if (1) using x = null",
        "a: using x = null",
        "{ using x = null, x = null }",
        "{ using let = null }",
        "for (using of a b) ;",
        "for (us\\u0069ng x of []) ;",
        "async function f() { await us\\u0069ng x = null }",
        "async function f() { await using {a} = null }",
        "async function f() { await using x }",
        "function f() { await using x = null }",
        "async function f() { await using[0] = }",
    ]);
}

#[test]
fn a_semicolon_on_a_later_line_ends_the_statement() {
    check_right(&[
        ("if (0) r = 1\n; else r = 2", "2"),
        ("if (0) r = 1\r\n; else r = 2", "2"),
        ("if (0) r = 1 // c\n\n /* d */\n ; else r = 2", "2"),
        ("if (0) r = 1 /* \n */ ; else r = 2", "2"),
        ("var i = 0; do i++\n; while (i < 3); i", "3"),
        ("if (0) var a = 1\n; else a = 4; a", "4"),
        ("function f(x) { if (x) return\n; else return 5 } f(0)", "5"),
        (
            "function f(x) { if (x) return 0\n; else return 6 } f(0)",
            "6",
        ),
        ("for (;;) { if (0) break\n; else { r = 7; break } }", "7"),
        (
            "a: for (;;) { if (0) break a\n; else { r = 8; break } }",
            "8",
        ),
        (
            "var i = 0; while (i < 9) { if (0) continue\n; else i++ } i",
            "9",
        ),
        (
            "var i = 0; a: while (i < 10) { if (0) continue a\n; else i++ } i",
            "10",
        ),
        ("if (0) throw 1\n; else r = 11", "11"),
        ("if (0) debugger\n; else r = 12", "12"),
        ("if (0) continue_ = 1\n;\nelse r = 13", "13"),
        ("do ; while (0)\n; 14", "14"),
    ]);
}

#[test]
fn a_slash_after_using_is_a_division() {
    check_right(&[
        // The text of an `eval` starts where a `/` would start a regular expression.
        ("var using = 8; eval('using / 2 / 1')", "4"),
        ("var using = 8; eval('{ using / 2 / 1 }')", "4"),
        ("var using = 8; eval('using /= 2'); using", "4"),
        ("var using = 8; eval('using/using')", "1"),
        ("var using = 8; eval('{ using/using }')", "1"),
        (
            "var using = 8; async function f() { await using / 1 / 2\n r = 'ok' } f()",
            "ok",
        ),
        (
            "var using = 8; async function f() {\n await using/1/2\n r = 'ok' } f()",
            "ok",
        ),
    ]);
}

#[test]
fn a_comma_on_a_later_line_goes_on_with_the_declaration() {
    check_right(&[
        ("let a = 1\n, b = 2; a + b", "3"),
        ("let a\n, b = 2; b", "2"),
        ("const a = 1\r\n, b = 2; a + b", "3"),
        ("let a = 1 // c\n /* d */ , b = 2\n, c = 3; a + b + c", "6"),
        ("let a = () => {}\n, b = 4; b", "4"),
        (
            "var s = 0; for (let a = 1\n, b = 2; a < 3; a++) s += b; s",
            "4",
        ),
        (
            "var s = 0; for (const a = 1\n, b = 2; s < 3;) s += a + b; s",
            "3",
        ),
        (
            "{ using x = null\n, y = undefined; String(y) }",
            "undefined",
        ),
        // Without a `,` the line break still ends the declaration.
        ("let a = () => {}\n/b/.source", "b"),
        ("const a = async x => {}\n/c/.source", "c"),
        ("let a\n/d/.source", "d"),
        ("let a = [0, 5]\n[1]; a", "5"),
        ("var x = 4; let a = x++\n/ 2; a", "2"),
        ("{ let a = () => { a }\n} 6", "6"),
        ("`${(() => { let a = () => { a }\n })()}`", "undefined"),
        ("{ let a = () => {}\n} /f/.source", "f"),
        ("for (let a\n of ['e']) r = a", "e"),
    ]);
}

#[test]
fn comma_wrong_neighbours() {
    check_refused(&[
        "let a\n,",
        "let a = 1\n,",
        "let a = 1\n,, b",
        "const a\n, b = 1",
        "const a = 1\n, b",
        "{ using x = null\n, y }",
        "for (let a = 1\n,;;) ;",
        "for (let a\n, b of []) ;",
    ]);
}

/// `-->` at the start of a line is a comment (Annex B), also right after a statement that the line
/// break ends.
#[cfg(feature = "annex-b")]
#[test]
fn an_html_close_comment_after_a_line_break() {
    check_right(&[
        ("function f() { return\n-->\n} String(f())", "undefined"),
        ("function f() { return\n--> x\n} String(f())", "undefined"),
        ("function f() { return\n-->b\n} String(f())", "undefined"),
        ("for (;;) { break\n-->\n} 1", "1"),
        ("a: for (;;) { break a\n--> x\n} 2", "2"),
        ("var i = 0; while (i < 3) { i++; continue\n-->\n} i", "3"),
        (
            "var i = 0; a: while (i < 3) { i++; continue a\n-->\n} i",
            "3",
        ),
        ("debugger\n--> x\n3", "3"),
        (
            "function f() { if (0) return\n--> x\n; else return 4 } f()",
            "4",
        ),
        ("let a = 5\n--> x\n, b = 6; a + b", "11"),
    ]);
}

#[test]
fn a_regular_expression_after_a_line_break_stays_one() {
    check_right(&[
        ("var a = 1\n;/b/.source", "b"),
        ("debugger\n/c/.source", "c"),
        ("for (;;) { break\n/d/.source }\n 'e'", "e"),
        ("(function () { return\n/f/.source })()", "undefined"),
        ("{}\n/h/.source", "h"),
    ]);
}

#[test]
fn semicolon_wrong_neighbours() {
    check_refused(&[
        "if (0) a\n;; else b",
        "if (0) a;; else b",
        "do a\n;; while (0)",
        "if (0) {}\n; else 1",
        "if (0) ;\n; else 1",
        "function f() { if (0) return\n;; else 1 }",
        "for (;;) { if (0) break\n;; else 1 }",
        "for (;;) { if (0) continue\n;; else 1 }",
        "if (0) throw\n; else 1",
        // No semicolon is inserted before a `/`: these are divisions.
        "var a = 1\n/b/.source",
        "var i = 0; do i++\n/g/.source\n; while (0)",
    ]);
}

#[test]
fn a_slash_after_an_arrow_function_is_a_division() {
    check_right(&[
        ("(() => {}) / 1", "NaN"),
        ("(() => {})\n/ 1", "NaN"),
        ("var re = 1, g = 1; (() => {})\n/re/g", "NaN"),
        ("(a => {}) / 1", "NaN"),
        ("(async () => {}) / 1", "NaN"),
        ("(0, () => {}) / 1", "NaN"),
        ("[() => {}] / 1", "NaN"),
        ("var o = {}; o[() => {}] / 1", "NaN"),
        ("var o = {}; o.a = o; o.a[() => {}] / 1", "NaN"),
        ("function f() { return {} } f()[() => {}] / 1", "NaN"),
        (
            "function f() { return {} } f().a = {}; f()[x => {}] / 1",
            "NaN",
        ),
        ("var o = {}; o?.[() => {}] / 1", "NaN"),
        ("function f() { return {} } f()[async x => {}] / 1", "NaN"),
        ("var o = {}; o?.[async x => {}] / 1", "NaN"),
        ("var o = {}; o?.a?.[() => {}] / 1", "NaN"),
        ("`${() => {}}`.length / 2", "4"),
        ("var t = s => 8; t`${() => {}}` / 2", "4"),
        ("var t = () => ({ u: s => 8 }); t().u`${() => {}}` / 2", "4"),
        (
            "var o = {}; o[() => {}] = 6; o[() => {}] /= 2; o[() => {}]",
            "3",
        ),
        ("var a = 1, g = 1; (() => {}) / a / g", "NaN"),
        ("(function () {}) / 1", "NaN"),
    ]);
}

#[test]
fn a_slash_that_starts_a_regular_expression_stays_one() {
    check_right(&[
        ("x = () => {}\n/a/.source", "a"),
        ("() => {}\n/b/.source", "b"),
        ("(x => /c/.source)()", "c"),
        ("(x =>\n/d/.source)()", "d"),
        ("(() => { /e/.source; return /f/.source })()", "f"),
        ("if ((() => {})) /g/.source", "g"),
    ]);
}

#[test]
fn division_wrong_neighbours() {
    check_refused(&[
        "x = () => {} / 1",
        "x = a => {} / 1",
        "x = async () => {} / 1",
        "(() => {}) /re/.source",
        "(() => {}) / / 1",
        "(a) /= / 1",
    ]);
}
