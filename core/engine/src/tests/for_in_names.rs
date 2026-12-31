//! Which names a `for`-`in` loop gives, and in which order: what its short way (topic `for-in-short`) must not
//! change. V8 gives the same names for the loops here that delete nothing they have still to give.

use crate::{
    Context, JsResult, JsString, JsValue, Source, js_string,
    object::{
        JsObject,
        host::{Exotic, HostExotic},
        internal_methods::{
            InternalMethodPropertyContext, ordinary_get_own_property, ordinary_own_property_keys,
        },
    },
    property::{Attribute, PropertyDescriptor, PropertyKey},
};
use boa_gc::{Finalize, Trace};

/// Each script gives the text of the names that its loops saw.
fn all_give(cases: &[(&str, &str)]) {
    let mut wrong = Vec::new();
    for (source, expected) in cases {
        let script = format!(
            "function names(o) {{ const seen = []; for (const k in o) seen.push(k); return seen.join(); }}\n{source}"
        );
        match Context::default().eval(Source::from_bytes(&script)) {
            Ok(value) if value == JsValue::from(JsString::from(*expected)) => {}
            other => wrong.push(format!("{source}\n    {other:?} is not {expected:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_names_of_the_object_and_their_order() {
    all_give(&[
        ("names({ b: 1, a: 2, c: 3 })", "b,a,c"),
        (
            "names({ b: 1, 10: 2, 2: 3, a: 4, [Symbol()]: 5 })",
            "2,10,b,a",
        ),
        ("names({})", ""),
        ("names(Object.create(null))", ""),
        ("const o = Object.create(null); o.x = 1; names(o)", "x"),
        (
            "const o = { a: 1 }; Object.defineProperty(o, 'h', { value: 2 }); o.b = 3; names(o)",
            "a,b",
        ),
        (
            "const o = {}; Object.defineProperty(o, 0, { value: 1 }); o[1] = 2; names(o)",
            "1",
        ),
        (
            "const o = {}; o[5] = 1; o[100000] = 2; o[0] = 3; names(o)",
            "0,5,100000",
        ),
        ("names([7, 8, 9])", "0,1,2"),
        ("names([7, , 9.5])", "0,2"),
        ("const a = ['x']; a.more = 1; names(a)", "0,more"),
        ("names('ab')", "0,1"),
        ("names(new String('ab'))", "0,1"),
        ("names(new Uint8Array(3))", "0,1,2"),
        (
            "const t = new Float64Array(2); t.more = 1; names(t)",
            "0,1,more",
        ),
        (
            "names(null) + names(undefined) + names(1) + names(true)",
            "",
        ),
        ("(function () { return names(arguments); })(1, 2)", "0,1"),
        ("function f() {} f.x = 1; names(f)", "x"),
        // More names than a shared shape holds, so the object has a shape of its own.
        (
            "const o = {}; for (let i = 0; i < 1100; i++) o['p' + i] = i; delete o.p0; names(o).slice(0, 11)",
            "p1,p2,p3,p4",
        ),
    ]);
}

#[test]
fn a_name_that_is_deleted_hidden_or_added_during_the_loop() {
    all_give(&[
        // A name that is gone before its turn is not given, one that is added is not given.
        (
            "const o = { a: 1, b: 2, c: 3 }, s = []; for (const k in o) { s.push(k); delete o.b; o.d = 4; } s.join()",
            "a,c",
        ),
        (
            "const o = { a: 1, b: 2 }, s = []; for (const k in o) { s.push(k); delete o.b; o.b = 5; } s.join()",
            "a,b",
        ),
        (
            "const o = { a: 1, b: 2, c: 3 }, s = []; for (const k in o) { s.push(k); \
             Object.defineProperty(o, 'b', { enumerable: false }); } s.join()",
            "a,c",
        ),
        (
            "const o = {}; Object.defineProperty(o, 'h', { value: 1, configurable: true }); o.a = 1; \
             const s = []; for (const k in o) s.push(k); \
             const p = { x: 1, h: 0, y: 2 }; Object.defineProperty(p, 'h', { enumerable: false, configurable: true }); \
             for (const k in p) { s.push(k); Object.defineProperty(p, 'h', { enumerable: true }); } s.join()",
            "a,x,h,y",
        ),
        (
            "const a = [1, 2, 3], s = []; for (const k in a) { s.push(k); a.length = 2; a.push(4); a.push(5); } s.join()",
            "0,1,2",
        ),
        (
            "const a = [1, 2, 3], s = []; for (const k in a) { s.push(k); a.pop(); } s.join()",
            "0,1",
        ),
        (
            "const o = { 0: 1, 1: 2 }, s = []; for (const k in o) { s.push(k); \
             Object.defineProperty(o, 1, { enumerable: false }); } s.join()",
            "0",
        ),
        // The object is given to a shape of its own and back during the loop.
        (
            "const o = { a: 1, b: 2, c: 3 }, s = []; for (const k in o) { s.push(k); \
             o.z = 1; delete o.z; } s.join()",
            "a,b,c",
        ),
    ]);
}

#[test]
fn the_names_of_the_prototypes() {
    all_give(&[
        (
            "names({ a: 1, __proto__: { b: 2, __proto__: { c: 3 } } })",
            "a,b,c",
        ),
        ("names(Object.create({ b: 2, 1: 1 }))", "1,b"),
        // The prototype has nothing but elements.
        ("names({ a: 1, __proto__: { 0: 1 } })", "a,0"),
        ("names({ a: 1, __proto__: [5] })", "a,0"),
        // A name of the object hides that of a prototype, also one that is not enumerable.
        ("names({ b: 1, a: 2, __proto__: { a: 3, c: 4 } })", "b,a,c"),
        (
            "const o = Object.create({ h: 1, c: 2 }); Object.defineProperty(o, 'h', { value: 0 }); names(o)",
            "c",
        ),
        (
            "const p = { c: 1 }; Object.defineProperty(p, 'h', { value: 0 }); \
             names({ a: 1, __proto__: { __proto__: p, b: 1 } })",
            "a,b,c",
        ),
        (
            "const mid = {}; Object.defineProperty(mid, 'h', { value: 0 }); mid.__proto__ = { h: 1, d: 1 }; \
             names({ a: 1, __proto__: mid })",
            "a,d",
        ),
        // A name that was gone does not hide.
        (
            "const o = { a: 1, b: 2, __proto__: { b: 3 } }, s = []; \
             for (const k in o) { s.push(k); delete o.b; } s.join()",
            "a,b",
        ),
        (
            "const o = { a: 1, 0: 1, __proto__: { x: 1 } }, s = []; \
             for (const k in o) { s.push(k); delete o.a; } s.join()",
            "0,x",
        ),
        // What the prototypes have is asked when the names of the object are done.
        (
            "const o = { a: 1, b: 2 }, s = []; for (const k in o) { s.push(k); \
             if (k === 'a') Object.prototype.late = 1; } s.join()",
            "a,b,late",
        ),
        (
            "const o = { a: 1, b: 2 }, s = []; for (const k in o) { s.push(k); \
             if (k === 'a') Object.setPrototypeOf(o, { a: 0, p: 1 }); } s.join()",
            "a,b,p",
        ),
        (
            "const o = { a: 1, __proto__: { p: 1 } }, s = []; for (const k in o) { s.push(k); \
             Object.setPrototypeOf(o, null); } s.join()",
            "a",
        ),
        (
            "const s = []; for (const k in [1]) { s.push(k); Array.prototype[1] = 2; Array.prototype.x = 3; } s.join()",
            "0,1,x",
        ),
        (
            "const p = []; Object.setPrototypeOf(p, null); p.length = 0; names({ a: 1, __proto__: p })",
            "a",
        ),
        ("names({ a: 1, __proto__: new String('xy') })", "a,0,1"),
        ("names({ a: 1, __proto__: new Uint8Array(1) })", "a,0"),
    ]);
}

#[test]
fn a_proxy_is_asked_as_before() {
    all_give(&[
        (
            "const log = []; const handler = new Proxy({}, { get(t, trap) { log.push(trap); } }); \
             names(new Proxy({ a: 1 }, handler)) + ' ' + log.join()",
            "a ownKeys,getOwnPropertyDescriptor,getPrototypeOf",
        ),
        (
            "const log = []; const handler = new Proxy({}, { get(t, trap) { log.push(trap); } }); \
             names({ b: 1, __proto__: new Proxy({ a: 1 }, handler) }) + ' ' + log.join()",
            "b,a ownKeys,getOwnPropertyDescriptor,getPrototypeOf",
        ),
    ]);
}

/// Like an object of the page: it has a name that is not stored in it.
#[derive(Trace, Finalize)]
struct OneMoreName;

impl HostExotic for OneMoreName {
    fn own_property_keys(object: &JsObject, context: &mut Context) -> JsResult<Vec<PropertyKey>> {
        let mut keys = ordinary_own_property_keys(object, context)?;
        keys.push(js_string!("named").into());
        Ok(keys)
    }

    fn get_own_property(
        object: &JsObject,
        key: &PropertyKey,
        context: &mut Context,
    ) -> JsResult<Option<PropertyDescriptor>> {
        if *key == PropertyKey::from(js_string!("named")) {
            return Ok(Some(
                PropertyDescriptor::builder()
                    .value(1)
                    .enumerable(true)
                    .configurable(true)
                    .build(),
            ));
        }
        let mut context = InternalMethodPropertyContext::new(context);
        ordinary_get_own_property(object, key, &mut context)
    }
}

#[test]
fn an_object_of_the_host_is_asked_as_before() {
    let mut context = Context::default();
    let prototype = context.intrinsics().constructors().object().prototype();
    let object = Exotic::object(Some(prototype), OneMoreName);
    context
        .register_global_property(js_string!("page"), object, Attribute::all())
        .expect("it is new");
    let seen = context
        .eval(Source::from_bytes(
            "function names(o) { const s = []; for (const k in o) s.push(k); return s.join(); }
             page.stored = 1;
             names(page) + ' ' + names({ a: 1, __proto__: page })",
        ))
        .expect("it runs");
    assert_eq!(
        seen,
        JsValue::from(js_string!("stored,named a,stored,named"))
    );
}
