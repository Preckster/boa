//! `JsObject::get_function_realm` as an embedder sees it (the topic `function-realm`).

#![allow(unused_crate_dependencies)]

use boa_engine::realm::Realm;
use boa_engine::{Context, JsObject, JsResult, Source};

/// Evaluates `source` with `realm` as the current realm and gives the object that it evaluates to.
fn object_in(realm: &Realm, source: &str, context: &mut Context) -> JsObject {
    let old = context.enter_realm(realm.clone());
    let value = context.eval(Source::from_bytes(source));
    context.enter_realm(old);
    value
        .expect("the script runs")
        .as_object()
        .expect("an object")
}

/// A function, and a bound function and a proxy of it, belong to the realm that the function was
/// made in, whichever realm asks and wherever the wrapper was made.
#[test]
fn a_function_has_the_realm_that_made_it() -> JsResult<()> {
    let context = &mut Context::default();
    let first = context.realm().clone();
    let second = context.create_realm()?;

    let function = object_in(&second, "(function () {})", context);
    assert_eq!(function.get_function_realm(context)?, second);

    // The wrappers are made in the first realm, around the function of the second.
    context
        .global_object()
        .set(boa_engine::js_string!("foreign"), function, true, context)?;
    for source in [
        "Function.prototype.bind.call(foreign, null)",
        "new Proxy(foreign, {})",
    ] {
        let wrapper = object_in(&first, source, context);
        assert!(wrapper.get_function_realm(context)? == second, "{source}");
    }
    Ok(())
}

/// An object that is no function has no realm of its own: the answer is the current realm.
#[test]
fn an_object_that_is_no_function_gives_the_current_realm() -> JsResult<()> {
    let context = &mut Context::default();
    let first = context.realm().clone();
    let second = context.create_realm()?;

    let object = object_in(&second, "({})", context);
    assert_eq!(object.get_function_realm(context)?, first);
    Ok(())
}

/// A revoked proxy is a `TypeError`, as the standard says.
#[test]
fn a_revoked_proxy_is_an_error() {
    let context = &mut Context::default();
    let realm = context.realm().clone();
    let proxy = object_in(
        &realm,
        "const r = Proxy.revocable(function () {}, {}); r.revoke(); r.proxy",
        context,
    );
    let error = proxy
        .get_function_realm(context)
        .expect_err("a revoked proxy has no realm");
    assert!(error.to_string().starts_with("TypeError"), "{error}");
}
