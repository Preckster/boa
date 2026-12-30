//! The end of a `for`-`in` loop over an ordinary object whose prototypes have nothing to list (topic
//! `for-in-short`, see `PRECK.md`). Each script changes something that this short way looks at. V8 gives the
//! same answers where the standard fixes them.

use super::own_write::all_true;

const SCRIPTS: &[&str] = &[
    // The object alone: the order, and names that are hidden or removed.
    "const o = { b: 1, 2: 0, a: 1, 1: 0, [Symbol()]: 1 }; const s = []; for (const k in o) s.push(k); s.join() === '1,2,b,a'",
    "const o = { a: 1, b: 1, c: 1 }; const s = []; for (const k in o) { s.push(k); delete o.b; o.d = 1; } s.join() === 'a,c'",
    "const o = { a: 1, b: 1, c: 1 }; const s = []; for (const k in o) { s.push(k); Object.defineProperty(o, 'b', { enumerable: false }); } s.join() === 'a,c'",
    "const s = []; for (const k in [5, 6, 7]) s.push(k); s.join() === '0,1,2'",
    "const s = []; for (const k in Object.create(null)) s.push(k); s.length === 0",
    // A prototype has something to list: a name of the object is not listed twice, also a hidden one.
    "const o = Object.create({ a: 1, h: 1, p: 1 }); o.a = 1; Object.defineProperty(o, 'h', { value: 1 }); const s = []; for (const k in o) s.push(k); s.join() === 'a,p'",
    "const s = []; Object.prototype.z = 1; for (const k in { a: 1 }) s.push(k); delete Object.prototype.z; s.join() === 'a,z'",
    "const s = []; const o = Object.create(Object.create({ far: 1 })); o.a = 1; for (const k in o) s.push(k); s.join() === 'a,far'",
    // An index on a prototype.
    "const s = []; Array.prototype[5] = 1; for (const k in [0]) s.push(k); delete Array.prototype[5]; s.join() === '0,5'",
    // A name that was removed before its turn hides nothing.
    "const o = Object.create({ b: 1, c: 1 }); o.a = 1; o.b = 1; o.c = 1; const s = []; for (const k in o) { s.push(k); delete o.b; } s.join() === 'a,c,b'",
    "const o = Object.create({ a: 1, b: 1, c: 1, d: 1 }); Object.assign(o, { a: 1, b: 1, c: 1, d: 1 }); const s = []; for (const k in o) { s.push(k); delete o.b; delete o.c; } s.join() === 'a,d,b,c'",
    // The prototypes are looked at when the object's own names are done, not before.
    "const p = {}, o = Object.create(p); o.a = 1; const s = []; for (const k in o) { s.push(k); p.late = 1; } s.join() === 'a,late'",
    "const o = { a: 1, b: 1 }; const s = []; for (const k in o) { s.push(k); Object.setPrototypeOf(o, { a: 1, n: 1 }); } s.join() === 'a,b,n'",
    "const p = { x: 1 }, o = Object.create(p); o.a = 1; const s = []; for (const k in o) { s.push(k); delete p.x; } s.join() === 'a'",
    // A prototype that is asked: a proxy, a text.
    "let asked = 0; const p = new Proxy({ q: 1 }, { ownKeys(t) { asked++; return Reflect.ownKeys(t); } }); const o = Object.create(p); o.a = 1; const s = []; for (const k in o) s.push(k); s.join() === 'a,q' && asked === 1",
    "const s = []; const o = Object.create(new String('hi')); o.a = 1; for (const k in o) s.push(k); s.join() === 'a,0,1'",
    // The object itself is asked.
    "const s = []; for (const k in new Proxy({ a: 1, b: 2 }, {})) s.push(k); s.join() === 'a,b'",
    "const s = []; for (const k in new Proxy({ a: 1 }, { ownKeys() { return ['a', 'a2']; }, getOwnPropertyDescriptor() { return { value: 1, enumerable: true, configurable: true }; } })) s.push(k); s.join() === 'a,a2'",
    // A function, whose `prototype` is made when it is first asked for.
    "function f() {} f.a = 1; const s = []; for (const k in f) s.push(k); s.join() === 'a'",
];

#[test]
fn for_in_lists_the_same_names() {
    all_true(SCRIPTS);
}
