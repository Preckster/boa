//! `JsError::thrown_by`: an exception belongs to the script whose code threw it, or made its error object.
#![allow(unused_crate_dependencies)]

use std::path::Path;

use boa_engine::{
    Context, JsError, JsResult, JsValue, Script, Source, error::ThrownBy, js_string,
    vm::ActiveRunnable,
};

fn parse(context: &mut Context, path: &str, code: &str) -> Script {
    let source = Source::from_bytes(code).with_path(Path::new(path));
    Script::parse(source, None, context).expect("the script parses")
}

fn run(context: &mut Context, path: &str, code: &str) -> JsResult<JsValue> {
    parse(context, path, code).evaluate(context)
}

// Written as the answer of `thrown_by` is, to be compared with it.
#[allow(clippy::unnecessary_wraps)]
fn script(path: &str) -> Option<ThrownBy> {
    Some(ThrownBy::Script(Some(Path::new(path).into())))
}

/// Runs `make` as `maker.js`, then `call` as `page.js`, which throws.
fn thrown(make: &str, call: &str) -> Option<ThrownBy> {
    let context = &mut Context::default();
    run(context, "maker.js", make).expect("the maker does not throw");
    let error = run(context, "page.js", call).expect_err(call);
    error.thrown_by().cloned()
}

#[test]
fn an_exception_belongs_to_the_script_that_made_the_code() {
    for make in [
        "function f() { null.x; }",
        "function f() { throw 1; }",
        "function f() { throw new Error('x'); }",
        "function f() { JSON.parse('{'); }",
        "function f() { eval('}'); }",
        "function f() { [1].forEach(() => { null.x; }); }",
        "function f() { class E extends Error {} throw new E('x'); }",
        "eval('globalThis.f = function () { null.x; }');",
        "eval('globalThis.f = function () { throw 1; }');",
        "eval('globalThis.f = function () { throw new Error(1); }');",
        "globalThis.f = (0, eval)('(function () { null.x; })');",
        "globalThis.f = new Function('null.x');",
        "globalThis.f = new Function('throw 1');",
        "globalThis.f = new Function('eval(\"null.x\")');",
    ] {
        assert_eq!(thrown(make, "f();"), script("maker.js"), "{make}");
    }
}

#[test]
fn the_code_of_the_caller_is_its_own() {
    let make = "function call(f) { f(); } function make() { return new Error('x'); }";
    for code in [
        "null.x;",
        "eval('null.x');",
        "(0, eval)('null.x');",
        "new Function('null.x')();",
        "call(() => { null.x; });",
        "call(new Function('throw 1'));",
        "JSON.parse('{');",
    ] {
        assert_eq!(thrown(make, code), script("page.js"), "{code}");
    }
    // An error object keeps the script that made it, whoever throws it.
    assert_eq!(thrown(make, "throw make();"), script("maker.js"));
    assert_eq!(
        thrown(
            "function f() { null.x; }",
            "try { f(); } catch (e) { throw e; }"
        ),
        script("maker.js")
    );
}

#[test]
fn it_lasts_through_the_value() {
    let context = &mut Context::default();
    for code in ["null.x;", "throw new Error('x');"] {
        let error = run(context, "maker.js", code).expect_err(code);
        let value = error.into_opaque(context).expect("a value");
        let error = JsError::from_opaque(value);
        assert_eq!(error.thrown_by().cloned(), script("maker.js"), "{code}");
    }
}

/// Lets the host call `eval` with `code`, with no script running, and gives what threw.
fn eval_by_the_host(context: &mut Context, code: &str) -> Option<ThrownBy> {
    let eval = context
        .global_object()
        .get(js_string!("eval"), context)
        .expect("`eval` is there");
    let eval = eval.as_callable().expect("a function");
    let error = eval
        .call(&JsValue::undefined(), &[js_string!(code).into()], context)
        .expect_err(code);
    error.thrown_by().cloned()
}

#[test]
fn code_of_the_host_belongs_to_the_script_that_it_names() {
    let context = &mut Context::default();
    assert_eq!(eval_by_the_host(context, "null.x"), Some(ThrownBy::Nobody));
    let named = parse(context, "named.js", "");
    context.set_fallback_script_or_module(Some(ActiveRunnable::Script(named)));
    assert_eq!(eval_by_the_host(context, "null.x"), script("named.js"));
    // The text does not parse, so no code of it has run.
    assert_eq!(eval_by_the_host(context, "}"), None);
}

#[test]
fn a_script_without_a_path_is_a_script() {
    let context = &mut Context::default();
    let error = context
        .eval(Source::from_bytes("null.x"))
        .expect_err("it throws");
    assert_eq!(error.thrown_by(), Some(&ThrownBy::Script(None)));
}
