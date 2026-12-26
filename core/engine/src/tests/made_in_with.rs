//! Code made from a text while a `with` is running (the topic `function-in-with`). Every expected
//! answer is what the standard says.

use crate::{
    Context, JsArgs, JsNativeErrorKind, JsResult, JsValue, NativeFunction, Script, Source,
    TestAction, js_string, run_test_actions,
};

/// Runs each script in a context of its own and compares `String` of its `var result`, after the
/// jobs have run.
fn assert_each_leaves(cases: &[(&'static str, &str)]) {
    for (script, expected) in cases {
        run_test_actions([
            TestAction::run(*script),
            TestAction::inspect_context(|context| context.run_jobs().expect("the jobs run")),
            TestAction::assert(format!("String(result) === {expected:?}")),
        ]);
    }
}

/// The variables of these functions live in registers, and a call of one ended the process.
#[test]
fn a_function_calls_its_own_variables() {
    assert_each_leaves(&[
        (
            r#"var result; with ({}) { result = new Function("var g = () => 1; return g()")() }"#,
            "1",
        ),
        (
            r#"var result; with ({}) { result = Function("g", "return g()")(() => 2) }"#,
            "2",
        ),
        (
            r#"var result; with ({}) { result = new Function("return (function () { let g = () => 3; return g() })()")() }"#,
            "3",
        ),
        (
            r#"var result, G = (function* () {}).constructor; with ({}) { result = new G("var g = () => 4; yield g()")().next().value }"#,
            "4",
        ),
        (
            r#"var result, A = (async function () {}).constructor; with ({}) { new A("var g = () => 5; return await g()")().then(v => result = v) }"#,
            "5",
        ),
        (
            r#"var result, A = (async function* () {}).constructor; with ({}) { new A("var g = () => 6; yield g()")().next().then(v => result = v.value) }"#,
            "6",
        ),
        // The `with` is further out, and the function is made in a function in it.
        (
            r#"var result; with ({}) { (function () { result = new Function("var g = () => 7; return g()")() })() }"#,
            "7",
        ),
    ]);
}

#[test]
fn a_function_sees_the_global_scope_alone() {
    assert_each_leaves(&[
        (
            r#"var x = "global", result; with ({ x: "object" }) { result = new Function("return x")() }"#,
            "global",
        ),
        (
            r#"var x = "global", result; (function () { var x = "local"; with ({ x: "object" }) { result = new Function("return (() => x)()")() } })()"#,
            "global",
        ),
        (
            r#"var o = { x: 1 }, x = 0, result; with (o) { new Function("x = 2")() } result = [o.x, x]"#,
            "1,2",
        ),
        // A function found by its name alone has no `this`; the object of a `with` would be one.
        (
            r#"var f = function () { "use strict"; return this }, result; with ({ f }) { result = new Function("return f()")() }"#,
            "undefined",
        ),
        // A `with` and an `eval` of its own work as ever.
        (
            r#"var x = 0, result; with ({ x: 1 }) { result = new Function("o", "with (o) { var g = () => x; return g() }")({ x: 2 }) }"#,
            "2",
        ),
        (
            r#"var x = 0, result; with ({ x: 1 }) { result = new Function("return eval('var g = () => x; g()')")() }"#,
            "0",
        ),
    ]);
}

/// A direct `eval` sees the object, an indirect one does not.
#[test]
fn an_eval_calls_its_own_variables() {
    assert_each_leaves(&[
        (
            r#"var x = 0, result; with ({ x: 1 }) { result = eval("var g = () => x; g()") }"#,
            "1",
        ),
        (
            r#"var x = 0, result; with ({ x: 1 }) { result = eval("let g = () => x; g()") }"#,
            "1",
        ),
        (
            r#"var x = 0, result; with ({ x: 1 }) { result = eval("'use strict'; var g = () => x; g()") }"#,
            "1",
        ),
        (
            r#"var x = 0, result; with ({ x: 1 }) { result = eval("(function f(n) { let g = () => x; return n ? f(0) : g() })(1)") }"#,
            "1",
        ),
        (
            r#"var x = 0, result; with ({ x: 1 }) { result = eval("(class { static m(g = () => x) { return g() } }).m()") }"#,
            "1",
        ),
        (
            r#"var x = 0, result; with ({ x: 1 }) { result = (0, eval)("(function () { let g = () => x; return g() })()") }"#,
            "0",
        ),
        (
            r#"var x = 0, result; with ({ x: 1 }) { result = (0, eval)("'use strict'; let g = () => x; g()") }"#,
            "0",
        ),
    ]);
}

/// The browser makes the function of an event handler attribute inside one `with` for each object
/// around it, so a `with` is running in all that such a handler does itself.
#[test]
fn an_event_handler_calls_its_own_variables() {
    assert_each_leaves(&[
        (
            r#"var x = 0, result; var handler = (function () { with (arguments[0]) return (function () { with (arguments[0]) return ({ onclick: function (event) { var g = () => x + event; return g() } }).onclick; }) })({ x: 1 })({ x: 2 }); result = handler(10)"#,
            "12",
        ),
        (
            r#"var x = 0, result; var handler = (function () { with (arguments[0]) return ({ onclick: function (event) { return new Function("e", "var g = () => x + e; return g()")(event) } }).onclick; })({ x: 1 }); result = handler(10)"#,
            "10",
        ),
    ]);
}

/// A host runs the text of a `setTimeout` as a script. Here it does so inside a `with`.
#[test]
fn a_script_of_the_host_sees_the_global_scope_alone() {
    fn run(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        let text = args.get_or_undefined(0).to_string(context)?.to_vec();
        Script::parse(Source::from_utf16(&text), None, context)?.evaluate(context)
    }

    run_test_actions([
        TestAction::inspect_context(|context| {
            context
                .register_global_callable(js_string!("run"), 1, NativeFunction::from_fn_ptr(run))
                .expect("the name is free");
        }),
        TestAction::assert_eq(
            r#"var x = 0; with ({ x: 1 }) { run("(function () { let g = () => x; return g() })()") }"#,
            0,
        ),
    ]);
}

/// Nor does a direct `eval` in such code see the private names of a class around the call.
#[test]
fn private_names_around_are_not_seen() {
    run_test_actions([
        TestAction::run(
            r#"class A {
                #x = 1;
                static direct(o) { return eval("o.#x") }
                static indirect() { return (0, eval)("eval('(o) => o.#x')") }
                static made(o) { return new Function("o", "return eval('o.#x')")(o) }
                static after(o) { try { A.indirect() } catch {} new Function("")(); return o.#x + eval("o.#x") }
            }"#,
        ),
        TestAction::assert_eq("A.direct(new A)", 1),
        TestAction::assert_native_error(
            "A.indirect()",
            JsNativeErrorKind::Syntax,
            "invalid private identifier",
        ),
        TestAction::assert_native_error(
            "A.made(new A)",
            JsNativeErrorKind::Syntax,
            "invalid private identifier",
        ),
        // They are there again afterwards.
        TestAction::assert_eq("A.after(new A)", 2),
    ]);
}
