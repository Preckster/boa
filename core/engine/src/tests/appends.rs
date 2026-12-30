//! `array[i] = v` right after the last element takes a short way (topic `appends`, see `PRECK.md`). No script may see
//! a difference: these are the writes that must not take it, and what must be the same after those that do.

use super::own_write::all_true;
use crate::{
    Context, JsValue, Source, builtins::OrdinaryObject, js_string, property::Attribute,
    vm::APPENDS_AT_ONCE,
};

/// How many of the writes of a script took the short way. The script has to end with `true`.
fn appends(script: &str) -> usize {
    let before = APPENDS_AT_ONCE.get();
    let end = Context::default()
        .eval(Source::from_bytes(script))
        .expect("the script runs");
    assert_eq!(end.as_boolean(), Some(true), "{script}");
    APPENDS_AT_ONCE.get() - before
}

#[test]
fn appends_to_a_plain_array_are_short() {
    // Whole numbers, then fractions, then anything: the elements change their kind on the way.
    assert_eq!(
        appends(
            "const a = []; for (let i = 0; i < 9; i++) a[i] = i < 3 ? i : i < 6 ? i + 0.5 : 'x' + i; \
             a.length === 9 && a.join() === '0,1,2,3.5,4.5,5.5,x6,x7,x8' && Object.keys(a).length === 9"
        ),
        9
    );
    // The length is there first: the elements fill it and do not change it.
    assert_eq!(
        appends(
            "const a = new Array(4); for (let i = 0; i < 4; i++) a[i] = i; a.length === 4 && a.join() === '0,1,2,3'"
        ),
        4
    );
    // An element below the length leaves the length as it is, also one that is not the last.
    assert_eq!(
        appends("const a = new Array(4); a[0] = 0; a[1] = 1; a.length === 4"),
        2
    );
    // A key that is a text is the same index, but it takes the full write.
    assert_eq!(
        appends("const a = []; a['0'] = 1; a[1] = 2; a.length === 2 && a.join() === '1,2'"),
        1
    );
    // The new element is like any other one.
    assert_eq!(
        appends(
            "const a = []; a[0] = 1; const d = Object.getOwnPropertyDescriptor(a, 0); \
             d.value === 1 && d.writable && d.enumerable && d.configurable"
        ),
        1
    );
    // A shorter list takes elements at its new end.
    assert_eq!(
        appends(
            "const a = [1, 2, 3, 4]; const seen = []; for (let i = 0; i < a.length && i < 8; i++) { seen.push(a[i]); if (i === 1) { a.length = 1; a[1] = 9; } } \
             seen.join() === '1,2' && a.join() === '1,9' && a.length === 2"
        ),
        1
    );
}

#[test]
fn appends_that_something_else_answers_are_not_short() {
    for script in [
        // A setter or a property that is not writable, on either prototype.
        "let got; Object.defineProperty(Array.prototype, 1, { set(v) { got = v; }, configurable: true }); const a = [0]; a[1] = 5; got === 5 && a.length === 1 && !Object.hasOwn(a, 1)",
        "let got; Object.defineProperty(Object.prototype, 0, { set(v) { got = this; }, configurable: true }); const a = []; a[0] = 5; got === a && a.length === 0",
        "Object.defineProperty(Object.prototype, 0, { value: 7, writable: false, configurable: true }); const a = []; a[0] = 5; a.length === 0 && a[0] === 7",
        "'use strict'; Object.defineProperty(Array.prototype, 0, { get() { return 7; }, configurable: true }); const a = []; let e = false; try { a[0] = 5; } catch (x) { e = x instanceof TypeError; } e && a.length === 0",
        // The prototype is another one.
        "let got; const a = Object.setPrototypeOf([], { set 0(v) { got = v; } }); a[0] = 5; got === 5 && a.length === 0",
        "const seen = []; const a = Object.setPrototypeOf([], new Proxy({}, { set(t, k, v) { seen.push(k + v); return true; } })); a[0] = 5; seen.join() === '05' && a.length === 0",
        // A text, not a list: an append to a list would come to this trap as well.
        "let seen = ''; Object.setPrototypeOf(Array.prototype, new Proxy({}, { set(t, k, v) { seen += k + v; return true; } })); const a = []; a[0] = 5; seen === '05' && a.length === 0",
        // A setter further up than the short way looks.
        "let got; const far = { set 0(v) { got = v; } }; Object.setPrototypeOf(Array.prototype, Object.create(Object.create(Object.create(far)))); const a = []; a[0] = 5; got === 5 && a.length === 0",
        // A typed array on the way up takes no index beyond its end.
        "const a = Object.setPrototypeOf([], new Uint8Array(0)); a[0] = 5; a.length === 0 && a[0] === undefined",
        // The array takes no more elements, or no longer ones.
        "const a = Object.preventExtensions([]); a[0] = 5; a.length === 0 && !(0 in a)",
        "const a = Object.freeze([]); a[0] = 5; a.length === 0",
        "const a = Object.defineProperty([], 'length', { writable: false }); a[0] = 5; a.length === 0 && !(0 in a)",
        // Not right after the last element.
        "const a = [1]; a[3] = 5; a.length === 4 && !(1 in a) && a[3] === 5",
        "const a = [1, 2, 3]; delete a[1]; a[1] = 9; a.join() === '1,9,3' && a.length === 3",
        // No array.
        "const o = {}; o[0] = 5; o[0] === 5 && o.length === undefined",
        "const t = new Uint8Array(1); t[1] = 5; t.length === 1 && t[1] === undefined",
        // With a receiver of its own the write goes there.
        "const home = [1]; const to = []; const o = { __proto__: home, f() { super[1] = 5; } }; o.f.call(to); home.length === 1 && to[1] === 5",
    ] {
        assert_eq!(appends(script), 0, "{script}");
    }
}

/// The shape does not say that an object is an array. No script gets such an object, but code of the engine can.
#[test]
fn an_object_with_the_shape_of_an_array_that_is_none_takes_no_short_way() {
    let mut context = Context::default();
    let object = context
        .intrinsics()
        .templates()
        .array()
        .create(OrdinaryObject, vec![JsValue::new(0)]);
    context
        .register_global_property(js_string!("o"), object, Attribute::all())
        .expect("a new name");
    let before = APPENDS_AT_ONCE.get();
    let end = context
        .eval(Source::from_bytes("o[0] = 5; o[0] === 5 && o.length === 0"))
        .expect("the script runs");
    assert_eq!(end.as_boolean(), Some(true));
    assert_eq!(APPENDS_AT_ONCE.get(), before);
}

#[test]
fn what_an_append_leaves_is_what_the_full_write_leaves() {
    all_true(&[
        // A prototype gets the index, loses it, and the writes follow.
        "const seen = []; let got = 0; for (let i = 0; i < 4; i++) { if (i === 1) Object.defineProperty(Array.prototype, 0, { set(v) { got += v; }, configurable: true }); if (i === 3) delete Array.prototype[0]; const a = []; a[0] = i; seen.push(a.length); } seen.join() === '1,0,0,1' && got === 3",
        // An array that is a prototype shows its new element.
        "const p = []; const o = Object.create(p); const before = o[0]; p[0] = 5; before === undefined && o[0] === 5",
        // An array of another realm's shape, and a subclass.
        "class L extends Array {} const a = new L(); a[0] = 1; a[1] = 2; a.length === 2 && a instanceof L",
        // A list that shrinks while it is read.
        "const a = [0, 1, 2, 3, 4, 5]; const seen = []; for (let i = 0; i < a.length; i++) { seen.push(a[i]); a.length -= 2; a[a.length] = 9; } seen.join() === '0,1,2' && a.join() === '0,1,9' && a.length === 3",
        // A list that grows while it is read.
        "const a = [0]; for (let i = 0; i < a.length && i < 5; i++) a[a.length] = a[i] + 1; a.join() === '0,1,2,3,4,5'",
    ]);
}
