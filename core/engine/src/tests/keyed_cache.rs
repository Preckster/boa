//! Where a property stands is remembered for `o[k]` with a text as the key (`vm/keyed_cache.rs`, topic `keyed-cache`,
//! see `PRECK.md`), and the `length` of a typed array is read without a call. No script may see a difference: each
//! script changes something between two uses of one key at one place. V8 gives the same answers.

use std::{cell::Cell, rc::Rc};

use boa_gc::{Finalize, Gc, Trace};

use super::own_write::all_true;
use crate::{
    Context, JsString, JsValue, Source, js_string,
    object::shape::Shape,
    vm::{KeyedCache, SWITCHED_OFF},
};

/// The keys come out of an array, so that the compiler does not know them.
const SCRIPTS: &[&str] = &[
    // The object changes between two reads.
    "const K = ['a', 'b']; const o = { a: 1, b: 2 }, seen = []; for (let i = 0; i < 6; i++) { seen.push(o[K[1]]); if (i === 1) o.b = 3; if (i === 2) delete o.a; if (i === 3) delete o.b; if (i === 4) o.b = 7; } seen.join() === '2,2,3,3,,7'",
    "const K = ['a']; const o = {}, seen = []; for (let i = 0; i < 4; i++) { seen.push(o[K[0]]); if (i === 1) o.a = 5; } seen.join() === ',,5,5'",
    "const K = ['a']; const o = { a: 1 }, seen = []; for (let i = 0; i < 6; i++) { seen.push(o[K[0]]); if (i === 1) Object.defineProperty(o, 'a', { get() { return 8; }, configurable: true }); if (i === 3) Object.defineProperty(o, 'a', { value: 9 }); } seen.join() === '1,1,8,8,9,9'",
    // Prototypes: a property appears, hides another one, goes, and the prototype is another.
    "const K = ['a']; const p = {}, o = Object.create(p), seen = []; for (let i = 0; i < 10; i++) { seen.push(o[K[0]]); if (i === 1) p.a = 1; if (i === 3) o.a = 2; if (i === 5) delete o.a; if (i === 7) Object.setPrototypeOf(o, { a: 4 }); } seen.join() === ',,1,1,2,2,1,1,4,4'",
    // An object with a shape of its own keeps the shape when it gets a property.
    "const K = ['added', 'other']; const seen = []; for (let i = 0; i < 6; i++) { seen.push(Math[K[0]]); if (i === 1) Math.added = 1; if (i === 3) delete Math.added; } seen.join() === ',,1,1,,'",
    "const K = ['added']; const o = {}, seen = []; for (let i = 0; i < 6; i++) { seen.push(o[K[0]]); if (i === 1) Object.prototype.added = 1; if (i === 3) delete Object.prototype.added; } seen.join() === ',,1,1,,'",
    "const K = ['p5', 'q']; const o = {}; for (let i = 0; i < 3000; i++) o['p' + i] = i; const seen = []; for (let i = 0; i < 6; i++) { seen.push(o[K[0]], o[K[1]]); if (i === 1) delete o.p3; if (i === 3) o.q = 'q'; } seen.join() === '5,,5,,5,,5,,5,q,5,q'",
    // Objects of one shape, and one object under several keys.
    "const K = ['a', 'b', 'c']; let sum = 0; for (let i = 0; i < 9; i++) { const o = { a: i, b: 10 * i, c: 100 * i }; sum += o[K[i % 3]]; } sum === 0 + 10 + 200 + 3 + 40 + 500 + 6 + 70 + 800",
    // Two texts with the same characters.
    "const K = ['ab', 'a' + String.fromCharCode(98)]; const o = { ab: 0 }; for (let i = 0; i < 6; i++) o[K[i % 2]] = o[K[(i + 1) % 2]] + 1; o.ab === 6 && Object.keys(o).length === 1",
    // Texts that are indices, and texts that only look like it.
    "const K = ['0', '1', '01', '-1', '4294967295']; const a = [5, 6], o = { 0: 'x', '01': 'y', '-1': 'z', 4294967295: 'w' }, seen = []; for (let i = 0; i < 2; i++) for (const k of K) seen.push(a[k], o[k]); seen.join() === '5,x,6,,,y,,z,,w,5,x,6,,,y,,z,,w'",
    "const K = ['0', '1', '2']; const a = [5, 6], o = { 0: 1 }; for (let i = 0; i < 3; i++) { a[K[i]] = i; o[K[i]] = i; } a.join() === '0,1,2' && a.length === 3 && Object.keys(o).join() === '0,1,2' && o[1] === 1",
    // What a write asks under a text that is an index, a read under the same text must not take for an answer.
    "const K = ['0', '1']; const seen = []; for (let i = 0; i < 4; i++) { const o = {}, p = { a: 1 }; o[K[0]] = i; p[K[1]] = i; seen.push(o[K[0]], p[K[1]], p[K[0]]); } seen.join() === '0,0,,1,1,,2,2,,3,3,'",
    // Writes: a property that is not writable any more, a setter, an array's `length`, a frozen object.
    "const K = ['a']; const o = { a: 1 }; for (let i = 2; i < 8; i++) { o[K[0]] = i; if (i === 4) Object.freeze(o); } o.a === 4",
    "const K = ['a']; let set = 0; const o = { a: 1 }; for (let i = 2; i < 8; i++) { o[K[0]] = i; if (i === 4) Object.defineProperty(o, 'a', { set(v) { set += v; } }); } set === 5 + 6 + 7 && o.a === undefined",
    "const K = ['a']; const p = { a: 1 }, o = Object.create(p); for (let i = 2; i < 5; i++) { p[K[0]] = i; o[K[0]] = 10 * i; } p.a === 4 && o.a === 40",
    "const K = ['length']; const a = [1, 2, 3, 4], seen = []; for (let i = 3; i > 0; i--) { a[K[0]] = i; seen.push(a[K[0]]); } seen.join() === '3,2,1' && a.join() === '1'",
    "const K = ['length']; const a = Object.freeze([1, 2]); for (let i = 0; i < 3; i++) a[K[0]] = i; a.length === 2 && a[1] === 2",
    "'use strict'; const K = ['a']; const o = Object.freeze({ a: 1 }); let n = 0; for (let i = 0; i < 3; i++) try { o[K[0]] = i; } catch (e) { n += e instanceof TypeError; } n === 3",
    // Getters get the object that was asked.
    "const K = ['a']; const p = { get a() { return this.b; } }, seen = []; for (let i = 0; i < 4; i++) { const o = Object.create(p); o.b = i; seen.push(o[K[0]]); } seen.join() === '0,1,2,3'",
    // Objects that do not find names by their shape, with the shape of one that does.
    "const K = ['a']; const seen = []; for (const o of [{}, new Proxy({}, { get: () => 'proxy' }), {}, new Proxy({}, { get: () => 'proxy' })]) seen.push(o[K[0]]); seen.join() === ',proxy,,proxy'",
    "const K = ['a']; const p = new Proxy({}, { get: (t, k, r) => k }), seen = []; for (let i = 0; i < 3; i++) seen.push(Object.create(p)[K[0]]); seen.join() === 'a,a,a'",
    "const K = ['NaN', '-0', 'x']; Object.prototype.NaN = 1; Object.prototype['-0'] = 1; Object.prototype.x = 1; const seen = []; for (let i = 0; i < 6; i++) seen.push(new Uint8Array(2)[K[i % 3]]); delete Object.prototype.NaN; delete Object.prototype['-0']; delete Object.prototype.x; seen.join() === ',,1,,,1'",
    "function f(a) { const K = ['a', 'length']; const seen = []; for (let i = 0; i < 3; i++) seen.push(arguments[K[0]], arguments[K[1]]); return seen.join(); } f(1, 2) === ',2,,2,,2'",
    "const K = ['length', 'x', 'charCodeAt']; const seen = []; for (let i = 0; i < 2; i++) seen.push('abc'[K[0]], 'abc'[K[1]], 'abc'[K[2]](1), new String('ab')[K[0]]); seen.join() === '3,,98,2,3,,98,2'",
    // `length` of a typed array, by its name and with a computed key.
    "const K = ['length']; const seen = []; for (const t of [new Uint8Array(3), new Float64Array(2), new BigInt64Array(1), new Uint8Array(new ArrayBuffer(8), 3), new Uint8Array(0)]) seen.push(t.length, t[K[0]]); seen.join() === '3,3,2,2,1,1,5,5,0,0'",
    "const K = ['length']; const t = new Uint8Array(3), seen = []; for (let i = 0; i < 4; i++) { seen.push(t.length, t[K[0]]); if (i === 1) Object.defineProperty(t, 'length', { value: 'own' }); } seen.join() === '3,3,3,3,own,own,own,own'",
    "const K = ['length']; const t = new Uint8Array(3), seen = []; for (let i = 0; i < 6; i++) { seen.push(t.length, t[K[0]]); if (i === 1) Object.defineProperty(Uint8Array.prototype, 'length', { value: 'near', configurable: true }); if (i === 3) delete Uint8Array.prototype.length; } seen.join() === '3,3,3,3,near,near,near,near,3,3,3,3'",
    "const K = ['length']; const far = Object.getPrototypeOf(Uint8Array.prototype), t = new Uint8Array(3), seen = []; for (let i = 0; i < 6; i++) { seen.push(t.length, t[K[0]]); if (i === 1) Object.defineProperty(far, 'length', { get() { return this === t; } }); if (i === 3) delete far.length; } seen.join() === '3,3,3,3,true,true,true,true,,,,'",
    "const K = ['length']; const t = Object.setPrototypeOf(new Uint8Array(3), { get length() { return 'mine'; } }), u = Object.setPrototypeOf(new Uint8Array(3), null), v = Object.setPrototypeOf(new Uint8Array(3), new Proxy({}, { get: (t, k) => k })); [t.length, t[K[0]], u.length, u[K[0]], v.length, v[K[0]]].join() === 'mine,mine,,,length,length'",
    "const K = ['length']; class T extends Uint8Array {} const t = new T(4), below = Object.create(t); let e = 0; for (const o of [below]) { try { o.length; } catch (x) { e += x instanceof TypeError; } try { o[K[0]]; } catch (x) { e += x instanceof TypeError; } } t.length === 4 && t[K[0]] === 4 && e === 2",
    "const K = ['length']; const b = new ArrayBuffer(4, { maxByteLength: 8 }), fixed = new Uint8Array(b, 0, 4), free = new Uint8Array(b), seen = []; for (const size of [4, 8, 2]) { b.resize(size); seen.push(fixed.length, free[K[0]]); } b.transfer(); seen.push(fixed[K[0]], free.length); seen.join() === '4,4,4,8,0,2,0,0'",
    // In `super[k]` the getter gets `this`, not the object that was asked.
    "const K = ['length']; const o = { __proto__: new Uint8Array(3), f() { return super[K[0]]; } }; let e = 0; for (let i = 0; i < 3; i++) try { o.f(); } catch (x) { e += x instanceof TypeError; } e === 3",
    "const K = ['length']; const o = { __proto__: new Uint8Array(3), f() { return super[K[0]]; } }, seen = []; for (let i = 0; i < 3; i++) seen.push(o.f.call(new Uint8Array(7)), o.f.call(Object.getPrototypeOf(o))); seen.join() === '7,3,7,3,7,3'",
    "'use strict'; const K = ['length']; const o = { __proto__: new Uint8Array(3), f() { return super[K[0]]; } }; let e = 0; for (const t of [5, undefined, 'text']) try { o.f.call(t); } catch (x) { e += x instanceof TypeError; } e === 3",
    "const K = ['length']; const o = { __proto__: new Uint8Array(3), f() { return super[K[0]]++; } }, seen = []; for (let i = 0; i < 3; i++) seen.push(o.f.call(new Uint8Array(7))); seen.join() === '7,7,7'",
];

#[test]
fn no_script_sees_a_difference() {
    all_true(SCRIPTS);
}

#[test]
fn nor_with_a_collection_at_every_allocation() {
    boa_gc::control::set_growth(false);
    boa_gc::control::set_threshold(0);
    all_true(SCRIPTS);
}

/// The scripts are right by themselves, not only equal in both ways.
#[test]
fn nor_without_the_table() {
    SWITCHED_OFF.set(true);
    all_true(SCRIPTS);
    SWITCHED_OFF.set(false);
}

fn hits(context: &mut Context, script: &str) -> usize {
    let before = context.vm.keyed_cache.hits.get();
    let end = context.eval(Source::from_bytes(script)).unwrap();
    assert_eq!(end, JsValue::new(true), "{script}");
    context.vm.keyed_cache.hits.get() - before
}

#[test]
fn the_table_answers() {
    // As many collections as the test wants, and no other.
    boa_gc::control::set_growth(false);
    boa_gc::control::set_threshold(usize::MAX);
    let context = &mut Context::default();
    hits(
        context,
        "var K = ['a', 'none', 'b']; var o = { a: 1 }, p = Object.create({ b: 2 }); true",
    );

    let read = "for (let i = 0; i < 100; i++) o[K[0]]; true";
    assert_eq!(hits(context, read), 99, "reads of an own property");
    assert_eq!(hits(context, read), 100, "from another place in a script");
    assert_eq!(
        hits(
            context,
            "for (let i = 0; i < 100; i++) o[K[0]] = i; o.a === 99"
        ),
        100,
        "writes"
    );
    // `p` has none, and its prototype has it: two questions for each read.
    assert_eq!(
        hits(context, "for (let i = 0; i < 100; i++) p[K[2]]; true"),
        198
    );
    // `Object.prototype` has a shape of its own: that it has no such property is not remembered.
    assert_eq!(
        hits(context, "for (let i = 0; i < 100; i++) o[K[1]]; true"),
        99
    );

    boa_gc::force_collect();
    assert_eq!(hits(context, read), 99, "a collection empties the table");
    assert_eq!(hits(context, read), 100);
}

/// Looks a property up when it is finalized.
#[derive(Trace)]
struct LooksUp {
    shape: Shape,
    #[unsafe_ignore_trace]
    key: JsString,
    #[unsafe_ignore_trace]
    cache: Rc<KeyedCache>,
    #[unsafe_ignore_trace]
    kept: Rc<Cell<bool>>,
}

impl Finalize for LooksUp {
    fn finalize(&self) {
        self.cache.look_up(&self.shape, &self.key);
        self.kept
            .set(self.cache.find(&self.shape, &self.key).is_some());
    }
}

/// The sweep comes after the finalizers and may free the shape.
#[test]
fn what_a_finalizer_looks_up_is_forgotten_after_the_collection() {
    let context = &mut Context::default();
    let object = context.eval(Source::from_bytes("({ a: 1 })")).unwrap();
    let shape = object.as_object().unwrap().borrow().shape().clone();
    let key = js_string!("a");
    let cache = Rc::new(KeyedCache::default());
    let kept = Rc::new(Cell::new(false));

    drop(Gc::new(LooksUp {
        shape: shape.clone(),
        key: key.clone(),
        cache: cache.clone(),
        kept: kept.clone(),
    }));
    boa_gc::force_collect();
    assert!(kept.get(), "the finalizer made an entry");
    assert_eq!(cache.find(&shape, &key), None);
}
