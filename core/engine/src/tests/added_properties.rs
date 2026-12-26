//! An inline cache entry for a write that adds a property ends when the write would do something
//! else: a setter or a read-only property comes onto the chain of prototypes, or the object can
//! get no new properties. The rule is in `vm/inline_cache/mod.rs`. All values are those of V8.

use boa_gc::control;
use boa_parser::Source;

use crate::{Context, TestAction, run_test_actions, vm::Holder};

/// `add(o)` writes `o.x`, and has done it often enough for its cache to know the way.
const SITE: &str = "const add = o => { 'use strict'; o.x = 1; }; \
     const warm = make => { for (let i = 0; i < 3; i++) add(make()); return make(); }; \
     const refused = o => { try { add(o); return false; } catch (e) { return e instanceof TypeError; } }; \
     const P = { p: 0 }, M = { __proto__: P, m: 0 }, make = () => ({ __proto__: M });";

const SCRIPTS: &[&str] = &[
    "const o = warm(make); add(o); o.x === 1 && Object.keys(o).join() === 'x' && \
     Object.getOwnPropertyDescriptor(o, 'x').writable",
    // Several properties, in their order, at objects of one constructor.
    "function C(a) { this.a = a; this.b = a + 1; this.c = a + 2; } let s = ''; \
     for (let i = 0; i < 4; i++) { const o = new C(i); s += Object.keys(o).join('') + o.a + o.b + o.c; } \
     s === 'abc012abc123abc234abc345'",
    // A setter comes onto a prototype, near and far.
    "const o = warm(make); let got; Object.defineProperty(M, 'x', { set(v) { got = v; }, configurable: true }); \
     add(o); got === 1 && !Object.hasOwn(o, 'x')",
    "const o = warm(make); let got; Object.defineProperty(P, 'x', { set(v) { got = v; }, configurable: true }); \
     add(o); got === 1 && !Object.hasOwn(o, 'x')",
    // The same on a built-in object, which keeps its own list of properties.
    "const o = warm(make); let got; Object.defineProperty(Object.prototype, 'x', { set(v) { got = v; }, configurable: true }); \
     add(o); delete Object.prototype.x; got === 1 && !Object.hasOwn(o, 'x')",
    // A setter that defines the property itself runs for each object, also from two levels up.
    "let n = 0; const R = { set x(v) { n++; Object.defineProperty(this, 'x', \
     { value: v, writable: true, enumerable: true, configurable: true }); } }, Q = { __proto__: R }; \
     const put = o => { o.x = 1; }; for (let i = 0; i < 4; i++) put({ __proto__: Q }); \
     for (let i = 0; i < 4; i++) put({ __proto__: R }); n === 8",
    // Above a writable property of a prototype the write adds one; then that one becomes read-only.
    "const D = { x: 0 }, of = () => ({ __proto__: D }); const o = warm(of); add(o); \
     const r = o.x === 1 && D.x === 0 && Object.hasOwn(o, 'x'); \
     Object.defineProperty(D, 'x', { writable: false }); const p = of(); r && refused(p) && !Object.hasOwn(p, 'x')",
    // A name that is an index is an element: the next property has its own place.
    "const put = o => { o['0'] = 1; }; put({}); put({}); const o = {}; put(o); o.y = 2; \
     o[0] === 1 && o.y === 2 && Object.keys(o).join() === '0,y'",
    // A setter further up that only takes itself away adds nothing: the next object's write adds the property.
    "Object.defineProperty(P, 'x', { set() { delete P.x; }, configurable: true }); add(make()); \
     const o = make(); add(o); o.x === 1 && Object.hasOwn(o, 'x')",
    // A read-only property refuses the write.
    "const o = warm(make); Object.defineProperty(P, 'x', { value: 9, configurable: true }); \
     refused(o) && !Object.hasOwn(o, 'x') && o.x === 9",
    "const o = warm(make); Object.defineProperty(Object.prototype, 'x', { value: 9, configurable: true }); \
     const r = refused(o); delete Object.prototype.x; r && !Object.hasOwn(o, 'x')",
    // The object can get no new property: its shape is the same.
    "const o = warm(make); Object.preventExtensions(o); refused(o) && !Object.hasOwn(o, 'x')",
    "const o = warm(make); Object.seal(o); refused(o) && !Object.hasOwn(o, 'x')",
    // Without strict mode it does nothing.
    "const put = o => { o.x = 1; }; put({}); put({}); const o = Object.preventExtensions({}); put(o); \
     !Object.hasOwn(o, 'x')",
    // Another prototype somewhere on the way.
    "const o = warm(make); let got; Object.setPrototypeOf(M, { set x(v) { got = v; } }); \
     add(o); got === 1 && !Object.hasOwn(o, 'x')",
    "const o = warm(make); Object.setPrototypeOf(P, new Proxy({}, { set: () => false })); \
     refused(o) && !Object.hasOwn(o, 'x')",
    // A write to a primitive is refused also when its wrapper could take the property.
    "add(new Number(1)); add(new Number(2)); add(new Number(3)); refused(4)",
    // Objects of other kinds with the shape of an ordinary one.
    "const put = o => { o.x = 1; }; const a = Object.create(Int8Array.prototype); put(a); put(a); \
     const t = new Int8Array(1); put(t); put(new Int8Array(1)); t.x === 1 && t[0] === 0",
    "const put = o => { o.x = 1; }; put({}); put({}); let n = 0; \
     const p = new Proxy({}, { set() { n++; return true; } }); put(p); put(p); n === 2",
    // More shapes than a site keeps: the additions do not make the writes of the others miss.
    "const put = o => { o.x = 1; return o.x; }; let ok = true; \
     for (let i = 0; i < 12; i++) ok = put({ ['k' + (i % 6)]: 0 }) === 1 && ok; ok",
    // Elements and `length` are not properties of a shape.
    "const put = o => { o.x = 1; }; const a = [1]; put(a); put([2]); const b = [3]; put(b); \
     b.x === 1 && b.length === 1",
];

fn script(body: &str) -> String {
    format!("{{ {SITE} {body} }}")
}

#[test]
fn additions_do_what_a_write_does() {
    for body in SCRIPTS {
        run_test_actions([TestAction::assert(script(body))]);
    }
}

/// At the most properties of a shared shape the object gets a list of its own, which no entry may hand to
/// another object. Where that is, is tried around the number.
#[test]
fn an_object_with_a_list_of_its_own_keeps_it_to_itself() {
    run_test_actions([TestAction::assert(
        "{ let ok = true; for (let n = 1018; n < 1028; n++) { \
         const full = () => { const o = {}; for (let i = 0; i < n; i++) o['p' + i] = i; return o; }; \
         const add = o => { o.x = 1; }; const a = full(); add(a); const b = full(); add(b); a.y = 1; b.z = 2; \
         ok = ok && a.x === 1 && b.x === 1 && !('y' in b) && !('z' in a) && a.y === 1 && b.z === 2; } ok }",
    )]);
}

/// The collector runs at every allocation, so nothing that an entry says is kept by luck.
#[test]
fn additions_under_a_collection_at_every_allocation() {
    for body in SCRIPTS {
        std::thread::spawn(move || {
            let mut context = Context::default();
            control::set_threshold(0);
            control::set_growth(false);
            let value = context
                .eval(Source::from_bytes(&script(body)))
                .expect("the script runs");
            assert_eq!(value.as_boolean(), Some(true), "{body}");
        })
        .join()
        .expect("the script holds");
    }
}

/// Additions of more shapes than a site keeps do not make it megamorphic, and do not push out an entry
/// for a property that is there.
#[test]
fn additions_do_not_fill_a_site() {
    run_test_actions([
        TestAction::run(
            "function put(o) { o.x = 1; } \
             for (let i = 0; i < 4; i++) put({ ['k' + i]: 0, x: 0 }); \
             for (let i = 0; i < 8; i++) put({ ['l' + i]: 0 });",
        ),
        TestAction::inspect_context(|context| {
            let put = context
                .eval(Source::from_bytes("put"))
                .expect("put is there")
                .as_object()
                .expect("put is a function");
            let code = put
                .downcast_ref::<crate::builtins::function::OrdinaryFunction>()
                .expect("put is an ordinary function")
                .code
                .clone();
            let ic = code.ic.iter().find(|ic| ic.name == "x").expect("a cache");
            assert!(!ic.megamorphic.get(), "{ic}");
            let entries = ic.entries.borrow();
            assert_eq!(
                entries
                    .iter()
                    .filter(|entry| matches!(entry.holder, Holder::Object))
                    .count(),
                4,
                "{ic}"
            );
        }),
    ]);
}

/// The site has an entry for an addition above a writable property of a prototype.
#[test]
fn an_addition_above_a_writable_property_is_cached() {
    run_test_actions([
        TestAction::run(
            "const D = { x: 0 }; function put(o) { o.x = 1; } \
             put({ __proto__: D }); put({ __proto__: D });",
        ),
        TestAction::inspect_context(|context| {
            let put = context
                .eval(Source::from_bytes("put"))
                .expect("put is there")
                .as_object()
                .expect("put is a function");
            let code = put
                .downcast_ref::<crate::builtins::function::OrdinaryFunction>()
                .expect("put is an ordinary function")
                .code
                .clone();
            let ic = code.ic.iter().find(|ic| ic.name == "x").expect("a cache");
            assert!(
                ic.entries
                    .borrow()
                    .iter()
                    .any(|entry| matches!(entry.holder, Holder::Addition(_))),
                "{ic}"
            );
        }),
    ]);
}

/// The site has an entry for the addition, and keeps it for the next object.
#[test]
fn an_addition_is_cached() {
    run_test_actions([
        TestAction::run("function put(o) { o.x = 1; } put({}); put({});"),
        TestAction::inspect_context(|context| {
            let put = context
                .eval(Source::from_bytes("put"))
                .expect("put is there")
                .as_object()
                .expect("put is a function");
            let code = put
                .downcast_ref::<crate::builtins::function::OrdinaryFunction>()
                .expect("put is an ordinary function")
                .code
                .clone();
            let ic = code.ic.iter().find(|ic| ic.name == "x").expect("a cache");
            assert_eq!(ic.entries.borrow().len(), 1, "{ic}");
            assert!(!ic.megamorphic.get(), "{ic}");
        }),
    ]);
}
