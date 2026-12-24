//! A write that adds a property takes a short way (topic `plain-add`, see `PRECK.md`). These are the writes that
//! must not take it, and what must be the same after it. V8 gives the same answers.

use super::own_write::all_true;

#[test]
fn a_new_property_is_an_ordinary_one() {
    all_true(&[
        "const o = {}; o.b = 1; o['a'] = 2; const d = Object.getOwnPropertyDescriptor(o, 'a'); Object.keys(o).join() === 'b,a' && d.value === 2 && d.writable && d.enumerable && d.configurable",
        "const s = Symbol(), o = {}; o[s] = 1; o[s] === 1 && Object.getOwnPropertySymbols(o).length === 1",
        "const o = { get a() { return 1; }, set a(v) {} }; o.b = 2; o.c = 3; o.a === 1 && o.b === 2 && o.c === 3",
        "function f() {} f.x = 1; f.x === 1 && Object.keys(f).join() === 'x'",
        "const o = Object.create(null); o.x = 1; o.toString = 2; o.x === 1 && o.toString === 2",
        "const o = {}; o.o = o; o.o.o === o",
        // Deleted and added again: at the end.
        "const o = { a: 1, b: 2 }; delete o.a; o.a = 3; Object.keys(o).join() === 'b,a' && o.a === 3 && o.b === 2",
        // More properties than a shared shape has.
        "const o = {}; for (let i = 0; i < 3000; i++) o['p' + i] = i; let ok = Object.keys(o).length === 3000; for (let i = 0; i < 3000; i++) ok = ok && o['p' + i] === i; ok",
        // The same place in the code for objects of one shape and of many.
        "function P(x) { this.x = x; this.y = x + 1; } let ok = true; for (let i = 0; i < 6; i++) { const p = new P(i); ok = ok && p.x === i && p.y === i + 1 && Object.keys(p).join() === 'x,y'; } ok",
        "function f(o, v) { o.n = v; } const all = [{}, { a: 1 }, { b: 1 }, { c: 1 }, { d: 1 }, { e: 1 }]; let ok = true; for (let r = 0; r < 3; r++) for (const o of all) { f(o, r); ok = ok && o.n === r; } ok",
        "Reflect.set({}, 'a', 1) === true",
        // The letters of a string are not in its property map.
        "const s = new String('ab'); s[1] = 'z'; s[5] = 'q'; s.x = 1; s[1] === 'b' && s[5] === 'q' && s.x === 1 && !Reflect.set(s, 0, 'z') && Object.getOwnPropertyNames(s).join() === '0,1,5,length,x'",
        // `String.prototype` is a string object too and is refused as a prototype. Without it, only the look at the
        // object itself keeps the letters.
        "const s = Object.setPrototypeOf(new String('ab'), null); s[5] = 'q'; s[1] === 'b' && s[5] === 'q' && !Reflect.set(s, 0, 'z') && s[0] === 'a'",
        "const o = {}; Reflect.set(o, 'a', 1, o) && Object.hasOwn(o, 'a')",
    ]);
}

#[test]
fn an_object_that_takes_no_new_properties_gets_none() {
    all_true(&[
        "const o = Object.preventExtensions({}); o.a = 1; o['b'] = 1; o[0] = 1; Object.keys(o).length === 0 && !Reflect.set(o, 'a', 1)",
        "'use strict'; const o = Object.freeze({}); let n = 0; try { o.a = 1; } catch (e) { n += e instanceof TypeError; } try { o['a'] = 1; } catch (e) { n += e instanceof TypeError; } n === 2",
        "const a = Object.preventExtensions([1]); a[1] = 2; a.x = 3; a.length === 1 && !('x' in a)",
        // The same place in the code, before and after.
        "const o = {}; for (let i = 0; i < 6; i++) { o['a' + i] = i; if (i === 2) Object.preventExtensions(o); } Object.keys(o).join() === 'a0,a1,a2'",
    ]);
}

#[test]
fn what_is_on_the_prototypes_decides() {
    all_true(&[
        "let n = 0; class A { set a(v) { n += v; } } class B extends A {} const o = new B(); o.a = 2; o['a'] = 3; n === 5 && !Object.hasOwn(o, 'a')",
        "const o = Object.create({ get a() { return 1; } }); o.a = 2; o.a === 1 && !Object.hasOwn(o, 'a') && !Reflect.set(o, 'a', 2)",
        "const o = Object.create(Object.freeze({ a: 1 })); o.a = 2; o.a === 1 && !Object.hasOwn(o, 'a')",
        "const p = { a: 1 }, o = Object.create(p); o.a = 2; p.a === 1 && o.a === 2 && Object.hasOwn(o, 'a')",
        "let n = 0; const p = { set 1(v) { n += v; } }, o = Object.create(p); o[1] = 4; n === 4 && !Object.hasOwn(o, 1)",
        "let n = 0; Object.defineProperty(Array.prototype, 2, { set(v) { n += v; }, configurable: true }); const a = [1, 2]; a[2] = 5; delete Array.prototype[2]; n === 5 && a.length === 2",
        // A prototype that comes later.
        "let n = 0; function f(o) { o.a = 1; } f({}); f({}); f(Object.create({ set a(v) { n++; } })); n === 1",
        "const log = []; const o = Object.create(new Proxy({}, { set(t, k, v, r) { log.push(k, r === o); return true; } })); o.a = 1; o[0] = 1; log.join() === 'a,true,0,true' && Object.keys(o).length === 0",
        "const log = []; const o = Object.create(new Proxy({}, { getPrototypeOf() { log.push('g'); return null; } })); o.a = 1; log.length === 0 && o.a === 1",
        "const o = Object.create(new Uint8Array(2)); o[5] = 1; o.x = 1; !Object.hasOwn(o, 5) && Object.hasOwn(o, 'x')",
        "const o = Object.create(new String('ab')); o[1] = 'z'; o[2] = 'c'; o.length = 9; o[1] === 'b' && o[2] === 'c' && o.length === 2",
        "const o = Object.create([1, 2]); o[1] = 5; o[7] = 6; o.length === 2 && o[1] === 5 && o[7] === 6 && Object.keys(o).join() === '1,7'",
    ]);
}

#[test]
fn another_receiver_does_not_take_the_short_way() {
    all_true(&[
        "const t = {}, r = {}; Reflect.set(t, 'a', 2, r) && !('a' in t) && r.a === 2",
        "const t = {}; !Reflect.set(t, 'a', 2, 5) && !('a' in t)",
        "class A {} class B extends A { set(v) { super.x = v; } } const b = new B(); b.set(2); b.set(3); b.x === 3 && !('x' in A.prototype)",
        "const log = []; const p = new Proxy({}, { defineProperty(t, k, d) { log.push(k + Object.keys(d)); return Reflect.defineProperty(t, k, d); } }); p.a = 2; p.a === 2 && log.join() === 'avalue,writable,enumerable,configurable'",
        // The write starts at an object below and ends here; no cache may keep the place.
        "const parent = {}, child = Object.create(parent); const home = { __proto__: child, set(v) { super.x = v; } }; let ok = true; for (let i = 0; i < 4; i++) { delete parent.x; home.set.call(parent, i); ok = ok && parent.x === i; } ok && Object.keys(child).length === 0",
    ]);
}

#[test]
fn arrays_grow() {
    all_true(&[
        "const a = []; for (let i = 0; i < 10; i++) a[i] = i; a.length === 10 && a.join() === '0,1,2,3,4,5,6,7,8,9'",
        "const a = []; a[0] = 1; a[1] = 1.5; a[2] = 'x'; a[3] = a; a.length === 4 && a[0] === 1 && a[1] === 1.5 && a[2] === 'x' && a[3] === a",
        // Holes.
        "const a = [1]; a[3] = 2; a.length === 4 && !(1 in a) && !(2 in a) && Object.keys(a).join() === '0,3'",
        "const a = new Array(5); a[1] = 1; a[0] = 0; a.length === 5 && Object.keys(a).join() === '0,1' && !(2 in a)",
        "const a = new Array(5); for (let i = 0; i < 7; i++) a[i] = i; a.length === 7 && a.join() === '0,1,2,3,4,5,6'",
        "const a = [1, 2, 3]; delete a[1]; a[1] = 9; a.length === 3 && a.join() === '1,9,3'",
        "const a = [1, 2, 3]; delete a[2]; a[2] = 9; a.length === 3 && a[2] === 9",
        // The last index, and the first number that is none.
        "const a = []; a[4294967294] = 1; a.length === 4294967295 && Object.keys(a).join() === '4294967294'",
        "const a = []; a[4294967295] = 1; a.length === 0 && a['4294967295'] === 1",
        "const a = []; a[2147483647] = 1; a[5] = 2; a.length === 2147483648",
        "const a = [1]; a['1'] = 2; a['01'] = 3; a[-1] = 4; a.length === 2 && a[1] === 2 && a['01'] === 3 && a[-1] === 4",
        "const a = [1]; a.x = 1; a[Symbol.iterator] = null; a.length === 1 && a.x === 1 && a[Symbol.iterator] === null",
        // Elements with a descriptor of their own.
        "const a = [1]; Object.defineProperty(a, 2, { get() { return 7; } }); a[1] = 2; a[3] = 4; a.length === 4 && a.join() === '1,2,7,4'",
        "class L extends Array {} const l = new L(); l[0] = 1; l[1] = 2; l.length === 2 && l instanceof L",
    ]);
}

#[test]
fn the_length_of_an_array_can_be_fixed() {
    all_true(&[
        "const a = Object.defineProperty([1], 'length', { writable: false }); a[1] = 2; a.length === 1 && !(1 in a) && !Reflect.set(a, 1, 2)",
        "'use strict'; const a = Object.defineProperty([1], 'length', { writable: false }); let e; try { a[1] = 2; } catch (x) { e = x; } e instanceof TypeError && a.length === 1",
        // Below the length a hole can still be filled, and names can be added.
        "const a = Object.defineProperty([1, , 3], 'length', { writable: false }); a[1] = 2; a.x = 1; a.join() === '1,2,3' && a.x === 1",
    ]);
}

#[test]
fn objects_with_their_own_way_keep_it() {
    all_true(&[
        "const t = new Uint8Array(1); t[1] = 5; t['1.5'] = 5; t.x = 1; !(1 in t) && !('1.5' in t) && t.x === 1 && t.length === 1",
        "const s = new String('ab'); s[1] = 'z'; s[2] = 'c'; s.x = 1; s[1] === 'b' && s[2] === 'c' && s.x === 1 && s.length === 2",
        "function f(a) { arguments[1] = 5; arguments[0] = 6; arguments.x = 1; return a === 6 && arguments[1] === 5 && arguments.length === 1 && arguments.x === 1; } f(1)",
        "undeclared = 5; const d = Object.getOwnPropertyDescriptor(globalThis, 'undeclared'); d.value === 5 && d.configurable && undeclared === 5",
        "const o = { 0: 'a' }; o[1] = 'b'; o[5] = 'c'; o[3] = 'd'; Object.keys(o).join() === '0,1,3,5' && o[5] === 'c'",
    ]);
}
