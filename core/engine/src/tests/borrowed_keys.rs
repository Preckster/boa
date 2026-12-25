//! Reads and writes with a computed key, and reads by name that the inline cache answers, work on what is in the
//! registers without counting it (topic `borrowed-keys`, see `PRECK.md`). These are the cases that must go the long
//! way, and what must be the same after the short one. V8 gives the same answers.

use super::own_write::all_true;

#[test]
fn reads_with_a_computed_key() {
    all_true(&[
        "const o = { a: 1, 5: 'five' }, k = 'a'; o[k] === 1 && o[5] === 'five' && o['5'] === 'five' && o['05'] === undefined",
        "const a = [1, 2.5, 'x']; let i = 1; a[i] === 2.5 && a['0'] === 1 && a[2] === 'x' && a[3] === undefined && a[-1] === undefined && a[1.5] === undefined && a['length'] === 3",
        "const s = Symbol(), o = { [s]: 7 }; o[s] === 7 && o[Symbol()] === undefined",
        "const a = []; a[-1] = 5; a[1.5] = 6; a[4294967295] = 7; a[-1] === 5 && a['-1'] === 5 && a[1.5] === 6 && a[4294967295] === 7 && a.length === 0",
        "const o = { undefined: 1, null: 2, true: 3, NaN: 4, 1.5: 5, '[object Object]': 6 }; o[undefined] === 1 && o[null] === 2 && o[true] === 3 && o[NaN] === 4 && o[1.5] === 5 && o[{}] === 6",
        "const o = { 10: 'n' }; o[10n] === 'n'",
        // Along the prototypes.
        "const p = { a: 1, 3: 'p' }, o = Object.create(Object.create(p)); const k = 'a'; o[k] === 1 && o[3] === 'p' && o['b' + 1] === undefined && typeof o['toString'] === 'function'",
        "const o = Object.create(null); o['toString'] === undefined",
        "const a = [1, , 3]; Array.prototype[1] = 'hole'; const r = a[1]; delete Array.prototype[1]; r === 'hole' && a[1] === undefined",
        // Getters, on the object and on a prototype, get the object that was asked.
        "const o = { get a() { return this.b; }, b: 4 }, c = Object.create(o); c.b = 5; const k = 'a'; o[k] === 4 && c[k] === 5",
        "const o = { set a(v) {} }; const k = 'a'; o[k] === undefined",
        "const o = Object.defineProperty([1], 0, { get() { return this.length; } }); o[0] === 1",
        // Objects with a way of their own.
        "const log = []; const p = new Proxy({ a: 1 }, { get(t, k, r) { log.push(typeof k, r === p || r === c); return t[k]; } }), c = Object.create(p); const k = 'a'; p[k] === 1 && c[k] === 1 && p[0] === undefined && log.join() === 'string,true,string,true,string,true'",
        "const s = new String('ab'), k = 'length'; s[0] === 'a' && s[2] === undefined && s[k] === 2 && Object.create(s)[1] === 'b'",
        "const t = new Uint8Array([7, 8]); t[1] === 8 && t[2] === undefined && t['-0'] === undefined && Object.create(t)[0] === 7",
        "function f(a) { a = 9; const k = 0; return arguments[k]; } f(1) === 9",
        "function f(a) { 'use strict'; a = 9; const k = 0; return arguments[k] === 1 && arguments[1] === undefined; } f(1)",
        "const k = 1; 'abc'[k] === 'b' && 'abc'['length'] === 3 && (5)['x'] === undefined && typeof (5)['toFixed'] === 'function' && true['x'] === undefined",
        "const k = 'undeclaredName'; globalThis[k] === undefined && globalThis['Array'] === Array",
    ]);
}

#[test]
fn what_a_read_refuses_and_in_which_order() {
    all_true(&[
        "let n = 0; const k = { toString() { n++; return 'a'; } }; let e; try { undefined[k]; } catch (x) { e = x; } e instanceof TypeError && n === 0",
        "let n = 0; const k = { toString() { n++; return 'a'; } }; const o = { a: 1 }; o[k] === 1 && n === 1",
        "let n = 0; const k = { toString() { n++; return 'a'; } }; const o = { a: 1 }; o[k] += 5; o.a === 6",
        "let e; const s = Symbol(), o = {}; o[s] = 1; o[s]++; o[s] === 2",
        // The same register for the object, the key and the result.
        "let o = { a: { a: 5 } }; const k = 'a'; o = o[k]; o = o[k]; o === 5",
        "let k = 'a'; const o = { a: 'b', b: 'c' }; k = o[k]; k = o[k]; k === 'c'",
        "let i = 0; const a = [1, 2, 0]; i = a[i]; i = a[i]; i = a[i]; i === 0",
        "let i = 0; const a = [5]; const r = a[i++]; r === 5 && i === 1",
    ]);
}

#[test]
fn writes_with_a_computed_key() {
    all_true(&[
        "const o = { a: 1 }, k = 'a'; o[k] = 2; o[k] += 3; o[k]++; o.a === 6 && Object.keys(o).length === 1",
        "const a = [1, 2]; a[0] = 1.5; a[1] = 'x'; a['0'] = a; a[0] === a && a[1] === 'x' && a.length === 2",
        "const a = [1, 2, 3], k = 'length'; a[k] = 1; a.length === 1 && !(1 in a)",
        "const a = [1, 2]; a[2] = 3; a[5] = 6; a.length === 6 && a[2] === 3 && !(3 in a)",
        "const o = Object.freeze({ a: 1, 0: 2 }), k = 'a'; o[k] = 2; o[0] = 3; o.a === 1 && o[0] === 2",
        "'use strict'; const o = Object.freeze({ a: 1 }), a = Object.freeze([1]), k = 'a'; let n = 0; try { o[k] = 2; } catch (e) { n += e instanceof TypeError; } try { a[0] = 2; } catch (e) { n += e instanceof TypeError; } n === 2 && a[0] === 1",
        "const a = Object.preventExtensions([1]); a[0] = 5; a[1] = 6; a[0] === 5 && a.length === 1",
        "let n = 0; const o = { set a(v) { n += v; } }, k = 'a'; o[k] = 2; Object.create(o)[k] = 3; n === 5",
        "const p = { a: 1 }, o = Object.create(p), k = 'a'; o[k] = 2; p.a === 1 && o.a === 2",
        "const log = []; const p = new Proxy({ a: 1, 0: 1 }, { set(t, k, v, r) { log.push(k, r === p); t[k] = v; return true; } }), k = 'a'; p[k] = 2; p[0] = 3; log.join() === 'a,true,0,true'",
        "const t = new Uint8Array(2); t[0] = 257; t[5] = 1; t[0] === 1 && !(5 in t)",
        "function f(a) { const k = 0; arguments[k] = 6; return a; } f(1) === 6",
        "const s = new String('ab'); s[0] = 'z'; s[0] === 'a'",
        "const parent = { x: 1 }, home = { __proto__: { x: 2 }, set(k, v) { super[k] = v; } }; home.set('x', 5); home.x === 5 && Object.getPrototypeOf(home).x === 2",
        "const home = { __proto__: { x: 2 }, get(k) { return super[k]; }, x: 9 }; home.get('x') === 2",
        "const home = { __proto__: { get x() { return this.y; } }, y: 3, get(k) { return super[k]; } }; home.get('x') === 3",
        "let n = 0; const k = { toString() { n++; return 'a'; } }; let e; try { null[k] = 1; } catch (x) { e = x; } e instanceof TypeError && n === 0",
        "(5)['x'] = 1; 'abc'[0] = 'z'; true",
    ]);
}

#[test]
fn reads_by_name_from_the_cache() {
    all_true(&[
        "function f(o) { return o.a; } let ok = true; for (let i = 0; i < 5; i++) ok = ok && f({ a: i }) === i; ok && f({ b: 1 }) === undefined && f(5) === undefined",
        "function f(o) { return o.m; } class A { m() {} } const a = new A(); f(a); f(a); const old = f(a); A.prototype.m = 5; old !== 5 && f(a) === 5",
        "function f(o) { return o.a; } const o = { get a() { return this.b; }, b: 1 }; f(o); f(o); o.b = 2; f(o) === 2",
        "function f(o) { return o.a; } const p = { get a() { return this.b; } }, o = Object.create(p); o.b = 3; f(o); f(o) === 3 && f(o) === 3",
        "function f(o) { return o.a; } const o = { a: 1 }; f(o); f(o); delete o.a; f(o) === undefined",
        "function f(o) { return o.length; } f([1, 2]) === 2 && f('abc') === 3 && f({ length: 'x' }) === 'x' && f(new Uint8Array(4)) === 4",
        "let o = { o: { o: 7 } }; o = o.o; o = o.o; o === 7",
        "function f(o) { return o.a; } let e; f({ a: 1 }); try { f(null); } catch (x) { e = x; } e instanceof TypeError",
    ]);
}
