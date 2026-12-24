//! A new property of a literal or a class, `CreateDataProperty`, `push` and `unshift` take a short way (topic
//! `plain-define`, see `PRECK.md`). These are the cases that must not take it, and what must be the same after it.
//! V8 gives the same answers.

use super::own_write::all_true;

#[test]
fn literals_and_classes() {
    all_true(&[
        "const o = { b: 1, a: 2 }; const d = Object.getOwnPropertyDescriptor(o, 'a'); Object.keys(o).join() === 'b,a' && d.value === 2 && d.writable && d.enumerable && d.configurable",
        "const o = { a: 1, b: 2, a: 3 }; Object.keys(o).join() === 'a,b' && o.a === 3",
        "const o = { get a() { return 1; }, a: 2 }; const d = Object.getOwnPropertyDescriptor(o, 'a'); d.value === 2 && d.get === undefined",
        "const o = { a: 2, get a() { return 1; } }; o.a === 1",
        "const k = 'x', s = Symbol(); const o = { [k]: 1, [s]: 2, [3]: 4, 1: 5, ['x']: 6 }; o.x === 6 && o[s] === 2 && Object.keys(o).join() === '1,3,x'",
        // A setter of a prototype has no say, unlike with a write.
        "let n = 0; const p = { set a(v) { n++; }, set 1(v) { n++; } }; const o = { __proto__: p, a: 1, 1: 2, ['a' + 'b']: 3 }; n === 0 && o.a === 1 && o[1] === 2",
        "let n = 0; class A { set a(v) { n++; } } class B extends A { a = 1; ['b'] = 2; } const b = new B(); n === 0 && b.a === 1 && b.b === 2",
        "let ok = true; for (let i = 0; i < 6; i++) { const o = { x: i, ['y' + i]: i }; ok = ok && o.x === i && o['y' + i] === i; } ok",
    ]);
}

#[test]
fn an_object_can_refuse_a_new_property() {
    all_true(&[
        "class A { constructor(o) { return o; } } class B extends A { a = 1; } const o = Object.preventExtensions({}); let e; try { new B(o); } catch (x) { e = x; } e instanceof TypeError && !('a' in o)",
        "class A { constructor(o) { return o; } } class B extends A { ['a' + 1] = 1; } const o = Object.freeze({}); let e; try { new B(o); } catch (x) { e = x; } e instanceof TypeError && !('a1' in o)",
        "class A { constructor(o) { return o; } } class B extends A { a = 1; } const o = Object.defineProperty({}, 'a', { value: 5 }); let e; try { new B(o); } catch (x) { e = x; } e instanceof TypeError && o.a === 5",
        "class A { constructor(o) { return o; } } class B extends A { a = 1; } const log = []; new B(new Proxy({}, { defineProperty(t, k, d) { log.push(k, Object.keys(d).join()); return true; } })); log.join() === 'a,value,writable,enumerable,configurable'",
        "class A { constructor(o) { return o; } } class B extends A { 5 = 1; } const t = new Uint8Array(2); let e; try { new B(t); } catch (x) { e = x; } e instanceof TypeError && !(5 in t)",
        "class A { constructor(o) { return o; } } class B extends A { 5 = 1; } const a = [1]; new B(a); a.length === 6 && a[5] === 1 && !(1 in a)",
        "class A { constructor(o) { return o; } } class B extends A { 5 = 1; } const a = Object.defineProperty([1], 'length', { writable: false }); let e; try { new B(a); } catch (x) { e = x; } e instanceof TypeError && a.length === 1 && !(5 in a)",
        "class A { constructor(o) { return o; } } class B extends A { 1 = 'z'; } const s = new String('ab'); let e; try { new B(s); } catch (x) { e = x; } e instanceof TypeError && s[1] === 'b'",
    ]);
}

#[test]
fn what_built_in_functions_create() {
    all_true(&[
        "Object.keys(Object.fromEntries([['b', 1], ['a', 2], ['b', 3], [1, 4]])).join() === '1,b,a'",
        "const a = [3, 1, 2].map(x => x * 2); a.length === 3 && a.join() === '6,2,4'",
        "const a = [1, , 3].map(x => x); a.length === 3 && !(1 in a)",
        "const a = [1, 2, 3, 4].filter(x => x % 2); a.length === 2 && a.join() === '1,3'",
        "let n = 0; Object.defineProperty(Array.prototype, 0, { set(v) { n++; }, configurable: true }); const a = [1].map(x => x + 1); delete Array.prototype[0]; n === 0 && a[0] === 2",
        // The result is made by the species, which can refuse elements.
        "class S extends Array { static get [Symbol.species]() { return function () { return Object.preventExtensions([]); }; } } const s = S.from([1]); let e; try { s.map(x => x); } catch (x) { e = x; } e instanceof TypeError",
        "const o = JSON.parse('{\"a\":1,\"b\":[1,2],\"a\":3}', (k, v) => v); Object.keys(o).join() === 'a,b' && o.a === 3 && o.b.length === 2",
        "const m = /(b)(?<c>c)/.exec('abc'); m.index === 1 && m.length === 3 && m.groups.c === 'c' && Object.keys(m).join() === '0,1,2,index,input,groups'",
    ]);
}

#[test]
fn elements_are_written_in_place() {
    all_true(&[
        "const a = [1, 2, 3]; Reflect.set(a, 1, 9) && a.join() === '1,9,3' && a.length === 3",
        "const a = [1, 2]; Reflect.set(a, 0, 1.5); Reflect.set(a, 1, 'x'); a[0] === 1.5 && a[1] === 'x'",
        "const a = Object.preventExtensions([1, 2]); a[0] = 5; Reflect.set(a, 1, 6) && a.join() === '5,6'",
        "const a = Object.freeze([1, 2]); !Reflect.set(a, 0, 5) && a[0] === 1",
        "const a = Object.seal([1, 2]); Reflect.set(a, 0, 5) && a[0] === 5 && !Object.getOwnPropertyDescriptor(a, 0).configurable",
        "const a = [1, 2], r = {}; Reflect.set(a, 0, 5, r) && a[0] === 1 && r[0] === 5",
        "const a = [1, 2]; Object.defineProperty(a, 0, { writable: false }); !Reflect.set(a, 0, 5) && a[0] === 1",
        "let n = 0; const a = [1, 2]; Object.defineProperty(a, 0, { set(v) { n = v; } }); Reflect.set(a, 0, 5) && n === 5",
        "const a = [3, 1, 2]; a.reverse(); a.join() === '2,1,3' && a.length === 3",
    ]);
}

#[test]
fn push_and_unshift() {
    all_true(&[
        "const a = []; let ok = true; for (let i = 0; i < 9; i++) ok = ok && a.push(i) === i + 1; ok && a.length === 9 && a.join() === '0,1,2,3,4,5,6,7,8'",
        "const a = [3]; a.unshift(1, 2) === 3 && a.length === 3 && a.join() === '1,2,3'",
        "const a = []; a.unshift(1, 2, 3) === 3 && a.join() === '1,2,3'",
        "const a = [1, 2]; a.unshift(0.5); a.push('x', a); a.unshift(null); a.length === 6 && a[0] === null && a[1] === 0.5 && a[2] === 1 && a[3] === 2 && a[4] === 'x' && a[5] === a",
        "const a = [1.5, 2.5]; a.unshift(1); a.unshift({}); a.length === 4 && typeof a[0] === 'object' && a[1] === 1 && a[2] === 1.5 && a[3] === 2.5",
        "const a = [1]; a.push(-0); a.unshift(-0); Object.is(a[0], -0) && Object.is(a[2], -0) && a[1] === 1",
        // Holes, inside and at the end.
        "const a = [1, , 3]; a.unshift(0); a.length === 4 && !(2 in a) && a[3] === 3 && Object.keys(a).join() === '0,1,3'",
        "const a = new Array(3); a.push(1); a.length === 4 && Object.keys(a).join() === '3'",
        "const a = new Array(3); a.unshift(1); a.length === 4 && Object.keys(a).join() === '0'",
        "const a = [1, 2]; a.length = 4; a.unshift(0); a.length === 5 && Object.keys(a).join() === '0,1,2'",
        "const a = [1, 2]; a.length = 4; a.push(5); a.length === 5 && a[4] === 5 && !(2 in a)",
        // Nothing given.
        "const a = [1]; a.push() === 1 && a.unshift() === 1 && a.length === 1",
        "const a = Object.freeze([1]); let n = 0; try { a.push(); } catch (e) { n += e instanceof TypeError; } try { a.unshift(); } catch (e) { n += e instanceof TypeError; } n === 2",
        // An array with other properties, and one of a class.
        "const a = [1]; a.x = 1; delete a.x; a.y = 2; a.push(2); a.unshift(0); a.join() === '0,1,2' && a.length === 3 && a.y === 2",
        "class L extends Array {} const l = new L(); l.push(1, 2); l.unshift(0); l.length === 3 && l.join() === '0,1,2' && l instanceof L",
        // Other objects.
        "const o = { length: 1, 0: 'a' }; Array.prototype.push.call(o, 'b') === 2 && Array.prototype.unshift.call(o, 'c') === 3 && o[0] === 'c' && o[2] === 'b' && o.length === 3",
    ]);
}

#[test]
fn push_and_unshift_are_refused() {
    all_true(&[
        "const a = Object.preventExtensions([1]); let n = 0; try { a.push(2); } catch (e) { n += e instanceof TypeError; } try { a.unshift(2); } catch (e) { n += e instanceof TypeError; } n === 2 && a.length === 1 && a[0] === 1",
        "const a = Object.defineProperty([1], 'length', { writable: false }); let n = 0; try { a.push(2); } catch (e) { n += e instanceof TypeError; } try { a.unshift(2); } catch (e) { n += e instanceof TypeError; } n === 2 && a.length === 1 && a[0] === 1 && !(1 in a)",
        "const a = [1, 2]; Object.defineProperty(a, 0, { writable: false }); let e; try { a.unshift(0); } catch (x) { e = x; } e instanceof TypeError && a[0] === 1",
        // A setter on a prototype gets the value.
        "let n = 0; Object.defineProperty(Array.prototype, 1, { set(v) { n += v; }, configurable: true }); const a = [1]; a.push(5); delete Array.prototype[1]; n === 5 && a.length === 2 && !Object.hasOwn(a, 1)",
        "let n = 0; Object.defineProperty(Array.prototype, 2, { set(v) { n += v; }, configurable: true }); const a = [7]; a.unshift(5, 6); delete Array.prototype[2]; n === 7 && a.length === 3 && a[0] === 5 && a[1] === 6 && !Object.hasOwn(a, 2)",
        "const a = [1]; Object.setPrototypeOf(a, new Proxy(Array.prototype, { set(t, k, v, r) { return Reflect.defineProperty(r, k, { value: v + 1, writable: true, configurable: true, enumerable: true }); } })); a.push(5); a[1] === 6 && a.length === 2",
        // The largest length.
        "const a = []; a.length = 4294967295; let e; try { a.push(1); } catch (x) { e = x; } e instanceof RangeError && a.length === 4294967295 && a['4294967295'] === 1",
    ]);
}
