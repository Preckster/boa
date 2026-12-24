//! `Context::scripted_caller_global`: the realm of the code that is running, as a host asks for it.
#![allow(unused_crate_dependencies)]

use boa_engine::realm::Realm;
use boa_engine::{Context, JsValue, NativeFunction, Source, js_string, property::Attribute};

/// `who(hidden)`: the `name` of the global of the scripted caller, or `"none"`.
fn who(_: &JsValue, args: &[JsValue], context: &mut Context) -> boa_engine::JsResult<JsValue> {
    let hidden = args.first().map_or(Ok(0), |value| value.to_u32(context))?;
    match context.scripted_caller_global(hidden as usize) {
        Some(global) => global.get(js_string!("name"), context),
        None => Ok(js_string!("none").into()),
    }
}

/// Makes `name` and `who` in the current realm.
fn set_up(context: &mut Context, name: &str) {
    context
        .register_global_property(js_string!("name"), js_string!(name), Attribute::all())
        .unwrap();
    context
        .register_global_callable(js_string!("who"), 0, NativeFunction::from_fn_ptr(who))
        .unwrap();
}

/// A context whose first realm is `a`, with a second realm `b` that the script of `a` reaches as `b`.
fn two_realms() -> (Context, Realm) {
    let mut context = Context::default();
    set_up(&mut context, "a");
    let a_global = context.global_object();

    let b = context.create_realm().unwrap();
    let a = context.enter_realm(b.clone());
    set_up(&mut context, "b");
    context
        .register_global_property(js_string!("a"), a_global, Attribute::all())
        .unwrap();
    let b_global = context.global_object();
    context.enter_realm(a);
    context
        .register_global_property(js_string!("b"), b_global, Attribute::all())
        .unwrap();
    (context, b)
}

fn run(context: &mut Context, source: &str) -> String {
    let value = context.eval(Source::from_bytes(source)).unwrap();
    context.run_jobs().unwrap();
    let value = if source.contains("seen") {
        context.eval(Source::from_bytes("seen")).unwrap()
    } else {
        value
    };
    value.to_string(context).unwrap().to_std_string_escaped()
}

#[test]
fn the_caller_is_the_code_that_runs() {
    let (mut context, _b) = two_realms();
    b_eval(
        &mut context,
        "function f() { return who() } function g() { return a.who() }",
    );

    assert_eq!(run(&mut context, "who()"), "a");
    // A native function of another realm does not change who calls it.
    assert_eq!(run(&mut context, "b.who()"), "a");
    // A function of another realm is the caller of what it calls.
    assert_eq!(run(&mut context, "b.f()"), "b");
    assert_eq!(run(&mut context, "b.g()"), "b");
    // `eval` and `Function` of another realm make code of that realm.
    assert_eq!(run(&mut context, "b.eval('a.who()')"), "b");
    assert_eq!(run(&mut context, "b.Function('return a.who()')()"), "b");
    // Built-in functions of another realm between the code and the native function.
    assert_eq!(run(&mut context, "b.Reflect.apply(b.who, null, [])"), "a");
    assert_eq!(
        run(
            &mut context,
            "b.Array.prototype.map.call([0], () => b.who())[0]"
        ),
        "a"
    );
    // After the native function of another realm has returned, the code is its own again.
    assert_eq!(run(&mut context, "b.who(); who()"), "a");
}

#[test]
fn a_job_has_a_caller_only_in_code() {
    let (mut context, _b) = two_realms();
    b_eval(
        &mut context,
        "async function f() { await 0; return a.who() }",
    );

    assert_eq!(
        run(
            &mut context,
            "var seen; Promise.resolve().then(() => { seen = b.who() })"
        ),
        "a"
    );
    assert_eq!(
        run(&mut context, "var seen; b.f().then(v => { seen = v })"),
        "b"
    );
    // A native function that the engine calls as a job has no scripted caller.
    assert_eq!(
        run(
            &mut context,
            "var seen; Promise.resolve(0).then(who).then(v => { seen = v })"
        ),
        "none"
    );
}

#[test]
fn hidden_calls_are_not_the_caller() {
    let (mut context, _b) = two_realms();

    assert_eq!(run(&mut context, "who(1)"), "none");
    assert_eq!(run(&mut context, "(() => who(1))()"), "a");
    assert_eq!(run(&mut context, "(() => who(2))()"), "none");
}

/// Runs `source` as a script of the realm `b`.
fn b_eval(context: &mut Context, source: &str) {
    context
        .eval(Source::from_bytes(&format!("b.eval({source:?})")))
        .unwrap();
}
