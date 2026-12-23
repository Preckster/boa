//! What a getter, a setter and a proxy trap get as `this` or as the receiver, when the access goes through the
//! global object of a realm whose `this` is another object (the topic `global-accessor-this`).

#![allow(unused_crate_dependencies)]

use std::rc::Rc;

use boa_engine::context::{ContextBuilder, HostHooks, intrinsics::Intrinsics};
use boa_engine::property::PropertyDescriptor;
use boa_engine::{Context, JsObject, JsResult, JsValue, Source, js_string};

/// A host whose realms have a `this` that is not their global object.
struct OtherThis;

impl HostHooks for OtherThis {
    fn create_global_this(&self, intrinsics: &Intrinsics) -> Option<JsObject> {
        Some(JsObject::with_object_proto(intrinsics))
    }
}

fn eval(context: &mut Context, source: &str) -> JsResult<JsValue> {
    context.eval(Source::from_bytes(source))
}

fn assert_true(context: &mut Context, source: &str) {
    let value = eval(context, source).expect(source);
    assert_eq!(value, JsValue::from(true), "{source}");
}

/// A context with the accessor `me` on `holder`, which records in `seen` what it was called on.
fn context_with_accessor(holder: impl Fn(&mut Context) -> JsObject) -> Context {
    let mut context = ContextBuilder::new()
        .host_hooks(Rc::new(OtherThis))
        .build()
        .expect("a context");
    let getter =
        eval(&mut context, "(function () { 'use strict'; return this; })").expect("a getter");
    let setter = eval(
        &mut context,
        "(function (value) { 'use strict'; value.seen = this; })",
    )
    .expect("a setter");
    let holder = holder(&mut context);
    holder
        .define_property_or_throw(
            js_string!("me"),
            PropertyDescriptor::builder()
                .get(getter)
                .set(setter)
                .configurable(true),
            &mut context,
        )
        .expect("an accessor");
    context
}

/// Each way in which a name alone reaches an accessor. The loop reads at one place more than once, so that the
/// read through the inline cache is made too.
fn assert_accessor_sees_this(context: &mut Context) {
    assert_true(context, "me === this");
    assert_true(
        context,
        "(function () { let ok = true; for (let i = 0; i < 4; i++) ok = ok && me === this; return ok; }).call(this)",
    );
    assert_true(context, "typeof me === 'object' && (() => me)() === this");
    assert_true(context, "eval('me') === this");
    assert_true(context, "var box = {}; me = box; box.seen === this");
    assert_true(
        context,
        "(function () { 'use strict'; const box = {}; me = box; return box.seen; })() === this",
    );
    assert_true(context, "var box = {}; [me] = [box]; box.seen === this");
}

#[test]
fn an_accessor_of_the_global_object() {
    let mut context = context_with_accessor(|context| context.global_object());
    assert_accessor_sees_this(&mut context);
    // A read by the host while the global object's realm is current.
    let this = eval(&mut context, "this").expect("this");
    let global = context.global_object();
    let found = global.get(js_string!("me"), &mut context).expect("a value");
    assert_eq!(found, this);
}

#[test]
fn an_accessor_that_the_global_object_inherits() {
    let mut context =
        context_with_accessor(|context| context.intrinsics().constructors().object().prototype());
    assert_accessor_sees_this(&mut context);
}

#[test]
fn a_proxy_in_the_prototype_chain_of_the_global_object() {
    let mut context = ContextBuilder::new()
        .host_hooks(Rc::new(OtherThis))
        .build()
        .expect("a context");
    let proxy = eval(
        &mut context,
        "var seen = []; new Proxy(Object.create(Object.prototype), { \
             has(target, key) { return key === 'trapped' || Reflect.has(target, key); }, \
             get(target, key, receiver) { if (key === 'trapped') return receiver; return Reflect.get(target, key); }, \
             set(target, key, value, receiver) { if (key === 'trapped') { value.seen = receiver; return true; } \
                 return Reflect.set(target, key, value, receiver); } })",
    )
    .expect("a proxy")
    .as_object()
    .expect("an object");
    assert!(context.global_object().set_prototype(Some(proxy)));
    // `var seen` is on the global object, and `this` is another object: names, not properties of `this`.
    assert_true(&mut context, "trapped === this");
    assert_true(
        &mut context,
        "var box = {}; trapped = box; box.seen === this",
    );
}

#[test]
fn a_data_property_stays_on_the_global_object() {
    let mut context = ContextBuilder::new()
        .host_hooks(Rc::new(OtherThis))
        .build()
        .expect("a context");
    eval(
        &mut context,
        "var declared = 1; declared = 2; undeclared = 3;",
    )
    .expect("writes");
    let global = context.global_object();
    for (name, value) in [("declared", 2), ("undeclared", 3)] {
        let found = global
            .get(js_string!(name), &mut context)
            .expect("a property");
        assert_eq!(found, JsValue::from(value), "{name}");
    }
    assert_true(
        &mut context,
        "this.declared === undefined && this.undeclared === undefined",
    );
}

#[test]
fn an_accessor_of_another_object_keeps_its_receiver() {
    let mut context = ContextBuilder::new()
        .host_hooks(Rc::new(OtherThis))
        .build()
        .expect("a context");
    assert_true(
        &mut context,
        "var o = { get me() { return this; } }; o.me === o && Reflect.get(o, 'me', o) === o",
    );
}
