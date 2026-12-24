use boa_macros::js_str;
use indoc::indoc;

use crate::{JsNativeErrorKind, JsString, TestAction, run_test_actions};

#[test]
// https://github.com/boa-dev/boa/issues/2317
fn fun_block_eval_2317() {
    run_test_actions([
        TestAction::assert_eq(
            indoc! {r#"
                (function(y){
                    {
                        eval("var x = 'inner';");
                    }
                    return y + x;
                })("arg");
            "#},
            js_str!("arginner"),
        ),
        TestAction::assert_eq(
            indoc! {r#"
                (function(y = "default"){
                    {
                        eval("var x = 'inner';");
                    }
                    return y + x;
                })();
            "#},
            js_str!("defaultinner"),
        ),
    ]);
}

#[test]
// https://github.com/boa-dev/boa/issues/2719
fn with_env_not_panic() {
    run_test_actions([TestAction::assert_native_error(
        indoc! {r#"
            with({ p1:1,  }) {k[oa>>2]=d;}
            {
            let a12345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890 = 1,
                b = "";
            }
        "#},
        JsNativeErrorKind::Reference,
        "k is not defined",
    )]);
}

#[test]
// https://github.com/boa-dev/boa/issues/4350
fn indirect_eval_function_var_binding_4350() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            var t = [];

            var s1 = `
            function core() { t.push(1) }

            core.prototype.a = function () { t.push(2) }
            core.prototype.b = function () { t.push(3) }
            `;
            var s2 = `
            function core() { t.push(1) }

            core.prototype.a = function () { t.push(2) }
            core.prototype.b = function () { t.push(3) }
            var core = new core();
            `;
            var s3 = `
            function core() { t.push(1) }
            var core = new core();
            `;

            function run_ctx(s) {
                (1,eval)(s);
            }

            function test() {
                run_ctx(s1);
                var core1 = new core();

                run_ctx(s2);
                var core2 = core;

                run_ctx(s3);
                var core3 = core;
                return [core1, core2, core3].toString();
            }

            test();
        "#},
        js_str!("[object Object],[object Object],[object Object]"),
    )]);
}

#[test]
// https://github.com/boa-dev/boa/issues/5333
fn eval_created_bindings_can_be_deleted_5333() {
    run_test_actions([
        TestAction::assert_eq(
            indoc! {r#"
                (function() {
                    var initial = null;
                    var deleted = null;
                    var postDeletion;
                    eval('initial = x; deleted = delete x; postDeletion = function() { x; }; var x;');
                    try {
                        postDeletion();
                        return 'no throw';
                    } catch (e) {
                        return String(initial) + ':' + String(deleted) + ':' + e.name;
                    }
                }());
            "#},
            js_str!("undefined:true:ReferenceError"),
        ),
        TestAction::assert_eq(
            indoc! {r#"
                (function() {
                    var initial;
                    var deleted = null;
                    var postDeletion;
                    eval('initial = f; deleted = delete f; postDeletion = function() { f; }; function f() { return 33; }');
                    try {
                        postDeletion();
                        return 'no throw';
                    } catch (e) {
                        return typeof initial + ':' + String(initial()) + ':' + String(deleted) + ':' + e.name;
                    }
                }());
            "#},
            js_str!("function:33:true:ReferenceError"),
        ),
        TestAction::assert_eq(
            indoc! {r#"
                (function() {
                    delete globalThis.x;
                    eval('delete x; var x = 1;');
                    var result = typeof globalThis.x + ':' + String(globalThis.x);
                    delete globalThis.x;
                    return result;
                }());
            "#},
            js_str!("number:1"),
        ),
        TestAction::assert_eq(
            indoc! {r#"
                (function() {
                    delete globalThis.x;
                    var result = eval('var x = delete x; x;');
                    var global = globalThis.x;
                    delete globalThis.x;
                    return String(result) + ':' + String(global);
                }());
            "#},
            js_str!("true:true"),
        ),
        TestAction::assert_eq(
            indoc! {r#"
                (function() {
                    delete globalThis.x;
                    var x = 'outer';
                    var result = (function() {
                        return eval('var x = delete x; x;');
                    }());
                    var global = globalThis.x;
                    delete globalThis.x;
                    return String(result) + ':' + String(x) + ':' + String(global);
                }());
            "#},
            js_str!("true:true:undefined"),
        ),
        TestAction::assert_eq(
            indoc! {r#"
                (function() {
                    delete globalThis.x;
                    eval('var x; delete x;');
                    eval('var x = 2;');
                    var result = String(x) + ':' + String(globalThis.x);
                    delete globalThis.x;
                    return result;
                }());
            "#},
            js_str!("2:undefined"),
        ),
        TestAction::assert_eq(
            indoc! {r#"
                (function() {
                    delete globalThis.f;
                    eval('function f() {}; delete f;');
                    eval('function f() { return 2; }');
                    var result = String(f()) + ':' + String(globalThis.f);
                    delete globalThis.f;
                    return result;
                }());
            "#},
            js_str!("2:undefined"),
        ),
    ]);
}

#[test]
fn direct_eval_reads_the_name_of_a_function_expression() {
    run_test_actions([
        // The smallest of the programs that panicked.
        TestAction::assert_eq(
            "(function f() { 'use strict'; return eval('() => typeof f'); })()()",
            js_str!("function"),
        ),
        TestAction::assert_eq(
            "(function f() { return typeof eval('f'); })()",
            js_str!("function"),
        ),
        TestAction::assert_eq(
            "typeof (function* g() { 'use strict'; yield eval('g'); })().next().value",
            js_str!("function"),
        ),
        TestAction::assert_eq(
            "var h; (async function f() { 'use strict'; h = typeof eval('f'); })(); h",
            js_str!("function"),
        ),
        TestAction::assert_eq(
            "var i; (async function* f() { 'use strict'; i = typeof eval('f'); })().next(); i",
            js_str!("function"),
        ),
        TestAction::assert_eq(
            "(function f(a = eval('typeof f')) { return a; })()",
            js_str!("function"),
        ),
    ]);
}

#[test]
fn direct_eval_in_a_class_or_object_reads_the_bindings_around_it() {
    // Every case is in a function of its own: its `x` is a local of that function.
    let cases = [
        "return { m() { return eval('x'); } }.m();",
        "return { get m() { return eval('x'); } }.m;",
        "return { m(a = eval('x')) { return a; } }.m();",
        "return { *m() { yield eval('x'); } }.m().next().value;",
        "return { m() { return eval('() => x'); } }.m()();",
        "return Object.keys({ [eval('x')]() {} })[0];",
        "return new (class { m() { return eval('x'); } })().m();",
        "return (class { static m() { return eval('x'); } }).m();",
        "class C { #p() { return eval('x'); } m() { return this.#p(); } } return new C().m();",
        "return new (class { f = eval('x'); })().f;",
        "return (class { static f = eval('x'); }).f;",
        "return new (class { #f = eval('x'); g() { return this.#f; } })().g();",
        "return (class { static #f = eval('x'); static g() { return this.#f; } }).g();",
        "var r; class C { static { r = eval('x'); } } return r;",
        "var C = class { [eval('x')]() {} }; return Object.getOwnPropertyNames(C.prototype)[1];",
    ];
    run_test_actions(cases.map(|case| {
        TestAction::assert_eq(
            format!("(function () {{ var x = 'v'; {case} }})()"),
            js_str!("v"),
        )
    }));
    // The same for the bindings of a block.
    run_test_actions([
        TestAction::assert_eq(
            "(function () { var r; { let x = 'v'; r = { m() { return eval('x'); } }.m(); } return r; })()",
            js_str!("v"),
        ),
        TestAction::assert_eq(
            "(function () { var r; for (let x of ['v']) { r = { m() { return eval('x'); } }.m(); } return r; })()",
            js_str!("v"),
        ),
    ]);
}

#[test]
fn direct_eval_finds_the_arguments_of_its_function() {
    // Every case is a function expression that is called with `'v'` and gives `'v'`.
    let cases = [
        "function () { return eval('arguments[0]'); }",
        "function () { return (() => eval('arguments[0]'))(); }",
        "function () { return (() => () => eval('arguments[0]'))()(); }",
        "function () { return eval('eval(\"arguments[0]\")'); }",
        "function () { return eval('() => arguments[0]')(); }",
        "function () { return (eval)('arguments[0]'); }",
        "function (a) { return eval('arguments[0]'); }",
        "function (a = 1) { return eval('arguments[0]'); }",
        "function (a, b = eval('arguments[0]')) { return b; }",
        "function (a, b = () => eval('arguments[0]')) { return b(); }",
        "function (...a) { return eval('arguments[0]'); }",
        "function (a = 1) { var arguments; return eval('arguments[0]'); }",
        "function (a = 1) { var arguments; return arguments[0]; }",
        "function (a) { { let b; return eval('arguments[0]'); } }",
        "function (a) { return Object.keys({ [eval('arguments[0]')]() {} })[0]; }",
        // A parameter that is itself called `arguments`.
        "function (arguments) { return eval('arguments'); }",
        "function (arguments) { return (() => eval('arguments'))(); }",
    ];
    // In sloppy and in strict code.
    for directive in ["", "'use strict'; "] {
        run_test_actions(
            cases
                // Strict code does not allow a parameter called `arguments`.
                .iter()
                .filter(|case| directive.is_empty() || !case.starts_with("function (arguments)"))
                // Nor a `var arguments`.
                .filter(|case| directive.is_empty() || !case.contains("var arguments"))
                // A function with such parameters cannot have the directive itself, so it is
                // strict because the code around it is.
                .map(|case| {
                    TestAction::assert_eq(format!("{directive}({case})('v')"), js_str!("v"))
                }),
        );
    }

    // In the other kinds of function.
    run_test_actions([
        TestAction::assert_eq(
            "({ m() { return eval('arguments[0]'); } }).m('v')",
            js_str!("v"),
        ),
        TestAction::assert_eq(
            "(class { static m() { 'use strict'; return (() => eval('arguments[0]'))(); } }).m('v')",
            js_str!("v"),
        ),
        TestAction::assert_eq(
            "new (class { constructor() { this.x = eval('arguments[0]'); } })('v').x",
            js_str!("v"),
        ),
        TestAction::assert_eq(
            "(function* () { yield eval('arguments[0]'); })('v').next().value",
            js_str!("v"),
        ),
        TestAction::assert_eq(
            "(function* () { 'use strict'; yield (() => eval('arguments[0]'))(); })('v').next().value",
            js_str!("v"),
        ),
        TestAction::assert_eq(
            "var a; (async function () { a = eval('arguments[0]'); })('v'); a",
            js_str!("v"),
        ),
        // The async arrow function reads the arguments after the outer function awaits it.
        TestAction::run(
            "var b; (async function () { 'use strict'; b = await (async () => { await 0; return eval('arguments[0]'); })(); })('v');",
        ),
        TestAction::inspect_context(|context| context.run_jobs().unwrap()),
        TestAction::assert_eq("b", js_str!("v")),
        TestAction::assert_eq(
            "var c; (async function* () { c = eval('arguments[0]'); })('v').next(); c",
            js_str!("v"),
        ),
        TestAction::assert_eq(
            "Function('return eval(\"arguments[0]\")')('v')",
            js_str!("v"),
        ),
        // The object is mapped to the parameters.
        TestAction::assert_eq(
            "(function (a) { eval('arguments[0] = \"v\"'); return a; })('w')",
            js_str!("v"),
        ),
        TestAction::assert_eq(
            "(function (a) { eval('a = \"v\"'); return arguments[0]; })('w')",
            js_str!("v"),
        ),
        // `var arguments` in the text is the arguments object of the function.
        TestAction::assert_eq(
            "(function () { eval('var arguments = \"v\"'); return arguments; })('w')",
            js_str!("v"),
        ),
        TestAction::assert_native_error(
            "(function (a = eval('var arguments')) {})()",
            JsNativeErrorKind::Syntax,
            "variable declaration arguments in eval function already exists as a lexical variable",
        ),
    ]);
}

#[test]
fn a_var_named_like_a_parameter_starts_with_its_value() {
    // With parameter expressions the body has its own environment for `var`, and a `var` with
    // the name of a parameter (or `arguments`) is copied into it.
    let cases = [
        "function (a, b = 1) { var a; return a; }",
        "function (a = 1) { var a; return (() => a)(); }",
        "function (a, b = 1) { var a; return eval('a'); }",
        "function ([a], b = 1) { var a; return a[0] ?? a; }",
        "function (a = 1) { var arguments; return arguments[0]; }",
        "function (a = 1) { var arguments; return eval('arguments[0]'); }",
        "function (a, b = arguments) { var arguments; return arguments[0]; }",
        "function (a = 1) { var arguments; return a; }",
        "function (a, b = eval('1')) { var arguments; return a; }",
    ];
    run_test_actions(
        cases
            .iter()
            .map(|case| TestAction::assert_eq(format!("({case})('v')"), js_str!("v"))),
    );
}

/// What to put around an expression so that it is in strict code, in a script that is not strict.
const STRICT_PLACES: &[(&str, &str)] = &[
    // A function with `'use strict'`, and arrow functions nested in one.
    ("(function () { 'use strict'; return ", "; })()"),
    (
        "(function () { 'use strict'; return () => () => ",
        "; })()()()",
    ),
    // All parts of a class, declared or an expression.
    ("new (class { m() { return ", "; } })().m()"),
    ("new (class { m() { return (() => ", ")(); } })().m()"),
    ("new (class { constructor() { this.v = ", "; } })().v"),
    ("new (class { f = ", "; })().f"),
    ("(class { static f = ", "; }).f"),
    ("new (class { #f = ", "; g() { return this.#f; } })().g()"),
    (
        "(() => { let r; class A { static { r = ",
        "; } } return r; })()",
    ),
    (
        "(() => { let r; (class { static { r = ",
        "; } }); return r; })()",
    ),
    (
        "(() => { let r; class A extends (r = ",
        ", Object) {} return r; })()",
    ),
    ("(() => { let r; (class { [r = ", "] = 1 }); return r; })()"),
];

/// An expression, what it gives in strict code and what it gives in code that is not strict.
const STRICTNESS_PROBES: &[(&str, &str, &str)] = &[
    // A function in a block.
    (
        "(function () { { function g() {} } return typeof g; })()",
        "undefined",
        "function",
    ),
    // Writing to the name of a function expression.
    (
        "(function () { const f = function g() { try { g = 1; } catch (e) { return e.name; } return 'none'; }; return f(); })()",
        "TypeError",
        "none",
    ),
    // `arguments` after its parameter has changed.
    (
        "(function (a) { a = 2; return String(arguments[0]); })(1)",
        "1",
        "2",
    ),
];

#[test]
fn functions_in_strict_code_are_analysed_as_strict() {
    let mut actions = Vec::new();
    for (before, after) in STRICT_PLACES {
        for (probe, strict, _) in STRICTNESS_PROBES {
            actions.push(TestAction::assert_eq(
                format!("{before}{probe}{after}"),
                JsString::from(*strict),
            ));
        }
    }
    run_test_actions(actions);
}

#[test]
fn a_function_next_to_strict_code_is_not_strict() {
    // Each kind of strict code, then code that is not strict: beside it and in the same function.
    let strict = [
        "(function () { 'use strict'; });",
        "(class { m() {} });",
        "class D {}",
    ];
    let mut actions = Vec::new();
    for before in strict {
        for (probe, _, sloppy) in STRICTNESS_PROBES {
            for script in [
                format!("{{ {before} }} {probe}"),
                format!("(function () {{ {before} return {probe}; }})()"),
            ] {
                actions.push(TestAction::assert_eq(script, JsString::from(*sloppy)));
            }
        }
    }
    run_test_actions(actions);
}

#[test]
fn the_body_of_a_strict_function_is_strict() {
    // As above, but the block and the parameter are those of the strict function itself.
    run_test_actions([
        TestAction::assert_eq(
            "(function () { 'use strict'; { function g() {} } return typeof g; })()",
            js_str!("undefined"),
        ),
        TestAction::assert_eq(
            "new (class { m() { { function g() {} } return typeof g; } })().m()",
            js_str!("undefined"),
        ),
        TestAction::assert_eq(
            "(() => { let r; class A { static { { function g() {} } r = typeof g; } } return r; })()",
            js_str!("undefined"),
        ),
        TestAction::assert_eq(
            "new (class { m(a) { a = 2; return arguments[0]; } })().m(1)",
            1,
        ),
    ]);
}

/// Runs each script in a context of its own: a later call's `eval` adds a variable to the scope that
/// all calls of the function share, and the environment of an earlier call has no place for it.
fn run_each(cases: &[(&str, &str)]) {
    for (script, expected) in cases {
        run_test_actions([TestAction::assert_eq(
            format!("String((0, eval)({script:?}))"),
            JsString::from(*expected),
        )]);
    }
}

#[test]
fn a_closure_of_an_earlier_call_reads_past_a_later_evals_variable() {
    // Without the change these panic, or give the wrong answer.
    run_each(&[
        (
            r#"var F = [], b = 7; function g(x) { F.push(() => b); if (x) eval(x) } g("1"); g("var b = 1"); F[0]()"#,
            "7",
        ),
        (
            r#"var F = [], b = 7; function g(x) { F.push(() => typeof b); if (x) eval(x) } g("1"); g("var b = 1"); F[0]()"#,
            "number",
        ),
        (
            r#"var F = []; function g(x) { F.push(() => typeof c); eval(x) } g("1"); g("var c = 1"); F[0]()"#,
            "undefined",
        ),
        (
            r#"var F = []; function g(x) { F.push(() => c); eval(x) } g("1"); g("var c = 1"); try { F[0]() } catch (e) { e.name }"#,
            "ReferenceError",
        ),
    ]);
}

#[test]
fn a_closure_of_an_earlier_call_writes_past_a_later_evals_variable() {
    // Without the change these panic, or give the wrong answer.
    run_each(&[
        (
            r#"var F = [], b = 7; function g(x) { F.push(v => { b = v }); if (x) eval(x) } g("1"); g("var b = 1"); F[0](3); b"#,
            "3",
        ),
        (
            r#"var F = [], b = 7; function g(x) { F.push(() => b += 1); if (x) eval(x) } g("1"); g("var b = 1"); [F[0](), b].join()"#,
            "8,8",
        ),
        (
            r#"var F = [], b = 7; function g(x) { F.push(() => b++); if (x) eval(x) } g("1"); g("var b = 1"); [F[0](), b].join()"#,
            "7,8",
        ),
        (
            r#"var F = [], b = 7; function g(x) { F.push(() => b &&= 9); if (x) eval(x) } g("1"); g("var b = 1"); [F[0](), b].join()"#,
            "9,9",
        ),
        (
            r#"var F = [], b = 7; function g(x) { F.push(v => { [b] = [v] }); if (x) eval(x) } g("1"); g("var b = 1"); F[0](3); b"#,
            "3",
        ),
        (
            r#"var F = [], b = 7; function g(x) { F.push(v => { for (b of [v]); }); if (x) eval(x) } g("1"); g("var b = 1"); F[0](3); b"#,
            "3",
        ),
        (
            r#"var F = []; globalThis.c = 1; function g(x) { F.push(() => delete c); eval(x) } g("1"); g("var c = 2"); [F[0](), typeof c].join()"#,
            "true,undefined",
        ),
        (
            r#"var F = [], b = 7; (function () { var b = 5; function g(x) { F.push(() => b++); eval(x) } g("1"); g("var b = 1"); return [F[0](), b, F[0]()].join() })() + " " + b"#,
            "5,6,6 7",
        ),
    ]);
}

#[test]
fn an_eval_in_an_earlier_call_does_not_see_a_later_evals_variable() {
    // Without the change these panic, or give the wrong answer.
    run_each(&[
        (
            r#"var F = [], b = 7; function g(x) { F.push(s => eval(s)); if (x) eval(x) } g("1"); g("var b = 1"); [F[0]("b"), F[0]("typeof b"), F[0]("b = 3"), b].join()"#,
            "7,number,3,3",
        ),
        (
            r#"var F = [], b = 7; function g(x) { F.push(s => eval(s)); if (x) eval(x) } g(); g("var b = 1"); [F[0]("b"), F[0]("typeof b"), F[0]("b += 1"), b].join()"#,
            "7,number,8,8",
        ),
        (
            r#"var F = [], b = 7; function* g(x) { F.push(() => b); eval(x); yield; eval("var b = 2"); yield } var one = g("1"); one.next(); g("var b = 1").next(); var before = F[0](); one.next(); [before, F[0](), b].join()"#,
            "7,2,7",
        ),
    ]);
}

#[test]
fn a_call_skips_a_variable_that_is_not_there_on_the_way_to_with() {
    // Without the change these panic, or give the wrong answer.
    run_each(&[
        (
            r#"var o = { f() { return this === o } }, F = []; with (o) { var g = function (x) { F.push(() => f()); eval(x) } } g("1"); g("var f = 1"); F[0]()"#,
            "true",
        ),
        (
            r#"var o = { f() { return this === o } }; with (o) { var r = (function () { eval("var f = 1"); delete f; return f() })() } r"#,
            "true",
        ),
    ]);
}

#[test]
fn a_variable_that_only_a_later_call_has_is_not_found_by_an_earlier_one() {
    // There is no variable of that name further out either. Without the change these panic.
    run_each(&[
        (
            r#"var f = function (s) { eval(s); return () => c }; var a = f(''); f('var c = 2'); try { a() } catch (e) { e.name }"#,
            "ReferenceError",
        ),
        (
            r#"var f = function (s) { eval(s); return () => eval('typeof c') }; var a = f(''); f('var c = 2'); a()"#,
            "undefined",
        ),
        (
            r#"var f = function (s) { eval(s); return () => { c = 21; return c } }; var a = f(''); f('var c = 2'); [a(), globalThis.c].join()"#,
            "21,21",
        ),
        (
            r#"var f = function (s) { eval(s); return () => c }; var a = f(''); f('function c() {}'); try { a() } catch (e) { e.name }"#,
            "ReferenceError",
        ),
    ]);
}
