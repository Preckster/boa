//! What the loop of the machine answers by itself for `o.x`, `o.x = v` and `text.method` (topic `named-in-the-loop`,
//! see `PRECK.md`), also at a place that has seen more shapes than its inline cache keeps. No script may see a
//! difference: each one changes something between two uses of one place. V8 gives the same answers.

use super::own_write::all_true;
use crate::{Context, JsValue, Source, vm::SWITCHED_OFF};

/// Brings `read` and `write` to more shapes than a place keeps.
const MANY: &str = "function read(o) { return o.a; } function write(o, v) { o.a = v; } \
    for (let i = 0; i < 12; i++) { const o = { ['p' + i]: 0, a: 1 }; read(o); write(o, 2); } ";

const SCRIPTS: &[&str] = &[
    // A write changes what the object has, or goes the full way.
    "function f(o, v) { o.a = v; } const o = { a: 1 }; f(o, 2); f(o, 3); o.a === 3",
    "let n = 0; function f(o, v) { o.a = v; } const o = { a: 1 }; f(o, 2); f(o, 3); Object.defineProperty(o, 'a', { set(v) { n += v; } }); f(o, 4); f(o, 5); n === 9",
    "function f(o, v) { o.a = v; } const o = { a: 1 }; f(o, 2); f(o, 3); Object.freeze(o); f(o, 4); o.a === 3",
    "function f(o, v) { 'use strict'; o.a = v; } const o = { a: 1 }; f(o, 2); f(o, 3); Object.freeze(o); let e = false; try { f(o, 4); } catch (x) { e = x instanceof TypeError; } e && o.a === 3",
    "let n = 0; const p = { set a(v) { n += v; } }; function f(o, v) { o.a = v; } const o = Object.create(p); f(o, 1); f(o, 2); f(o, 3); n === 6 && !Object.hasOwn(o, 'a')",
    "function f(o, v) { o.a = v; } const p = { a: 0 }, o = Object.create(p), q = Object.create(p); f(o, 1); f(o, 2); f(q, 3); p.a === 0 && o.a === 2 && q.a === 3",
    "function f(a, n) { a.length = n; } const a = [1, 2, 3]; f(a, 2); f(a, 1); a.join() === '1'",
    "let n = 0; const o = new Proxy({ a: 0 }, { set(t, k, v) { n += v; return true; } }); function f(o, v) { o.a = v; } f({ a: 0 }, 9); f(o, 1); f(o, 2); n === 3 && o.a === 0",
    // A text has the properties of `String.prototype`.
    "function f(s) { return s.charAt; } f('ab') === String.prototype.charAt && f('cd') === String.prototype.charAt",
    "function f(s) { return s.twice; } const seen = []; for (let i = 0; i < 6; i++) { seen.push(f('x')); if (i === 1) String.prototype.twice = 1; if (i === 3) delete String.prototype.twice; } seen.join() === ',,1,1,,'",
    "function f(s) { return s.up; } Object.defineProperty(String.prototype, 'up', { get() { 'use strict'; return this + '!'; }, configurable: true }); f('a') === 'a!' && f('b') === 'b!'",
    "function f(s) { return s.a; } const o = { a: 1 }; String.prototype.a = 2; const seen = [f(o), f('x'), f(o), f(new String('y')), f('z')]; delete String.prototype.a; seen.join() === '1,2,1,2,2'",
    // A cached add after a prototype changed: the chain is looked at again before anything is added.
    "function f(o, v) { o.a = v; } const p = {}, make = () => Object.create(p); f(make(), 1); f(make(), 2); let n = 0; Object.defineProperty(p, 'a', { set(v) { n += v; }, configurable: true }); const o = make(); f(o, 4); f(make(), 5); n === 9 && !Object.hasOwn(o, 'a')",
    "function f(o, v) { o.a = v; } const p = {}, make = () => Object.create(p); f(make(), 1); f(make(), 2); Object.defineProperty(p, 'a', { value: 0, configurable: true }); const o = make(); f(o, 4); f(o, 5); o.a === 0 && !Object.hasOwn(o, 'a')",
    "function f(o, v) { o.a = v; } const top = {}, p = Object.create(top), make = () => Object.create(p); f(make(), 1); f(make(), 2); let n = 0; Object.defineProperty(top, 'a', { set(v) { n += v; }, configurable: true }); const o = make(); f(o, 4); f(make(), 5); n === 9 && !Object.hasOwn(o, 'a')",
    "function f(o, v) { o.a = v; } const p = {}, make = () => Object.create(p); f(make(), 1); f(make(), 2); let n = 0; Object.setPrototypeOf(p, { set a(v) { n += v; } }); const o = make(); f(o, 4); f(make(), 5); n === 9 && !Object.hasOwn(o, 'a')",
    // A change that lets the add be: the property is added, also by the next one.
    "function f(o, v) { o.a = v; } const p = {}, make = () => Object.create(p); f(make(), 1); f(make(), 2); p.other = 0; const o = make(), r = make(); f(o, 4); f(r, 5); o.a === 4 && r.a === 5 && Object.keys(r).join() === 'a'",
    // Many shapes at one place: reads.
    "const seen = []; for (let i = 0; i < 6; i++) { const o = { ['q' + i]: 0, a: i }; seen.push(read(o), read(o)); } seen.join() === '0,0,1,1,2,2,3,3,4,4,5,5'",
    "const o = { a: 1 }, seen = []; for (let i = 0; i < 6; i++) { seen.push(read(o)); if (i === 1) delete o.a; if (i === 3) o.a = 7; } seen.join() === '1,1,,,7,7'",
    "const p = {}, o = Object.create(p), seen = []; for (let i = 0; i < 8; i++) { seen.push(read(o)); if (i === 1) p.a = 1; if (i === 3) o.a = 2; if (i === 5) delete o.a; } seen.join() === ',,1,1,2,2,1,1'",
    "const o = { a: 1 }, seen = []; for (let i = 0; i < 6; i++) { seen.push(read(o)); if (i === 1) Object.defineProperty(o, 'a', { get() { return 8; }, configurable: true }); if (i === 3) Object.defineProperty(o, 'a', { value: 9 }); } seen.join() === '1,1,8,8,9,9'",
    "const seen = []; for (let i = 0; i < 6; i++) { seen.push(read(Math)); if (i === 1) Math.a = 1; if (i === 3) delete Math.a; } seen.join() === ',,1,1,,'",
    "read(new Proxy({}, { get: () => 'proxy' })) === 'proxy' && read(Object.create(new Proxy({}, { get: (t, k) => k }))) === 'a' && read('text') === undefined && read([]) === undefined && read(5) === undefined",
    "let e = 0; for (const o of [undefined, null]) try { read(o); } catch (x) { e += x instanceof TypeError; } e === 2",
    // Many shapes at one place: writes.
    "const o = { a: 1 }; write(o, 2); write(o, 3); Object.freeze(o); write(o, 4); o.a === 3",
    "let n = 0; const o = { a: 1 }; write(o, 2); Object.defineProperty(o, 'a', { set(v) { n += v; } }); write(o, 3); write(o, 4); n === 7",
    "const p = { a: 0 }, o = Object.create(p); write(o, 1); write(o, 2); p.a === 0 && o.a === 2 && Object.hasOwn(o, 'a')",
    "const o = {}; write(o, 1); write(o, 2); o.a === 2 && Object.keys(o).join() === 'a'",
    "let n = 0; const o = new Proxy({}, { set(t, k, v) { n += v; return true; } }); write(o, 1); write(o, 2); n === 3",
];

fn with_many() -> Vec<String> {
    SCRIPTS.iter().map(|s| format!("{MANY}{s}")).collect()
}

fn check() {
    let scripts = with_many();
    all_true(&scripts.iter().map(String::as_str).collect::<Vec<_>>());
}

#[test]
fn no_script_sees_a_difference() {
    check();
}

#[test]
fn nor_with_a_collection_at_every_allocation() {
    boa_gc::control::set_growth(false);
    boa_gc::control::set_threshold(0);
    check();
}

/// The scripts are right by themselves, not only equal in both ways.
#[test]
fn nor_without_the_caches() {
    SWITCHED_OFF.set(true);
    check();
    SWITCHED_OFF.set(false);
}

#[test]
fn a_place_with_many_shapes_asks_the_table() {
    // As many collections as the test wants, and no other.
    boa_gc::control::set_growth(false);
    boa_gc::control::set_threshold(usize::MAX);
    let context = &mut Context::default();
    let mut hits = |script: &str| {
        let before = context.vm.keyed_cache.hits.get();
        let end = context.eval(Source::from_bytes(script)).unwrap();
        assert_eq!(end, JsValue::new(true), "{script}");
        context.vm.keyed_cache.hits.get() - before
    };
    hits(&format!("{MANY}var o = {{ a: 1 }}; true"));
    let reads = "for (let i = 0; i < 100; i++) read(o); true";
    assert_eq!(hits(reads), 99, "reads");
    let writes = "for (let i = 0; i < 100; i++) write(o, i); true";
    assert_eq!(hits(writes), 100, "writes");
}
