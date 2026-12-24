//! Scripts that are right by the specification and that the parser of Boa 0.22.0 refused
//! (issue 694 of the browser), each with its wrong neighbours.

#![allow(unused_crate_dependencies)]

use boa_engine::{Context, Module, Script, Source};

/// Runs the script and its jobs. It gives the global `r`, or if there is none the value of the
/// script, as a string. With `late`, functions are parsed when they are first called.
fn run(script: &str, late: bool) -> Result<String, String> {
    let context = &mut Context::default();
    context.set_late_functions(late);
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
            [false, true].into_iter().find_map(|late| {
                let got = run(script, late);
                (got.as_deref() != Ok(expected))
                    .then(|| format!("{script:?} (late: {late}): expected {expected}, got {got:?}"))
            })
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
fn a_slash_after_yield_in_brackets_or_after_import_is_a_division() {
    check_right(&[
        (
            "function* g() { r = (yield) / 2 } var i = g(); i.next(); i.next(8); r",
            "4",
        ),
        (
            "function* g() { var b; r = (b = yield) / 2 } var i = g(); i.next(); i.next(10); r",
            "5",
        ),
        (
            "var a = { k: 12 }, b = 2; function* g() { r = a[yield] / b } var i = g(); i.next(); i.next('k'); r",
            "6",
        ),
        (
            "function* g() { r = new (yield) / 2 } var i = g(); i.next(); i.next(function () {}); r",
            "NaN",
        ),
        ("import(() => {}) / 1", "NaN"),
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

#[test]
fn a_call_of_a_function_named_async() {
    check_right(&[
        ("function async(f) { return f() } async(() => 1)", "1"),
        ("function async(f) { return f() } async((() => 2))", "2"),
        (
            "function async(f) { return f() } async(function () { return 3 })",
            "3",
        ),
        ("function async(f) { return f(4) } async(x => x)", "4"),
        (
            "function async(f) { return f(5) } async(async x => r = x); r",
            "5",
        ),
        ("function async() { return 6 } async()", "6"),
        ("function async() { return 7 } async()\n{}", "7"),
        ("function async(a) { return a } async(8)", "8"),
        ("function async(a) { return a } async('9')", "9"),
        ("function async(a) { return a } async(`10`)", "10"),
        ("function async(a) { return a.source } async(/11/)", "11"),
        ("function async(a) { return a } async(-12)", "-12"),
        (
            "function async(a) { return a } var o = { p: 13 }; async(o.p)",
            "13",
        ),
        (
            "function async(a) { return a } var f = () => 14; async(f())",
            "14",
        ),
        (
            "function async(a) { return a } var x = 30; async(x / 2)",
            "15",
        ),
        ("function async(a) { return a } async\n(16)", "16"),
        // Arrow functions still are arrow functions.
        ("(async () => { r = 17 })()", "17"),
        ("(async (a) => { r = a })(18)", "18"),
        ("(async (a, b) => { r = b })(0, 19)", "19"),
        ("(async (a = 20) => { r = a })()", "20"),
        ("(async ({ a }) => { r = a })({ a: 21 })", "21"),
        ("(async ([a]) => { r = a })([22])", "22"),
        ("(async (...a) => { r = a })(23)", "23"),
        ("(async (of, yield) => { r = of + yield })(20, 4)", "24"),
        ("var async = 50, a = 2, b = 1; async/a/b", "25"),
        ("var async = 52; async /= 2; async", "26"),
        ("var f = async => 27; f()", "27"),
        ("var f = async=>()=>async; f(28)()", "28"),
        ("var f = async async => { r = async }; f(29)", "29"),
        // A `/` after the name `async` where it does not start a statement.
        ("var async = 8; var x = async / 2 / 1; x", "4"),
        ("var async = 8; var x = 1 + async / 2 / 1; x", "5"),
        // Written with an escape, `async` starts no arrow function.
        (
            "function async(a) { return a } var b = 31; \\u0061sync(b)",
            "31",
        ),
    ]);
}

#[test]
fn async_wrong_neighbours() {
    check_refused(&[
        "async(() => {}) => 1",
        "async(1) => 1",
        "async() \n => 1",
        "async(a.b) => 1",
        "async(a)\n=> 1",
        "async\n(a) => 1",
        "\\u0061sync () => 1",
        "\\u0061sync x => 1",
        "async =>\n",
        "async\n=> 1",
        "async (function () {}) {}",
    ]);
}

#[test]
fn using_in_the_head_of_a_for() {
    check_right(&[
        ("for (using a = null;;) { r = String(a); break }", "null"),
        (
            "{ for (using a = null, b = undefined;;) { r = String(b); break } }",
            "undefined",
        ),
        ("for (\nusing a = null;;) { r = 'a'; break }", "a"),
        (
            "function f() { for (using a = null;;) return String(a) } f()",
            "null",
        ),
        (
            "async function f() { for (await using a = null;;) { r = String(a); break } } f()",
            "null",
        ),
        ("var using; for (using = 1;;) break; using", "1"),
        ("var using = 2; for (using; using < 3; using++); using", "3"),
    ]);
    check_refused(&[
        "for (using a;;) ;",
        "for (using a = null, b;;) break;",
        "for (using a = null, b, c = null;;) break;",
        "async function f() { for (await using a = null, b;;) break }",
        "for (using\na = null;;) ;",
        "for (using a = null, a = null;;) ;",
        "for (using a = null of []) ;",
        "for (using a = null in {}) ;",
        "function f() { for (await using a = null;;) ; }",
    ]);
}

#[test]
fn names_in_class_bodies_and_cases() {
    check_right(&[
        ("switch (1) { case b => 1: let b }; 1", "1"),
        ("switch (1) { case { m(b) {} }: let b }; 2", "2"),
        (
            "class A { arguments = () => {} } new A().arguments.name",
            "arguments",
        ),
        (
            "class A { 'arguments' = () => {} } new A().arguments.name",
            "arguments",
        ),
        (
            "class A { arguments = async () => {} } new A().arguments.name",
            "arguments",
        ),
        (
            "class A { arguments = class {} } new A().arguments.name",
            "arguments",
        ),
        (
            "class A { b = { arguments: () => {} } } new A().b.arguments.name",
            "arguments",
        ),
        (
            "var r; class A { static { r = ({ arguments: () => {} }).arguments.name } }",
            "arguments",
        ),
        (
            "class A { b = class { #c() { return arguments.length } d() { return this.#c(3) } } } new (new A().b)().d()",
            "1",
        ),
        (
            "var r; class A { static { r = new (class { #c() { return arguments[0] } d() { return this.#c(4) } })().d() } }",
            "4",
        ),
        (
            "var r; class A { static { function b() { return 0 } function b() { return 5 } r = b() } }",
            "5",
        ),
        (
            "var r; class A { static { var b; function b() {} r = typeof b } }",
            "function",
        ),
        ("class of {} of.name", "of"),
        ("(class async {}).name", "async"),
        ("(class of {}).name", "of"),
    ]);
    check_refused(&[
        "class a { b = arguments }",
        "class a { b = () => arguments }",
        "class a { b = { arguments } }",
        "class a { b = { [arguments]: 1 } }",
        "class a { b = class { [arguments]() {} } }",
        "class a { b = class extends arguments {} }",
        "class a { static { arguments } }",
        "class a { static { let b; function b() {} } }",
        "class a { static { let b; var b } }",
        "switch (1) { case 0: var b; case 1: let b }",
    ]);
}

#[test]
fn super_calls() {
    check_right(&[
        (
            "var r; class B { constructor() { this.c = 1 } } class A extends B { constructor() { r = super().c } } new A(); r",
            "1",
        ),
        (
            "var r; class B { constructor() { return () => 2 } } class A extends B { constructor() { r = super()() } } new A(); r",
            "2",
        ),
        (
            "var r; class B { constructor() { return s => s[0] } } class A extends B { constructor() { r = super()`3` } } new A(); r",
            "3",
        ),
        (
            "var r; class B { constructor() { return ['4'] } } class A extends B { constructor() { r = super()[0] } } new A(); r",
            "4",
        ),
        (
            "var r; class B {} class A extends B { constructor() { class d { [super()]() { return 5 } } r = new d()['[object Object]']() } } new A(); r",
            "5",
        ),
        (
            "var r; class B {} class A extends B { constructor() { var d = class { [(super(), 'e')]() { return 6 } }; r = new d().e() } } new A(); r",
            "6",
        ),
    ]);
    check_refused(&[
        "class a { constructor() { super().b } }",
        "class a extends Object { m() { super().b } }",
        "class a { [super()]() {} }",
        "class a { m() { class b { [super()]() {} } } }",
        "({ [super()]() {} })",
        "class a extends Object { constructor() { new super() } }",
    ]);
}

#[test]
fn slashes_and_private_names() {
    check_right(&[
        ("function* g() { yield/=/ } g().next().value.source", "="),
        ("function* g() { yield /a/ } g().next().value.source", "a"),
        (
            "class C { #a; m() { return #a in this in { true: 1 } } } new C().m()",
            "true",
        ),
        (
            "class C { #a; m() { return #a in this < 2 } } new C().m()",
            "true",
        ),
        (
            "class C { #a; m() { return #a in this instanceof Boolean } } new C().m()",
            "false",
        ),
        (
            "class C { #a; *m() { yield #a in this } } String(new C().m().next().value)",
            "true",
        ),
    ]);
    check_refused(&[
        "class c { #a; m(b, c) { b < #a in c } }",
        "class c { #a; *m(b) { yield #a } }",
    ]);
}

#[test]
fn patterns_in_arrow_parameters() {
    check_right(&[
        ("var a = 'k'; (({ [a]: b = 1 }) => b)({})", "1"),
        ("var a = 'k'; (({ [a]: b = 1 }) => b)({ k: 2 })", "2"),
        ("var a = 'k'; (({ [a]: [b] }) => b)({ k: [3] })", "3"),
        ("var a = 'k'; (({ [a]: { b } }) => b)({ k: { b: 4 } })", "4"),
        ("(({ 1: b = 5 }) => b)({})", "5"),
        ("var a = 'k', b; ({ [a]: b = 6 } = {}); b", "6"),
    ]);
    check_refused(&[
        "({ [a]: 1 }) => 1",
        "({ [a]: b += 1 }) => 1",
        "({ a() {} }) => 1",
    ]);
}

#[test]
fn names_written_with_escapes() {
    check_right(&[
        ("l\\u0065t: for (;;) break let; 1", "1"),
        ("\\u0061sync: for (;;) break async; 2", "2"),
        ("async: for (;;) break async; 3", "3"),
        ("of: for (;;) break of; 4", "4"),
        ("let: for (;;) break let; 5", "5"),
        ("var async = 12, a = 2; \\u0061sync/a", "6"),
        (
            "class A { st\\u0061tic\nb() { return 7 } } new A().b() + ('static' in new A() ? '' : ' no')",
            "7",
        ),
        (
            "class A { \\u0061sync\nb() { return 8 } } new A().b() + ('async' in new A() ? '' : ' no')",
            "8",
        ),
        (
            "class A { async\nb() { return 9 } } new A().b() + ('async' in new A() ? '' : ' no')",
            "9",
        ),
    ]);
    check_refused(&[
        "'use strict'; l\\u0065t: ;",
        "class a { st\\u0061tic b }",
        "class a { \\u0061sync b() {} }",
        "class a { st\\u0061tic\n{} }",
    ]);
}

#[test]
fn await_is_a_name_in_a_class_field() {
    check_right(&[(
        "var await = 1; async function f() { class A { b = await } r = new A().b } f()",
        "1",
    )]);
    check_refused(&[
        "async function f() { class a { b = await 1 } }",
        "async function f() { class a { #b = await 1 } }",
    ]);
}

#[test]
fn yield_is_a_name_in_an_async_method() {
    check_right(&[
        ("({async a(){ (a=yield)=>{} }}); 1", "1"),
        ("var yield = 4; ({async a(){ r = yield/1 }}).a(); r", "4"),
        ("({async a(){ var yield = 2; r = yield }}).a(); r", "2"),
        ("var yield; ({async a(){ yield=1 }}).a(); yield", "1"),
        ("({async a(){ r = ((yield)=>yield)(3) }}).a(); r", "3"),
    ]);
    check_refused(&[
        "({async a(){yield 1}})",
        "class A{async a(){yield}}",
        "({async *a(){var yield}})",
    ]);
}

#[test]
fn async_after_export_default() {
    for module in [
        "export default async () => {}",
        "export default async x => x",
        "export default async(() => {})",
        "export default async",
        "export default\nasync () => {}",
        "export default async\nfunction f(){}",
        "export default async\nx => x",
        "export default\nasync function f(){ await 1 }",
        "export default async function(){ await 1 }",
        "export default async function*(){ await 1; yield 2 }",
    ] {
        let parsed = Module::parse(Source::from_bytes(module), None, &mut Context::default());
        assert!(parsed.is_ok(), "{module:?}: {parsed:?}");
    }
    for module in [
        "export default \\u0061sync function f(){}",
        "export default async\nfunction(){}",
        "export default async () => {} 1",
    ] {
        let parsed = Module::parse(Source::from_bytes(module), None, &mut Context::default());
        assert!(parsed.is_err(), "{module:?}");
    }
}

#[test]
fn labels_and_with() {
    check_right(&[
        ("a: with (() => { a: ; }) b: ; 1", "1"),
        // Not run: the engine loops on a `continue` that names an outer label of a loop.
        ("function f() { a: b: c: for (;;) continue b } 2", "2"),
    ]);
    check_refused(&[
        "a: with (1) a: ;",
        "a: b: a: ;",
        "a: b: for (;;) { } continue a",
        "a: b: { for (;;) continue a }",
    ]);
}

#[test]
fn an_export_list_at_the_end_of_a_module() {
    for module in ["var a; export { a }", "export {}", "var a; export { a }\n"] {
        let parsed = Module::parse(Source::from_bytes(module), None, &mut Context::default());
        assert!(parsed.is_ok(), "{module:?}: {parsed:?}");
    }
    for module in ["var a; export { a } b", "export {", "class A { b = await }"] {
        let parsed = Module::parse(Source::from_bytes(module), None, &mut Context::default());
        assert!(parsed.is_err(), "{module:?}");
    }
}

/// `-->` at the start of the text, and after a line break that the parser has already passed.
#[cfg(feature = "annex-b")]
#[test]
fn an_html_close_comment_in_more_places() {
    check_right(&[
        ("--> a\n1", "1"),
        ("  -->a\n2", "2"),
        ("#!a\n-->b\n3", "3"),
        ("eval('--> a\\n4')", "4"),
        ("function* g() { let a = yield\n-->\n} g().next(); 5", "5"),
        ("class A { b = () => {}\n-->\n} 6", "6"),
        (
            "{ let b; switch (1) { case function () { c: function b() {} }: } } 7",
            "7",
        ),
    ]);
    check_refused(&["1 --> a", "  #!a\n1", "-- > a", ";--> a"]);
}

// The rest of what was refused (issue 1194 of the browser). The values are those of V8.

#[test]
fn proto_twice_in_a_pattern() {
    check_right(&[
        (
            "var a, b; (({__proto__: a, __proto__: b}) => a === Object.prototype && a === b)({})",
            "true",
        ),
        (
            "var a, b; [{__proto__: a, __proto__: b}] = [{}]; a === b",
            "true",
        ),
        (
            "var a, b; ({x: {__proto__: a, __proto__: b}} = {x: {}}); a === b",
            "true",
        ),
        (
            "var a, b; for ({__proto__: a, __proto__: b} of [{}]); a === b",
            "true",
        ),
        (
            "var a, b; for ([{__proto__: a, __proto__: b}] of [[{}]]); a === b",
            "true",
        ),
        (
            "((q, {__proto__: a, __proto__: b}) => typeof b)(1, 2)",
            "object",
        ),
        (
            "var r; (async ({__proto__: a, __proto__: b}) => { r = typeof b })(1)",
            "object",
        ),
    ]);
    check_refused(&[
        "({__proto__: 1, __proto__: 2})",
        "x = {__proto__: 1, __proto__: 2}",
        "f({__proto__: 1, __proto__: 2})",
        "[{__proto__: 1, __proto__: 2}]",
        "[a = {__proto__: 1, __proto__: 2}] = b",
        "({[{__proto__: 1, __proto__: 2}]: a} = b)",
        "(a = {__proto__: 1, __proto__: 2}) => 1",
        "async (a = {__proto__: 1, __proto__: 2}) => 1",
        "async({__proto__: 1, __proto__: 2})",
        "function f() { return {__proto__: 1, __proto__: 2} }",
        "function f(a = {__proto__: 1, __proto__: 2}) {}",
        "class A { x = {__proto__: 1, __proto__: 2} }",
    ]);
}

#[test]
fn a_call_of_async() {
    check_right(&[
        (
            "var async = (...v) => v.join(); var a = 1, b = 2; async(a, b)",
            "1,2",
        ),
        ("var async = (...v) => v.join(); var a = 1; async(a)", "1"),
        (
            "var async = (...v) => v.length; var a = 1; async(a, a, a, a, a)",
            "5",
        ),
        ("var async = (...v) => v.join(); var a; async(a = 7)", "7"),
        (
            "var async = (...v) => v.length; async({x: 1}, [2], ...[3, 4])",
            "4",
        ),
        (
            "var async = v => w => v + w; var a = 1, b = 2; async(a)(b)",
            "3",
        ),
        ("var async = v => v; var await = 3; async(await)", "3"),
    ]);
}

#[test]
fn async_arrow_functions_read_from_a_call() {
    check_right(&[
        (
            "var r; (async (a, b = 2, ...c) => { r = [a, b, c.length].join() })(1, undefined, 3, 4)",
            "1,2,2",
        ),
        (
            "var r; (async ({a, b = 2, ...c}, [d, , e = 5, ...f]) => { r = [a, b, c.z, d, e, f.length].join() })({a: 1, z: 9}, [4])",
            "1,2,9,4,5,0",
        ),
        (
            "var r; (async ({a: {b} = {b: 3}, ['c']: d, 'e': g, 2: h}) => { r = [b, d, g, h].join() })({c: 1, e: 2, 2: 4})",
            "3,1,2,4",
        ),
        ("var r; (async (...[a, b]) => { r = a + b })(1, 2)", "3"),
        (
            "var r; (async (a, ...{length}) => { r = length })(1, 2, 3)",
            "2",
        ),
        (
            "(async (a) => 1).length + (async (a, b = 1) => 1).length",
            "2",
        ),
        (
            "String(async (a, b) => { return a })",
            "async (a, b) => { return a }",
        ),
    ]);
    check_refused(&[
        "async(a)\n=> 1",
        "async(...a,) => 1",
        "async(...a, b) => 1",
        "async(...a = 1) => 1",
        "async(a, a) => 1",
        "async((a)) => 1",
        "async(a.b) => 1",
        "async([a.b]) => 1",
        "async(a + 1) => 1",
        "async(a)(b) => 1",
        "x + async(a) => 1",
        "async(await) => 1",
        "async(a = await) => 1",
        "async({await}) => 1",
        "async(a = await 1) => 1",
        "async function f() { async(a = await 1) => 1 }",
        "function* g() { async(a = yield) => 1 }",
        "'use strict'; async(eval) => 1",
        "'use strict'; async([arguments]) => 1",
        "async(eval) => { 'use strict' }",
        "async(a = 1) => { 'use strict' }",
        "async(a) => { let a }",
    ]);
}

#[test]
fn a_target_in_parentheses() {
    check_right(&[
        ("var a; [(a)] = [1]; a", "1"),
        ("var a; [...(a)] = [1, 2]; a.join()", "1,2"),
        ("var a = {}; [(a.b)] = [1]; a.b", "1"),
        ("var a; [(a) = 3] = []; a", "3"),
        ("var b; ({a: (b)} = {a: 2}); b", "2"),
        ("var a; ({...(a)} = {q: 1}); a.q", "1"),
        ("var a; [[(a)] = [9]] = []; a", "9"),
        ("var a; for ([(a)] of [[4]]); a", "4"),
        ("var a; for ({x: (a)} of [{x: 5}]); a", "5"),
        ("var a; [(a) = function () {}] = []; a.name", ""),
    ]);
    check_refused(&[
        "([(a)]) => 1",
        "([(a) = 1]) => 1",
        "([[(a)] = 1]) => 1",
        "({x: [(a)] = 1}) => 1",
        "({a: (b) = 1}) => 1",
        "((a) = 1) => 1",
        "([(a)] = 1) => 1",
        "async([(a)]) => 1",
        "async((a) = 1) => 1",
        "[({a})] = 1",
        "[(a = 1)] = b",
        "'use strict'; [(eval)] = 1",
        "var [(a)] = 1",
    ]);
}

#[test]
fn other_names_and_slashes() {
    check_right(&[
        ("var of = 5; var x = of => of; x(1)", "1"),
        ("var x = of => 1; x()", "1"),
        ("var x = let => let; x(2)", "2"),
        ("var x = async let => 1; typeof x", "function"),
        ("var await = 8; await / 2", "4"),
        ("var await = 8; await / 2 / 2", "2"),
        ("var await = 8; await /= 2; await", "4"),
        ("var await = 8; var x = await / 1; x", "8"),
        ("var await = 8; (await / 1)", "8"),
        ("var await = 8\nawait\n/ 1", "8"),
        (
            "var r; (async () => { await /a/.source; r = await /b/.source })()",
            "b",
        ),
        (
            "var x = function let() { return typeof let }; x()",
            "function",
        ),
        ("var x = function* let() {}; typeof x", "function"),
        ("var x = async function let() {}; typeof x", "function"),
        ("var x = async function* let() {}; typeof x", "function"),
        (
            "class B {} class A extends B { 'c\\u006fnstructor'() { super() } } typeof new A()",
            "object",
        ),
        (
            "class B {} class A extends B { c\\u006fnstructor() { super() } } typeof new A()",
            "object",
        ),
        ("var using = 1; using\n++using; using", "2"),
        ("var using = 1, x = 0; x\n++using; using", "2"),
        ("var using = 1; using\n++\nusing; using", "2"),
        ("var using = 1; if (1) using\n++using; using", "2"),
    ]);
    check_refused(&[
        "x = function let() { 'use strict' }",
        "x = function static() { 'use strict' }",
        "'use strict'; x = function let() {}",
        "let => { 'use strict' }",
        "async let => { 'use strict' }",
        "'use strict'; let => 1",
    ]);
}

#[test]
fn export_default_async_before_a_slash() {
    for module in [
        "var async = 8; export default async/2",
        "var async = 8; export default async / 2;",
    ] {
        let parsed = Module::parse(Source::from_bytes(module), None, &mut Context::default());
        assert!(parsed.is_ok(), "{module:?}: {parsed:?}");
    }
}

/// `await` is a name in a function or a name of its own inside the arguments of `async`, and not
/// in the parameters themselves. `+=` makes no parameter.
#[test]
fn await_and_compound_assignment_in_the_arguments_of_async() {
    check_right(&[
        (
            "var r; (async (x = () => await) => { var y = x; r = typeof y })(); r",
            "function",
        ),
        (
            "var r; (async (x = function await() {}) => { r = x.name })(); r",
            "await",
        ),
    ]);
    for script in [
        "async(x=function await(){})=>1",
        "async(x=function*await(){})=>1",
        "async(x=function(await){return await})=>1",
        "async(x=function*(await){})=>1",
        "async(x=function(){var await=1;return await})=>1",
        "async(x=()=>await)=>1",
        "async(x=a=>await)=>1",
        "async(x=()=>{return await})=>1",
        "async(x={m(await){return await}})=>1",
        "async(x={*m(await){}})=>1",
        "async(x={set a(await){}})=>1",
        "async(x={get a(){return await}})=>1",
        "async(x=class{m(await){await}})=>1",
        "async(x={await(){}})=>1",
        "async(x=()=>await,y={await:1})=>1",
        "async(x=class{y=await})=>1",
        "async(x=class{#y=await})=>1",
    ] {
        let parsed = Script::parse(Source::from_bytes(script), None, &mut Context::default());
        assert!(parsed.is_ok(), "{script:?}: {parsed:?}");
    }
    check_refused(&[
        "async(w+=1)=>1",
        "async(w&&=1)=>1",
        "async([w+=1])=>1",
        "async({a:w+=1})=>1",
        "(w+=1)=>1",
        "(w??=1)=>1",
        "async(await)=>1",
        "async(x=await)=>1",
        "async(x=(await)=>1)=>1",
        "async(x=await=>1)=>1",
        "async(x=class await{})=>1",
        "async(x=class extends await{})=>1",
        "async(x={[await](){}})=>1",
        "async(x=class{[await](){}})=>1",
        "async(x={await})=>1",
        "async(x=function(){},await)=>1",
        "async(x=()=>1,y=await)=>1",
        "async(x=function(){}+await)=>1",
        "async(x=class{static y=await})=>1",
        "async(x=class{static #y=await})=>1",
    ]);
}
