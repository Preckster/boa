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
        "function (a, b = eval('1')) { var a; return a; }",
        "function (a, b = eval('1')) { var arguments; return arguments[0]; }",
        "function (a, b = eval('1')) { var a; var a; return (() => a)(); }",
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

// One of the probes declares a function in a block, which is seen outside the
// block with the feature only.
#[cfg(feature = "annex-b")]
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

#[test]
fn a_constant_inside_a_with_is_looked_up() {
    // Outside of the `with` the compiler reads `c` from a register. The object can have a `c` of its own.
    run_test_actions([
        TestAction::run("function id(v) { return v; }"),
        TestAction::assert_eq(
            "(function (o) { const c = 1; with (o) { return c + 1; } })({ c: 5 })",
            6,
        ),
        TestAction::assert_eq(
            "(function (o) { const c = 1; with (o) { return id(c); } })({ c: 5 })",
            5,
        ),
        TestAction::assert_eq(
            "(function (o) { const c = 1; with (o) { return id(c); } })({})",
            1,
        ),
    ]);
}

/// Runs each script on its own and compares `String` of what it gives.
fn assert_each_gives(cases: &[(&str, &str)]) {
    for (script, expected) in cases {
        run_test_actions([TestAction::assert(format!(
            "String((0, eval)({script:?})) === {expected:?}"
        ))]);
    }
}

#[test]
fn a_var_of_eval_in_a_function_with_parameter_expressions() {
    assert_each_gives(&[
        // The body has the name already.
        (
            "(function (a = 1) { var c = 5; eval('var c'); return c })()",
            "5",
        ),
        (
            "(function (a = 1) { var c = 5; eval('var c = 6'); return c })()",
            "6",
        ),
        // A parameter has it: the `var` is a new one of the body.
        (
            "(function (a = 1, c = 7) { eval('var c'); return c })()",
            "undefined",
        ),
        (
            "(function (a = 1, c = 7, d = () => c) { eval('var c = 3'); return [c, d()] })()",
            "3,7",
        ),
        // Code in the parameters does not see what the body declares.
        (
            "(function (a = 1, d = () => typeof z) { eval('var z = 3'); return [z, d()] })()",
            "3,undefined",
        ),
        (
            "(function (a = eval('var z = 3'), b = () => z) { var z; return [z, b()] })()",
            ",3",
        ),
        (
            "(function (a = eval('var z = 3'), b = () => z) { eval('var z = 4'); return [z, b()] })()",
            "4,3",
        ),
        (
            "try { (function (c, a = eval('var c = 3')) {})(9); 'ran' } catch (e) { e.name }",
            "SyntaxError",
        ),
        // The new name: read, captured, deleted, and gone outside.
        (
            "(function (a = 1) { eval('var c = 4'); return c })() + typeof c",
            "4undefined",
        ),
        (
            "(function (a = 1) { eval('var c = 2'); return () => c })()()",
            "2",
        ),
        (
            "(function (a = 1) { var f = () => c; eval('var c = 9'); return f() })()",
            "9",
        ),
        (
            "(function (a = 1) { eval('var c = 2'); return [delete c, typeof c] })()",
            "true,undefined",
        ),
        (
            "(function (a = 1, f = 2) { eval('function f() {}'); return typeof f })()",
            "function",
        ),
        (
            "(function (a = 1) { eval(\"eval('var c = 2')\"); return c })() + typeof c",
            "2undefined",
        ),
        // Arrow function, generator and strict code.
        (
            "((a = 1) => { var c = 5; eval('var c = 6'); return c })()",
            "6",
        ),
        (
            "((a = 1, c = 7) => { eval('var c'); return c })()",
            "undefined",
        ),
        (
            "[...(function* (a = 1) { var c = 5; eval('var c = 6'); yield c; eval('var c = 8'); yield c })()]",
            "6,8",
        ),
        (
            "new (class { m(a = 1, c = 2) { var d = 4; eval('var c = 3; var d = 5'); return [c, d] } })().m()",
            "2,4",
        ),
        // `this`, `new.target`, `arguments` and `super` are still those of the function.
        (
            "new (class extends (class { n() { return 'n' } }) { m(a = 1) { eval('var c'); return [eval('super.n()'), eval('this instanceof Object'), eval('arguments.length'), super.n()] } })().m()",
            "n,true,0,n",
        ),
        (
            "new (function (a = 1) { eval('var c'); this.t = eval('typeof new.target') })().t",
            "function",
        ),
        (
            "new (class extends (class {}) { constructor(a = 1) { eval('var c'); super(); this.x = a } })().x",
            "1",
        ),
        (
            "new (class extends (class {}) { constructor(a = 1) { eval('var c'); eval('super()'); this.x = a } })().x",
            "1",
        ),
    ]);
}

#[cfg(feature = "annex-b")]
#[test]
fn a_function_in_a_block_with_parameter_expressions_stays_in_the_function() {
    assert_each_gives(&[
        (
            "(function (a = 1) { { function w() {} } return typeof w })() + typeof w",
            "functionundefined",
        ),
        (
            "(function (a = 1) { var w = 2; { function w() {} } return typeof w })() + typeof w",
            "functionundefined",
        ),
        (
            "(function (a = 1, b = () => typeof w) { { function w() {} } return b() + typeof w })()",
            "undefinedfunction",
        ),
        (
            "(function (a = 1) { var r = () => typeof w; { function w() {} } return r() })()",
            "function",
        ),
        (
            "(function (w = 1) { { function w() {} } return typeof w })() + typeof w",
            "numberundefined",
        ),
        (
            "(function (a = 1) { if (a) function w() {} return typeof w })() + typeof w",
            "functionundefined",
        ),
        (
            "(function (a = 1) { { function w() {} } return eval('typeof w') })() + typeof w",
            "functionundefined",
        ),
        (
            "(function (a = 1) { eval('{ function w() {} }'); return typeof w })() + typeof w",
            "functionundefined",
        ),
        // Arrow function, generator and strict code.
        (
            "(({ a }) => { { function w() {} } return typeof w })({}) + typeof w",
            "functionundefined",
        ),
        (
            "(function* (a = 1) { { function w() {} } yield typeof w })().next().value + typeof w",
            "functionundefined",
        ),
        (
            "new (class { m(a = 1) { { function w() {} } return typeof w } })().m() + typeof w",
            "undefinedundefined",
        ),
    ]);
}

#[cfg(feature = "annex-b")]
#[test]
fn a_function_called_arguments_in_a_block() {
    assert_each_gives(&[
        (
            "(function (a) { { function arguments() {} } return a })(1)",
            "1",
        ),
        // A function that uses its arguments object keeps it: the block leaves it as it is, which
        // Test262 asks for (`annexB/language/function-code/block-decl-func-skip-arguments.js`).
        (
            "(function (a) { { function arguments() {} } return typeof arguments })(1)",
            "object",
        ),
        (
            "(function (a = 1) { var t = typeof arguments; { function arguments() {} } return t + typeof arguments })(1)",
            "objectobject",
        ),
        (
            "(function (x = () => typeof arguments) { { function arguments() {} } return x() + typeof arguments })()",
            "objectobject",
        ),
        // A function that does not use it has the name in the block as any other.
        (
            "(function (a) { { function arguments() {} return typeof arguments } })(1)",
            "function",
        ),
        (
            "(function (a = 1) { { function arguments() {} } return a })(2)",
            "2",
        ),
        (
            "(function ({a}) { { function arguments() {} } return a })({a: 3})",
            "3",
        ),
        (
            "(function* (a = 1) { { function arguments() {} } yield a })().next().value",
            "1",
        ),
        // Arrow function, generator and strict code.
        (
            "(() => { var t = typeof arguments; { function arguments() {} } return t + typeof arguments })()",
            "undefinedfunction",
        ),
        (
            "((a = 1) => { { function arguments() {} } return a })()",
            "1",
        ),
        (
            "(function () { (() => { { function arguments() {} } })(); return typeof arguments })()",
            "object",
        ),
        (
            "(function* (a) { { function arguments() {} } yield a })(1).next().value",
            "1",
        ),
        (
            "try { eval(\"'use strict'; { function arguments() {} }\") } catch (e) { e.name }",
            "SyntaxError",
        ),
    ]);
}

#[test]
fn a_computed_name_of_a_class_method_is_analysed() {
    assert_each_gives(&[
        (
            "(function () { return (class { static [eval('arguments[0]')]() { return 1 } }).x() })('x')",
            "1",
        ),
        (
            "(function () { return new (class { [eval('arguments[0]')]() { return 2 } })().x() })('x')",
            "2",
        ),
        (
            "(function (a = 1) { return (class { static [eval('arguments[0]')]() { return 3 } }).x() })('x')",
            "3",
        ),
        (
            "(function () { var k = 'x'; return (class { static [(() => k)()]() { return 4 } }).x() })()",
            "4",
        ),
        // Arrow function, generator and strict code.
        (
            "(function () { return (() => (class { static [eval('arguments[0]')]() { return 5 } }).x())() })('x')",
            "5",
        ),
        (
            "(function* () { class C { get [eval('arguments[0]')]() { return 6 } } yield new C().x })('x').next().value",
            "6",
        ),
        (
            "(function () { 'use strict'; return (class { static [eval('arguments[0]')]() { return 7 } }).x() })('x')",
            "7",
        ),
    ]);
}

#[test]
fn a_var_of_eval_belongs_to_one_call() {
    // `f` runs `s` in a function between its `let x` and an arrow function that reads `x`.
    const F: &str =
        "function f(s) { let x = 1; return (function () { eval(s); return (() => x)(); })(); }";
    let after = |calls: &str| format!("{F} {calls}");
    let cases = [
        (after("[f('var x = 2'), f(''), f('var x = 3'), f('')].join()"), "2,1,3,1"),
        (after("f('function x() {}'); String(f(''))"), "1"),
        (
            "function f(s) { eval(s); return typeof y } [f('var y = 1'), f(''), typeof y].join()".into(),
            "number,undefined,undefined",
        ),
        (
            "function f(s) { eval(s); return (() => typeof y)() } [f('var y = 1'), f('')].join()".into(),
            "number,undefined",
        ),
        // With parameter expressions.
        (
            "function f(s, a = 1) { eval(s); return (() => typeof y)() } [f('var y = 1'), f('')].join()".into(),
            "number,undefined",
        ),
        // The second call deletes its own `var`, and the first one's closure keeps its.
        (
            "function f(s) { eval(s); return () => typeof y } var a = f('var y = 1'); var b = f('var y = 2; delete y'); [a(), b()].join()".into(),
            "number,undefined",
        ),
        // Two `eval`s of one call share their `var`s.
        (
            "function f() { eval('var y = 1'); eval('var y; y += 1'); return eval('(() => y)')() } [f(), f()].join()".into(),
            "2,2",
        ),
        // Arrow function and generator.
        (
            "var f = (s) => { eval(s); return typeof y }; [f('var y = 1'), f('')].join()".into(),
            "number,undefined",
        ),
        (
            "function* f(s) { eval(s); yield typeof y } [f('var y = 1').next().value, f('').next().value].join()".into(),
            "number,undefined",
        ),
        // Strict code keeps the `var`s of `eval` to itself.
        (
            "function f(s) { 'use strict'; let x = 1; eval(s); return (() => x)() } [f('var x = 2'), f('')].join()".into(),
            "1,1",
        ),
    ];
    run_test_actions(cases.iter().map(|(script, expected)| {
        TestAction::assert_eq(script.clone(), JsString::from(*expected))
    }));
}

/// Runs each script and compares what it gives.
fn each_gives(cases: &[(&'static str, &'static str)]) {
    run_test_actions(
        cases
            .iter()
            .map(|&(script, expected)| TestAction::assert_eq(script, JsString::from(expected))),
    );
}

#[test]
fn a_suspended_generator_sees_a_var_that_an_eval_adds_later() {
    each_gives(&[
        (
            "function o() { let x = 1; return (function m(s) {
                function* g() { let q = 0; const c = () => q; yield; yield x + c(); }
                const i = g(); i.next(); eval(s); return i.next().value;
            })('var x = 5'); } String(o())",
            "5",
        ),
        // Suspended inside a block, and a write.
        (
            "var x = 1; var r = (function (s) {
                function* g() { { let q = 0; (() => q); yield; x += q + 1; yield x; } }
                const i = g(); i.next(); eval(s); return i.next().value;
            })('var x = 5'); [r, x].join()",
            "6,1",
        ),
    ]);
}

#[test]
fn an_async_function_that_waits_sees_a_var_that_an_eval_adds_later() {
    run_test_actions([
        TestAction::run(
            "var x = 1, seen; (function (s) {
                (async function () { { let q = 0; (() => q); await 0; seen = x + q; } })();
                eval(s);
            })('var x = 5')",
        ),
        TestAction::inspect_context(|context| context.run_jobs().unwrap()),
        TestAction::assert_eq("seen", 5),
    ]);
}

#[test]
fn a_closure_made_before_an_eval_sees_its_var() {
    each_gives(&[
        // A variable from further out, read with a block in between.
        (
            "function o() { var x = 1; return (function (s) {
                var f; { let q = 0; f = () => q + x; }
                eval(s); return f();
            })('var x = 5'); } String(o())",
            "5",
        ),
        // A global name, which no scope has.
        (
            "(function (s) {
                var f; { let q = 0; f = () => { (() => q); return typeof y; }; }
                eval(s); return f();
            })('var y = 5')",
            "number",
        ),
        // A closure of a closure, and the other ways to use a name.
        (
            "var x = 1; var r = (function (s) {
                var g; { let q = 0; g = function () { let p = q; return [
                    () => p + x, () => typeof x, () => x = p + 7, () => x++, () => delete x, () => x,
                ]; }; }
                var f = g(); eval(s); return f.map(h => h()).join();
            })('var x = 5'); [r, x].join()",
            "5,number,7,7,true,1,1",
        ),
    ]);
}

#[cfg(feature = "annex-b")]
#[test]
fn a_lexical_name_hides_block_functions_inside_its_own_construct_only() {
    // What comes before and after `{ function f() {} }` in a construct that declares `f` itself.
    let constructs = [
        ("{ let f;", "}"),
        ("switch (0) { case 0: let f;", "}"),
        ("for (let f; ; ) {", "break; }"),
        ("for (let f in { k: 1 }) {", "}"),
        ("for (const f of [0]) {", "}"),
        ("try { throw {}; } catch ({ f }) {", "}"),
    ];
    for (start, end) in constructs {
        for (body, expected) in [
            // The function stands before the construct: it gets its `var`.
            (format!("{{ function f() {{}} }} {start} {end}"), "function"),
            // The function stands inside: it gets none.
            (
                format!("{start} {{ function f() {{}} }} {end}"),
                "undefined",
            ),
        ] {
            let function = format!("(function () {{ {body} return typeof f }})()");
            let script = format!("{body} typeof f");
            // In a function, in the text of an `eval`, and in a script.
            assert_each_gives(&[(&function, expected), (&script, expected)]);
            run_test_actions([
                TestAction::run(body.clone()),
                TestAction::assert(format!("typeof f === {expected:?}")),
            ]);
        }
    }
    // The `var` is there from the start of the text of the `eval`, so strict code can write it.
    assert_each_gives(&[(
        "(function () { 'use strict'; g = 2 })(); { function g() {} } { let g } typeof g",
        "function",
    )]);
}

#[test]
fn a_var_that_only_an_earlier_call_declared_does_not_hide_a_name() {
    each_gives(&[
        // A parameter, with parameter expressions.
        (
            "var a = 'outer', R = [];
            function f(a = 1) { R.push(eval('a')); eval('var a') }
            f(); f(); R.join()",
            "1,1",
        ),
        // A `let` of a block.
        (
            "var a = 'outer', R = [];
            { let a = 1; var g = function () { R.push(eval('a')); eval('var a') }; g(); g(); }
            R.join()",
            "1,1",
        ),
        // A `catch` parameter, read by a closure and written.
        (
            "var a = 'outer', R = [];
            try { throw 1 } catch (a) {
                var g = function (s) { eval(s); R.push((() => a)()); eval('a += 1') };
                g('var a = 9'); g(''); g('');
            }
            [R.join(), a].join()",
            "9,1,2,outer",
        ),
        // A parameter between two functions.
        (
            "var a = 'outer';
            (function (a) {
                var g = function () { var r = eval('a'); eval('var a'); return r };
                return [g(), g()].join();
            })(1)",
            "1,1",
        ),
        // Deleted in the same call.
        (
            "var a = 'outer';
            (function (a) { return (function () { eval('var a = 2; delete a'); return eval('a') })() })(1) + ''",
            "1",
        ),
    ]);
}

#[test]
fn a_var_that_only_an_earlier_call_declared_does_not_hide_a_global_let_of_another_script() {
    run_test_actions([
        TestAction::run("let x = 'global'; let y = 'global'; const z = 'global'"),
        // Read.
        TestAction::assert_eq(
            "var R = []; function f() { R.push(eval('x')); eval('var x') } f(); f(); R.join()",
            js_str!("global,global"),
        ),
        // Written.
        TestAction::assert_eq(
            "function g(s) { eval(s); return eval('y = y + 1') } g('var y = 1'); g(''); y",
            js_str!("global1"),
        ),
        // A `const` is not written. A plain assignment, a pattern and the head of a loop compile
        // to different instructions.
        TestAction::assert_eq(
            "function h(s, t) { eval(s); try { eval(t) } catch (e) { return e.name } return 'written' }
            ['z = 1', '[z] = [1]', 'for (z of [1]);'].map(t => [h('var z = 0', t), h('', t), z]).join()",
            js_str!("written,TypeError,global,written,TypeError,global,written,TypeError,global"),
        ),
        // A `let` of a script that ran after the function was made.
        TestAction::run(
            "function k() { var r = eval('typeof w === \"undefined\" ? 0 : w'); eval('var w'); return r }",
        ),
        TestAction::run("k()"),
        TestAction::run("let w = 'later'"),
        TestAction::assert_eq("[k(), k()].join()", js_str!("later,later")),
    ]);
}

#[test]
fn what_else_was_made_before_an_eval_sees_its_var() {
    each_gives(&[
        // A constructor, and the initializer of a class field.
        (
            "var x = 1; var r = (function (s) {
                var h; { let q = 0; (() => q); h = function () { this.v = q + x }; }
                eval(s); return new h().v;
            })('var x = 5'); [r, x].join()",
            "5,1",
        ),
        (
            "var x = 1; var r = (function (s) {
                var C; { let q = 0; (() => q); C = class { v = q + x }; }
                eval(s); return new C().v;
            })('var x = 5'); [r, x].join()",
            "5,1",
        ),
        // Inside a `with`.
        (
            "var R = [], o = {};
            with (o) { { let a = 1; var g = function () { R.push(eval('a')); eval('var a') } } }
            g(); g(); R.join()",
            "1,1",
        ),
    ]);
}

#[test]
fn a_call_after_an_eval_var_takes_the_with_object_as_this() {
    each_gives(&[(
        "var o = { c: function () { return this === o ? 'o' : 'other' } };
        var f; with (o) { f = function (s) { eval(s); return eval('c()'); }; }
        [f('var c = function () { return 1 }'), f('')].join()",
        "1,o",
    )]);
}

#[test]
fn a_text_of_eval_that_declares_a_name_twice_is_refused() {
    let texts = [
        "function g() { let a; var a }",
        "(function () { const a = 1; var a })",
        "() => { var a; let a }",
        "(async () => { let a; { var a } })",
        "(function* () { let a; var a })",
        "({ m() { let a; var a } })",
        "(class { static { let a; var a } })",
    ];
    let script = format!(
        "var texts = {texts:?};
        texts.filter(t => {{
            try {{ (function (a = 1) {{ eval(t) }})(); return true }}
            catch (e) {{ return e.name !== 'SyntaxError' }}
        }}).join()"
    );
    run_test_actions([TestAction::assert_eq(script, JsString::from(""))]);
}

#[cfg(feature = "annex-b")]
#[test]
fn a_function_in_a_block_of_an_eval_is_a_var_of_one_call() {
    let cases = [
        (
            "function f(s) { eval(s); return typeof w } [f('{ function w() {} }'), f(''), typeof w].join()",
            "function,undefined,undefined",
        ),
        (
            "function f(s, a = 1) { eval(s); return typeof w } [f('{ function w() {} }'), f(''), typeof w].join()",
            "function,undefined,undefined",
        ),
        (
            "function f() { eval('var w = 1; { function w() {} }'); return typeof w } [f(), f(), typeof w].join()",
            "function,function,undefined",
        ),
    ];
    run_test_actions(
        cases
            .iter()
            .map(|&(script, expected)| TestAction::assert_eq(script, JsString::from(expected))),
    );
}

#[cfg(feature = "annex-b")]
#[test]
fn a_function_in_a_block_of_an_eval_in_a_block_is_a_var_of_the_function() {
    // The scopes of the block were made before the call, so their outer scope is not the copy that
    // has the `var`s of the `eval`.
    assert_each_gives(&[
        (
            "(function () { { let x = 0; eval('{ function g() { return 1 } }'); (() => x); } return typeof g })()",
            "function",
        ),
        (
            "(function (a = 1) { { let x = 0; eval('{ function g() { return 1 } }'); (() => x); } return typeof g })()",
            "function",
        ),
    ]);
}

#[test]
fn the_scopes_in_a_computed_name_of_a_class_method_have_their_places() {
    // The functions around the arrow function need no environment at run time.
    assert_each_gives(&[
        (
            "(function () { return (class { static [(function () { var u; return (function () { let a = 'k'; return (() => a)() })() })()]() { return 1 } }).k() })()",
            "1",
        ),
        (
            "(function () { return new (class { [(function () { var u; return (function () { let a = 'k'; return (() => a)() })() })()]() { return 2 } })().k() })()",
            "2",
        ),
    ]);
}

// A later call's `eval` adds a variable to the scope that all calls of the function share, and the
// environment of an earlier call has no place for it.

#[test]
fn a_closure_of_an_earlier_call_reads_past_a_later_evals_variable() {
    // Without the change these panic, or give the wrong answer.
    assert_each_gives(&[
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
    assert_each_gives(&[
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
    assert_each_gives(&[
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
    assert_each_gives(&[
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
    assert_each_gives(&[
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

#[test]
fn an_earlier_call_reads_its_parameter_past_a_later_evals_variable() {
    // The `var` of the `eval` is a new one of the body, not the parameter. Without the change this
    // panics.
    assert_each_gives(&[(
        "var f = function (s, p = 1, c = 7) { eval(s); return () => c }; var a = f(''); f('var c = 2'); a()",
        "7",
    )]);
}

#[cfg(feature = "annex-b")]
#[test]
fn a_made_function_is_not_strict_because_the_context_is() {
    // The analysis of the scopes took the strictness of the context and the compiler did not, so
    // the second binding of a function in a block was missing: a panic.
    let mut actions = vec![TestAction::inspect_context(|context| context.strict(true))];
    for body in [
        "{ function g() {} } return typeof g;",
        "if (true) function g() {} return typeof g;",
        "function f() { { function g() {} } return typeof g; } return f();",
        "return (() => { { function g() {} } return typeof g; })();",
    ] {
        actions.push(TestAction::assert_eq(
            format!("Function('{body}')()"),
            js_str!("function"),
        ));
    }
    for kind in [
        "function* () {}",
        "async function () {}",
        "async function* () {}",
    ] {
        actions.push(TestAction::run(format!(
            "Object.getPrototypeOf({kind}).constructor('{{ function g() {{}} }}')();"
        )));
    }
    actions.push(TestAction::assert_eq(
        "Function('\"use strict\"; { function g() {} } return typeof g;')()",
        js_str!("undefined"),
    ));
    run_test_actions(actions);
}

/// The lists of declared names have a set beside them from the 17th name on. The same rules hold for
/// short and long ones: a name that is declared twice is one variable, a function wins over a `var`, a
/// parameter keeps its value, and a function in a block does not become a `var` over a `let`.
#[test]
fn many_declared_names_follow_the_rules_of_few() {
    for count in [0, 1, 14, 15, 16, 17, 18, 40, 300] {
        let filler = |kind: &str| -> String {
            (0..count)
                .map(|i| format!("{kind}{i}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let vars = if count == 0 {
            String::new()
        } else {
            format!("var {};", filler("v"))
        };
        let lets = if count == 0 {
            String::new()
        } else {
            format!("let {};", filler("l"))
        };
        let functions = (0..count)
            .map(|i| format!("function f{i}() {{ return {i} }}"))
            .collect::<Vec<_>>()
            .concat();
        let parameters = (0..count)
            .map(|i| format!("p{i}, "))
            .collect::<Vec<_>>()
            .concat();
        let last = count.max(1) - 1;
        let body = format!(
            "{vars} {functions} {lets}
             var twice = 1; var twice;
             function g() {{ return 'first' }} var g; function g() {{ return 'last' }}
             let own = 'let';
             {{ function own() {{}} }}
             {{ function block() {{ return 'block' }} }}
             var kept;
             var all = [twice, g(), own, block(), typeof v{last}, typeof f{last}, typeof kept];"
        );
        let v = "undefined";
        let f = if count == 0 { "undefined" } else { "function" };
        let expected = |kept: &str| format!("1,last,let,block,{v},{f},{kept}");

        let function = format!("(function ({parameters}kept) {{ {body} return String(all) }})");
        let undefined: String = (0..count).map(|_| "0, ").collect();
        let with_expressions =
            format!("(function ({parameters}kept, more = 1) {{ {body} return String(all) }})");
        // `eval` is indirect: a script of its own, or a direct one in a function.
        let script = format!("{body} String(all)");
        assert_each_gives(&[
            (
                format!("{function}({undefined}'x')").as_str(),
                expected("string").as_str(),
            ),
            (
                format!("{with_expressions}({undefined}'x')").as_str(),
                expected("string").as_str(),
            ),
            (script.as_str(), expected("undefined").as_str()),
            (
                format!("(function () {{ return eval({script:?}) }})()").as_str(),
                expected("undefined").as_str(),
            ),
        ]);
        run_test_actions([
            TestAction::run(body),
            TestAction::assert(format!("String(all) === {:?}", expected("undefined"))),
        ]);
    }
}

// A block function that may not be a `var` is not copied out of its block, also when another
// function of the same name may.
#[cfg(feature = "annex-b")]
#[test]
fn only_the_allowed_one_of_two_block_functions_of_a_name_is_a_var() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            if (0) { function g() {} }
            { let g; { function g() {} } }
            var script = typeof g;
            function body() {
                { function f() { return 1; } }
                { let f; { function f() { return 2; } } }
                return f();
            }
            function hidden() {
                { let f; { function f() {} } }
                if (0) { function f() {} }
                return typeof f;
            }
        "#}),
        TestAction::assert_eq("script", js_str!("undefined")),
        TestAction::assert_eq("body()", 1),
        TestAction::assert_eq("hidden()", js_str!("undefined")),
        TestAction::assert_eq(
            "eval('if (0) { function h() {} } { let h; { function h() {} } } typeof h')",
            js_str!("undefined"),
        ),
        TestAction::assert_eq(
            "(function () { eval('{ function k() { return 1; } } { let k; { function k() { return 2; } } }'); return k(); })()",
            1,
        ),
    ]);
}

// The copy of a block function goes to the variable environment, past the object of a `with`.
#[cfg(feature = "annex-b")]
#[test]
fn a_block_function_is_copied_past_the_object_of_a_with() {
    for (source, expected) in [
        (
            "(function () { var o = { f: 5 }; with (o) { { function f() {} } } return typeof o.f + ' ' + typeof f; })()",
            "number function",
        ),
        (
            "(function () { var o = { f: 5 }; with (o) { function f() {} } return typeof o.f + ' ' + typeof f; })()",
            "number function",
        ),
        (
            "(function (a = 1) { var o = { f: 5 }; with (o) { { function f() {} } } return typeof o.f + ' ' + typeof f; })()",
            "number function",
        ),
        (
            "(function () { var o = { f: 5 }; with (o) { eval('{ function f() {} }'); } return typeof o.f + ' ' + typeof f + ' ' + typeof globalThis.f; })()",
            "number function undefined",
        ),
        (
            "(function () { var o = { f: 5 }; eval('with (o) { { function f() {} } }'); return typeof o.f + ' ' + typeof f + ' ' + typeof globalThis.f; })()",
            "number function undefined",
        ),
        (
            "(function () { var o = {}; with (o) { { function f() {} } } return typeof o.f + ' ' + typeof f; })()",
            "undefined function",
        ),
        (
            "var o = { g: 5 }; with (o) { { function g() {} } } typeof o.g + ' ' + typeof g",
            "number function",
        ),
        (
            "var p = { h: 5 }; eval('with (p) { { function h() {} } }'); typeof p.h + ' ' + typeof h",
            "number function",
        ),
    ] {
        run_test_actions([TestAction::assert_eq(source, JsString::from(expected))]);
    }
}

// A block function in the text of a direct `eval` is not copied when a scope between the `eval` and
// the `var`s of the function has the name. The parameter of a `catch` that is a plain name does not
// count.
#[cfg(feature = "annex-b")]
#[test]
fn an_eval_does_not_copy_a_block_function_past_a_lexical_name() {
    for (source, expected) in [
        (
            "(function (f) { with ({}) { function f() {} eval('{ function f() {} }'); } return typeof f; })(4)",
            "number",
        ),
        (
            "(function () { var r; { let f = 1; eval('{ function f() {} }'); r = f; } return r + ' ' + typeof f; })()",
            "1 undefined",
        ),
        (
            "(function () { let f = 1; eval('{ function f() {} }'); return f + ''; })()",
            "1",
        ),
        (
            "(function () { { function f() { return 1; } eval('{ function f() { return 2; } }'); return f() + ''; } })()",
            "1",
        ),
        (
            "(function () { var r; switch (0) { case 0: function f() { return 1; } eval('{ function f() { return 2; } }'); r = f(); } return r + ' ' + f(); })()",
            "1 1",
        ),
        (
            "(function () { for (let f = 0; f < 1; f++) { eval('{ function f() {} }'); } return typeof f; })()",
            "undefined",
        ),
        (
            "(function (a = 1) { { let f; eval('{ function f() {} }'); } return typeof f; })()",
            "undefined",
        ),
        (
            r#"(function () { { let f; eval("eval('{ function f() {} }')"); } return typeof f; })()"#,
            "undefined",
        ),
        (
            "(function () { try { throw {f: 1}; } catch ({f}) { eval('{ function f() {} }'); } return typeof f; })()",
            "undefined",
        ),
        (
            "(function () { var r; try { throw 1; } catch (f) { eval('{ function f() {} }'); r = typeof f; } return r + ' ' + typeof f; })()",
            "number function",
        ),
        (
            "(function (f) { eval('{ function f() {} }'); return typeof f; })(4)",
            "function",
        ),
        (
            "(function () { eval('var f = 1'); eval('{ function f() {} }'); return typeof f; })()",
            "function",
        ),
        (
            "{ let g = 1; eval('{ function g() {} }'); } typeof g",
            "undefined",
        ),
    ] {
        run_test_actions([TestAction::assert_eq(source, JsString::from(expected))]);
    }
}

// A function that an `eval` declares goes to the variable environment, past the object of a
// `with`. Each expected value is V8's.
#[test]
fn a_function_of_an_eval_is_declared_past_the_object_of_a_with() {
    for (source, expected) in [
        (
            "(function () { with ({ f: 1 }) { eval('function f() {}'); } return typeof f; })()",
            "function",
        ),
        (
            "(function () { var o = { f: 1 }; with (o) { eval('function f() {}'); } return typeof o.f + ' ' + typeof f; })()",
            "number function",
        ),
        (
            "(function () { var o = { f: 1 }; with (o) { eval('function f() {}'); } return o.f + ' ' + typeof globalThis.f; })()",
            "1 undefined",
        ),
        (
            "(function () { var o = { f: 1 }, f = 2; with (o) { eval('function f() {}'); } return o.f + ' ' + typeof f; })()",
            "1 function",
        ),
        (
            "(function (f) { var o = { f: 1 }; with (o) { eval('function f() {}'); } return o.f + ' ' + typeof f; })(2)",
            "1 function",
        ),
        (
            "(function () { var o = { f: 1, g: 2, h: 3 }; with (o) { eval('function* f() {} async function g() {} async function* h() {}'); } return o.f + o.g + o.h + ' ' + typeof f + typeof g + typeof h; })()",
            "6 functionfunctionfunction",
        ),
        (
            "(function () { var o = { f: 1 }; eval('with (o) { eval(\"function f() {}\") }'); return o.f + ' ' + typeof f; })()",
            "1 function",
        ),
        (
            "(function () { var o = { f: 1 }; eval('function f() {}'); delete f; with (o) { eval('function f() {}'); } return o.f + ' ' + typeof f; })()",
            "1 function",
        ),
        (
            "(function () { var o = { f: 1 }, r; with (o) { eval('function f() {}'); r = delete o.f; eval('function f() { return 3 }'); } return typeof o.f + ' ' + f(); })()",
            "undefined 3",
        ),
        (
            "(function () { var o = { f: 1 }; with (o) { eval('function f() {}'); } var r = delete f; return r + ' ' + typeof f + ' ' + o.f; })()",
            "true undefined 1",
        ),
        (
            "(function () { var o = { f: 1 }; try { throw 2 } catch (f) { with (o) { eval('function f() {}'); } return o.f + ' ' + f; } })()",
            "1 2",
        ),
        (
            "(function () { var o = { f: 1 }; try { throw 2 } catch (f) { with (o) { eval('function f() {}'); } } return o.f + ' ' + typeof f; })()",
            "1 function",
        ),
        (
            "(function (a = 1) { var o = { f: 1 }; with (o) { eval('function f() {}'); } return o.f + ' ' + typeof f; })()",
            "1 function",
        ),
        (
            "(function () { var o = { f: 1 }; return (function () { with (o) { eval('function f() {}'); } return o.f + ' ' + typeof f; })(); })()",
            "1 function",
        ),
        (
            "var p = { q: 1 }; (function () { with (p) { eval('function q() {}'); } return p.q + ' ' + typeof q; })() + ' ' + typeof globalThis.q",
            "1 function undefined",
        ),
        (
            "var s = { u: 1 }; with (s) { eval('function u() {}'); } s.u + ' ' + typeof u",
            "1 function",
        ),
        (
            "(function () { var o = { v: 1 }; with (o) { eval('var v = 2'); } return o.v + ' ' + typeof v; })()",
            "2 undefined",
        ),
        (
            "(function () { var o = { w: 1 }; with (o) { eval('\"use strict\"; function w() {}'); } return o.w + ' ' + typeof w; })()",
            "1 undefined",
        ),
        (
            "(function () { \"use strict\"; var o = { x: 1 }; eval('function x() {}'); return o.x + ' ' + typeof x; })()",
            "1 undefined",
        ),
        (
            "(function () { var o = { f: 1 }, n = 0; var p = new Proxy(o, { set() { n++; return true } }); with (p) { eval('function f() {}'); } return n + ' ' + o.f; })()",
            "0 1",
        ),
    ] {
        run_test_actions([TestAction::assert_eq(source, JsString::from(expected))]);
    }
}
