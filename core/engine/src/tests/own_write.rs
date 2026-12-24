//! A write to an own, writable data property takes a short way (topic `own-write`, see `PRECK.md`). These are
//! the writes that must not take it, and what must be the same after it.

use crate::{Context, Source};

/// Runs each script in a context of its own. Each has to end with `true`. Names all that do not.
pub(super) fn all_true(scripts: &[&str]) {
    let wrong: Vec<_> = scripts
        .iter()
        .filter_map(|script| {
            let end = std::panic::catch_unwind(|| {
                match Context::default().eval(Source::from_bytes(script)) {
                    Ok(value) if value.as_boolean() == Some(true) => None,
                    Ok(value) => Some(value.display().to_string()),
                    Err(error) => Some(error.to_string()),
                }
            });
            end.unwrap_or_else(|_| Some("a panic".into()))
                .map(|end| format!("{script}\n    ended with {end}"))
        })
        .collect();
    assert!(wrong.is_empty(), "WRONG:\n{}", wrong.join("\n"));
}

#[test]
fn a_written_property_keeps_its_attributes_and_its_place() {
    all_true(&[
        "const o = { a: 1, b: 2, c: 3 }; o['b'] = 5; Object.keys(o).join() === 'a,b,c' && o.b === 5 && o.a === 1 && o.c === 3",
        "const o = Object.defineProperty({}, 'a', { value: 1, writable: true }); o['a'] = 2; const d = Object.getOwnPropertyDescriptor(o, 'a'); d.value === 2 && d.writable && !d.enumerable && !d.configurable",
        "const s = Symbol(), o = { [s]: 1 }; o[s] = 2; o[s] === 2 && Object.getOwnPropertySymbols(o).length === 1",
        "function f() {} f.x = 1; f.x = 2; f.prototype = null; f.x === 2 && f.prototype === null",
        "var g = 1; g = 2; globalThis.g = globalThis.g + 1; g === 3",
        // An accessor before it takes two places.
        "const o = { get a() { return 1; }, set a(v) {}, b: 2, c: 3 }; o['b'] = 4; o.b === 4 && o.c === 3 && o.a === 1",
        // The same place in the code again: the inline cache has the place of the property from the first write.
        "const o = { a: 1, b: 2, c: 3 }; for (let i = 10; i < 14; i++) o.b = i; o.a === 1 && o.b === 13 && o.c === 3",
        "const o = { get a() { return 1; }, b: 2, c: 3 }; for (let i = 10; i < 14; i++) o.c = i; o.a === 1 && o.b === 2 && o.c === 13",
        // The value can be the object itself.
        "const o = { a: 1 }; o['a'] = o; o.a.a === o",
        "Reflect.set({ a: 1 }, 'a', 2) === true",
    ]);
}

#[test]
fn a_property_that_is_not_writable_stays() {
    all_true(&[
        "const o = Object.freeze({ a: 1 }); o['a'] = 2; o.a === 1 && !Reflect.set(o, 'a', 3)",
        "'use strict'; const o = Object.freeze({ a: 1 }); let e; try { o['a'] = 2; } catch (x) { e = x; } e instanceof TypeError && o.a === 1",
        "'use strict'; const o = Object.freeze({ a: 1 }); let e; try { o.a = 2; } catch (x) { e = x; } e instanceof TypeError && o.a === 1",
        "function f() {} f.name = 'g'; f.length = 5; f.name === 'f' && f.length === 0",
        "NaN = 1; undefined = 2; Number.isNaN(NaN) && undefined === void 0",
        // The same place in the code, before and after the object is frozen.
        "const o = { a: 0 }; for (let i = 1; i < 5; i++) { o.a = i; if (i === 2) Object.freeze(o); } o.a === 2",
        "const o = { a: 0 }; for (let i = 1; i < 5; i++) { o['a'] = i; if (i === 2) Object.freeze(o); } o.a === 2",
        // Without new properties, but the old one can be written.
        "const o = Object.preventExtensions({ a: 1 }); o['a'] = 2; o['b'] = 3; o.a === 2 && !('b' in o)",
    ]);
}

#[test]
fn setters_run() {
    all_true(&[
        "let n = 0; const o = { set a(v) { n += v; } }; o['a'] = 2; o['a'] = 3; n === 5 && o.a === undefined",
        "const o = { get a() { return 1; } }; o['a'] = 2; o.a === 1 && !Reflect.set(o, 'a', 3)",
        "let n = 0; class A { set a(v) { n += v; } } const o = new A(); o['a'] = 2; n === 2 && !Object.hasOwn(o, 'a')",
        "let n = 0; const o = { a: 0 }; for (let i = 1; i < 5; i++) { o['a'] = i; if (i === 2) Object.defineProperty(o, 'a', { set(v) { n += v; } }); } n === 7",
    ]);
}

#[test]
fn another_receiver_gets_the_property() {
    all_true(&[
        "const p = { a: 1 }, o = Object.create(p); o['a'] = 2; p.a === 1 && o.a === 2 && Object.hasOwn(o, 'a')",
        "const t = { a: 1 }, r = {}; Reflect.set(t, 'a', 2, r) && t.a === 1 && r.a === 2",
        "const t = { a: 1 }; !Reflect.set(t, 'a', 2, 5) && t.a === 1",
        "const t = { a: 1 }, r = Object.freeze({ a: 0 }); !Reflect.set(t, 'a', 2, r) && t.a === 1 && r.a === 0",
        "class A {} A.prototype.x = 1; class B extends A { set(v) { super.x = v; } } const b = new B(); b.set(2); A.prototype.x === 1 && b.x === 2",
        // A cached write to the own property, then to one that only the prototype has.
        "const p = { a: 1 }, one = { a: 1 }, two = Object.create(p); for (const o of [one, one, two, two]) o.a = 7; p.a === 1 && one.a === 7 && two.a === 7",
    ]);
}

/// `super.x = v` starts at the prototype of the home object. When `this` is a prototype of that object, the
/// write ends at `this`, and the inline cache must not take the slot for one of the object where it started.
#[test]
fn a_write_from_an_object_below_is_not_cached_for_that_object() {
    all_true(&[
        "const parent = { x: 1 }, child = Object.create(parent); child.y = 'y'; const home = { __proto__: child, set(v) { super.x = v; } }; for (let i = 10; i < 14; i++) home.set.call(parent, i); parent.x === 13 && child.y === 'y' && !Object.hasOwn(child, 'x')",
        // The object where it started has no property at all.
        "const parent = { x: 1 }, child = Object.create(parent); const home = { __proto__: child, set(v) { super.x = v; } }; for (let i = 10; i < 14; i++) home.set.call(parent, i); parent.x === 13 && Object.keys(child).length === 0",
        // Over two levels.
        "const parent = { x: 1 }, mid = Object.create(parent), child = Object.create(mid); mid.z = 'z'; child.y = 'y'; const home = { __proto__: child, set(v) { super.x = v; } }; for (let i = 10; i < 14; i++) home.set.call(parent, i); parent.x === 13 && mid.z === 'z' && child.y === 'y'",
        // Over two levels with an empty object in between, to objects that are not ordinary.
        "const parent = []; parent.x = 1; const mid = Object.create(parent), child = Object.create(mid); const home = { __proto__: child, set(v) { super.x = v; } }; for (let i = 10; i < 14; i++) home.set.call(parent, i); parent.x === 13 && Object.keys(mid).length === 0",
        "const parent = (function (a) { return arguments; })(1); parent.x = 1; const mid = Object.create(parent), child = Object.create(mid); const home = { __proto__: child, set(v) { super.x = v; } }; for (let i = 10; i < 14; i++) home.set.call(parent, i); parent.x === 13 && Object.keys(mid).length === 0",
        // A new property of an object without a prototype, reached through such a `[[Set]]`.
        "const parent = (function (a) { return arguments; })(1); Object.setPrototypeOf(parent, null); const mid = Object.create(parent), child = Object.create(mid); const home = { __proto__: child, set(v) { super.x = v; } }; let ok = true; for (let i = 10; i < 14; i++) { delete parent.x; home.set.call(parent, i); ok = ok && parent.x === i; } ok && Object.keys(mid).length === 0",
    ]);
}

/// A program around the engine may look at an object while it sets a property that has a setter.
#[test]
fn a_setter_runs_while_the_object_is_borrowed() {
    let context = &mut Context::default();
    let object = context
        .eval(Source::from_bytes("var n = 0; ({ set a(v) { n += v; } })"))
        .expect("the script is right")
        .as_object()
        .expect("it ends with an object");
    let borrowed = object.borrow();
    object
        .set(crate::js_string!("a"), 2, true, context)
        .expect("the setter runs");
    drop(borrowed);
    let n = context
        .eval(Source::from_bytes("n"))
        .expect("the script is right");
    assert_eq!(n.as_number(), Some(2.0));
}

#[test]
fn objects_with_their_own_way_keep_it() {
    all_true(&[
        "const a = [1, 2, 3]; a['length'] = 1; a.length === 1 && a[1] === undefined && a.join() === '1'",
        "const a = [1, 2, 3]; for (let i = 3; i > 0; i--) { a.length = i; } a[1] = 9; a.length === 2 && a.join() === '1,9'",
        "const a = [1]; let e; try { a['length'] = -1; } catch (x) { e = x; } e instanceof RangeError && a.length === 1",
        "const a = [1]; a['x'] = 1; a['x'] = 2; a.x === 2 && a.length === 1",
        "function f(a) { arguments[0] = 5; arguments['x'] = 1; arguments['x'] = 2; return a + arguments.x; } f(1) === 7",
        "const s = new String('abc'); s['length'] = 9; s['x'] = 1; s['x'] = 2; s.length === 3 && s.x === 2",
        "const t = new Uint8Array(2); t['0'] = 257; t['-0'] = 5; t['x'] = 1; t['x'] = 2; t[0] === 1 && t['-0'] === undefined && t.x === 2",
        "const log = []; const t = { a: 1 }; const p = new Proxy(t, { set(t, k, v, r) { log.push(k); return Reflect.set(t, k, v); }, defineProperty() { log.push('d'); return true; } }); p['a'] = 2; t.a === 2 && log.join() === 'a'",
        "const log = []; const t = { a: 1 }; const p = new Proxy(t, { defineProperty(t, k, d) { log.push(k + Object.keys(d)); return Reflect.defineProperty(t, k, d); } }); p['a'] = 2; t.a === 2 && log.join() === 'avalue'",
        "const o = { 1: 'a' }; o[1] = 'b'; o['1'] = 'c'; o[1] === 'c' && Object.keys(o).length === 1",
    ]);
}
