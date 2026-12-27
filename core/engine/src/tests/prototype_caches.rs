//! An inline cache entry for a property of a prototype ends when the prototype changes, and when
//! something hides the property. The rule is in `vm/inline_cache/mod.rs`. All values are those
//! of V8.

use std::fmt::Write as _;

use boa_parser::Source;

use crate::{Context, TestAction, run_test_actions, vm::SWITCHED_OFF};

/// Every script makes its own objects and functions, and ends with a comparison that is true.
fn all_hold(scripts: &[&str]) {
    for script in scripts {
        run_test_actions([TestAction::assert(format!("{{ {script} }}"))]);
    }
}

/// The property moves to another place of the prototype's storage, or goes.
#[test]
fn a_delete_on_the_prototype() {
    all_hold(&[
        // Read.
        "const p = { a: 0, x: 1 }, o = { __proto__: p }; const get = () => o.x; \
         get(); get(); delete p.a; get() === 1",
        // The deleted property is the one that is read.
        "const p = { x: 1, b: 2 }, o = { __proto__: p }; const get = () => o.x; \
         get(); get(); delete p.x; get() === undefined",
        // Call.
        "const p = { a: 0, m() { return 1; } }, o = { __proto__: p }; const call = () => o.m(); \
         call(); call(); delete p.a; call() === 1",
        // Write, which calls a setter.
        "let n = 0; const p = { a: 0, set x(v) { n += v; } }, o = { __proto__: p }; \
         const put = v => { o.x = v; }; put(1); put(2); delete p.a; put(3); n === 6",
        // `super`: read, write and call.
        "const p = { a: 0, x: 1 }, mid = { __proto__: p }; \
         const h = { __proto__: mid, get() { return super.x; } }; \
         h.get(); h.get(); delete p.a; h.get() === 1",
        "let n = 0; const c = { a: 0, set x(v) { n += v; } }, mid = { __proto__: c }; \
         const h = { __proto__: mid, set(v) { super.x = v; } }; \
         h.set.call({}, 1); h.set.call({}, 2); delete c.a; h.set.call({}, 3); n === 6",
        "const p = { a: 0, m() { return 1; } }, mid = { __proto__: p }; \
         const h = { __proto__: mid, call() { return super.m(); } }; \
         h.call(); h.call(); delete p.a; h.call() === 1",
        // Two levels up.
        "const c = { a: 0, x: 1 }, o = { __proto__: { __proto__: c } }; const get = () => o.x; \
         get(); get(); delete c.a; get() === 1",
        "let n = 0; const c = { a: 0, set x(v) { n += v; } }, o = { __proto__: { __proto__: c } }; \
         const put = v => { o.x = v; }; put(1); put(2); delete c.a; put(3); n === 6",
        "const c = { a: 0, m() { return 1; } }, o = { __proto__: { __proto__: c } }; \
         const call = () => o.m(); call(); call(); delete c.a; call() === 1",
        "const c = { a: 0, x: 1 }, mid = { __proto__: { __proto__: c } }; \
         const h = { __proto__: mid, get() { return super.x; } }; \
         h.get(); h.get(); delete c.a; h.get() === 1",
        // A primitive, whose prototype is the start of the lookup.
        "Object.prototype.q1 = 0; Object.prototype.q2 = 1; const get = () => 'a'.q2; \
         get(); get(); delete Object.prototype.q1; get() === 1",
    ]);
}

/// Other attributes, of the same width and of another one.
#[test]
fn a_define_on_the_prototype() {
    all_hold(&[
        // A setter becomes a value: the write goes to the object.
        "const p = { set x(v) {} }, o = { __proto__: p }; const put = v => { o.x = v; }; \
         put(1); put(2); Object.defineProperty(p, 'x', { value: 9, writable: true }); put(5); \
         o.x === 5 && p.x === 9",
        // A value becomes a getter.
        "const p = { x: 1 }, o = { __proto__: p }; const get = () => o.x; get(); get(); \
         Object.defineProperty(p, 'x', { get() { return 7; } }); get() === 7",
        "const p = { m() { return 1; } }, o = { __proto__: p }; const call = () => o.m(); \
         call(); call(); Object.defineProperty(p, 'm', { get() { return () => 2; } }); call() === 2",
        "const p = { x: 1 }, mid = { __proto__: p }; \
         const h = { __proto__: mid, get() { return super.x; } }; h.get(); h.get(); \
         Object.defineProperty(p, 'x', { get() { return 7; } }); h.get() === 7",
        "const c = { x: 1 }, o = { __proto__: { __proto__: c } }; const get = () => o.x; \
         get(); get(); Object.defineProperty(c, 'x', { get() { return 7; } }); get() === 7",
        // A setter gets a getter beside it: both are accessors.
        "const p = { set x(v) {} }, o = { __proto__: p }; const get = () => o.x; get(); get(); \
         Object.defineProperty(p, 'x', { get() { return 7; } }); get() === 7",
        // The same on a built-in object, which keeps its own list of properties.
        "Object.defineProperty(Object.prototype, 'q', { set(v) {}, configurable: true }); \
         const o = {}; const get = () => o.q; get(); get(); \
         Object.defineProperty(Object.prototype, 'q', { get() { return 7; } }); get() === 7",
        "Object.prototype.a1 = 0; Object.prototype.a2 = 1; const o = {}; const get = () => o.a2; \
         get(); get(); Object.defineProperty(Object.prototype, 'a1', { get() {} }); get() === 1",
    ]);
}

/// The property is further up than the direct prototype, and something changes on the way to it.
#[test]
fn a_property_further_up() {
    const CHAIN: &str = "const make = top => { const c = top, b = { __proto__: c }, a = { __proto__: b }; \
         return { a, b, c, o: { __proto__: a }, o2: { __proto__: a, own: 1 } }; }; \
         const many = f => { let v; for (let i = 0; i < 5; i++) v = f(); return v; };";
    for script in [
        // Hidden by the object, by each prototype on the way, and seen again.
        "const { a, b, o } = make({ x: 'c' }); const get = () => o.x; const log = [many(get)]; \
         b.x = 'b'; log.push(many(get)); a.x = 'a'; log.push(many(get)); o.x = 'o'; log.push(many(get)); \
         delete o.x; log.push(many(get)); delete a.x; log.push(many(get)); delete b.x; log.push(many(get)); \
         log.join() === 'c,b,a,o,a,b,c'",
        // A new value, and another property that goes.
        "const { c, o } = make({ w: 0, x: 1 }); const get = () => o.x; many(get); c.x = 2; const n = many(get); \
         delete c.w; n === 2 && many(get) === 2",
        // Other prototypes in the middle and at the top.
        "const { a, b, o } = make({ x: 1 }); const get = () => o.x; many(get); \
         Object.setPrototypeOf(b, { y: 0, x: 2 }); const n = many(get); \
         Object.setPrototypeOf(a, { __proto__: { z: 0, y: 0, x: 3 } }); n === 2 && many(get) === 3",
        "const { b, o } = make({ x: 1 }); const get = () => o.x; many(get); \
         Object.setPrototypeOf(b, null); many(get) === undefined",
        // A proxy comes into the chain.
        "const { b, c, o } = make({ x: 1 }); const get = () => o.x; many(get); \
         Object.setPrototypeOf(b, new Proxy(c, { get: () => 'p' })); many(get) === 'p'",
        // Getter, setter and method, with the right receiver.
        "const { o, o2 } = make({ get x() { return this; } }); const get = o => o.x; \
         many(() => get(o)) === o && many(() => get(o2)) === o2 && many(() => get(o)) === o",
        "const seen = []; const { c, o, o2 } = make({ set x(v) { seen.push(this === o ? 1 : 2, v); } }); \
         const put = (o, v) => { o.x = v; }; put(o, 5); put(o, 6); put(o2, 7); put(o, 8); \
         Object.defineProperty(c, 'x', { value: 0, writable: true }); put(o, 9); \
         seen.join() === '1,5,1,6,2,7,1,8' && o.x === 9 && c.x === 0",
        "const { b, o } = make({ m() { return 'c'; } }); const call = () => o.m(); many(call); \
         b.m = () => 'b'; many(call) === 'b'",
        // A write of a value goes to the object, also when the site has been used often.
        "const { c, o, o2 } = make({ x: 1 }); const put = (o, v) => { o.x = v; }; put(o, 2); put(o, 3); put(o2, 4); \
         c.x === 1 && o.x === 3 && o2.x === 4",
        // A frozen object on the way has no property to hide it with, a getter without a setter refuses.
        "const { b, o } = make({ get x() { return 1; } }); Object.freeze(b); const put = v => { 'use strict'; o.x = v; }; \
         let n = 0; for (let i = 0; i < 4; i++) try { put(i); } catch (e) { n += e instanceof TypeError; } \
         n === 4 && o.x === 1",
        // The accessor changes the way to itself.
        "const { b, o } = make({ get x() { Object.defineProperty(b, 'x', { value: 'b' }); return 'c'; } }); \
         const get = () => o.x; get() === 'c' && get() === 'b' && get() === 'b'",
        "const { a, c, o } = make({ get x() { Object.setPrototypeOf(a, { __proto__: { x: 'new' } }); return 'c'; } }); \
         const get = () => o.x; get() === 'c' && get() === 'new' && get() === 'new'",
        // Made an accessor and a value again, where it is, and an accessor in between.
        "const { b, c, o } = make({ x: 'c' }); const get = () => o.x; const log = [many(get)]; \
         Object.defineProperty(c, 'x', { get: () => 'g', configurable: true }); log.push(many(get)); \
         Object.defineProperty(c, 'x', { value: 'v' }); log.push(many(get)); \
         Object.defineProperty(b, 'x', { get: () => 'b', configurable: true }); log.push(many(get)); \
         delete b.x; log.push(many(get)); log.join() === 'c,g,v,b,v'",
        // Change after change, each seen: the way is noted again when the entry is made again.
        "const { a, b, c, o } = make({ x: 0 }); const get = () => o.x; let ok = true; \
         for (let i = 1; i < 6; i++) { b.x = i; ok &&= many(get) === i; delete b.x; ok &&= many(get) === 0; \
         a['p' + i] = i; a.x = -i; ok &&= many(get) === -i; delete a.x; ok &&= many(get) === 0; \
         Object.setPrototypeOf(b, { x: i }); ok &&= many(get) === i; Object.setPrototypeOf(b, c); \
         ok &&= many(get) === 0; } ok",
        // Two sites and two ways that share their upper part.
        "const { c, o } = make({ x: 1 }); const d = { __proto__: c }, e = { __proto__: d }, p = { __proto__: e }; \
         const get = () => o.x, get2 = () => p.x; many(get); many(get2); d.x = 2; \
         many(get) === 1 && many(get2) === 2",
        // Arrays, functions and built-in objects on the way.
        "class A extends Array {} class B extends A {} const o = new B(); const get = () => o.q; many(get); \
         Array.prototype.q = 1; const n = many(get); delete Array.prototype.q; n === 1 && many(get) === undefined",
        "class A { static x = 1; static get y() { return this.name; } } class B extends A {} class C extends B {} \
         const x = () => C.x, y = () => C.y; const n = many(x) + many(y); B.x = 2; n === '1C' && many(x) === 2",
        // More levels than an entry can reach.
        "let o = { x: 1 }; const top = o; for (let i = 0; i < 20; i++) o = { __proto__: o }; const get = () => o.x; \
         const n = many(get); top.x = 2; n === 1 && many(get) === 2",
    ] {
        run_test_actions([TestAction::assert(format!("{{ {CHAIN} {script} }}"))]);
    }
}

/// A typed array takes the name `NaN` for an index. It can have the same shape as an ordinary object,
/// whose entry it must not take.
#[test]
fn the_same_shape_with_other_methods() {
    all_hold(&[
        "const top = { NaN: 'c' }, b = { __proto__: top }, plain = Object.create(b); \
         function F() {} F.prototype = b; const typed = Reflect.construct(Uint8Array, [0], F); \
         const get = o => o.NaN; get(plain); get(plain); \
         get(typed) === undefined && get(plain) === 'c' && get(typed) === undefined",
        "let n = 0; const top = { set NaN(v) { n += v; } }, b = { __proto__: top }, plain = Object.create(b); \
         function F() {} F.prototype = b; const typed = Reflect.construct(Uint8Array, [0], F); \
         const put = (o, v) => { o.NaN = v; }; put(plain, 1); put(plain, 2); put(typed, 4); put(plain, 8); \
         n === 11",
    ]);
}

/// A getter can put a proxy on the way to itself. The entry is made after it has run, and none may be made
/// past the proxy, which asks its handler each time.
#[test]
fn a_proxy_on_the_way() {
    all_hold(&[
        "Object.prototype.x = 'top'; let n = 0, mid; const p = new Proxy({}, { get() { return ++n; } }); \
         mid = Object.create({ get x() { Object.setPrototypeOf(mid, p); return 0; } }); \
         const o = Object.create(mid), get = () => o.x; \
         get() === 0 && get() === 1 && get() === 2",
    ]);
}

/// The cache is used for a property further up: the site has an entry for it.
#[test]
fn a_property_further_up_is_cached() {
    run_test_actions([
        TestAction::run(
            "const top = { x: 1, get y() { return 2; } }; \
             const o = { __proto__: { __proto__: { __proto__: top } } }; \
             function get() { return o.x + o.y; } get(); get();",
        ),
        TestAction::inspect_context(|context| {
            let get = context
                .eval(Source::from_bytes("get"))
                .expect("get is there")
                .as_object()
                .expect("get is a function");
            let code = get
                .downcast_ref::<crate::builtins::function::OrdinaryFunction>()
                .expect("get is an ordinary function")
                .code
                .clone();
            for ic in code.ic.iter().filter(|ic| ic.name == "x" || ic.name == "y") {
                assert_eq!(ic.entries.borrow().len(), 1, "{ic}");
            }
        }),
    ]);
}

/// The object gets another prototype, or the prototype does.
#[test]
fn a_new_prototype() {
    all_hold(&[
        "const o = { __proto__: { x: 1 } }; const get = () => o.x; get(); get(); \
         Object.setPrototypeOf(o, { a: 0, x: 2 }); get() === 2",
        // A new prototype of the prototype changes nothing for its own properties.
        "const p = { x: 1 }, o = { __proto__: p }; const get = () => o.x; get(); get(); \
         Object.setPrototypeOf(p, { x: 2 }); const own = get(); delete p.x; \
         own === 1 && get() === 2",
        "const p = { x: 1 }, mid = { __proto__: p }; \
         const h = { __proto__: mid, get() { return super.x; } }; h.get(); h.get(); \
         Object.setPrototypeOf(mid, { x: 2 }); h.get() === 2",
    ]);
}

/// A write that is cached must not reach what is frozen since.
#[test]
fn a_frozen_object() {
    all_hold(&[
        // Built-in objects keep their own list of properties.
        "Math.q = 1; const put = v => { Math.q = v; }; put(2); put(3); Object.freeze(Math); \
         put(4); Math.q === 3",
        "globalThis.q = 1; const put = v => { globalThis.q = v; }; put(2); put(3); \
         Object.defineProperty(globalThis, 'q', { writable: false }); put(4); q === 3",
        "const o = { q: 1 }; const put = v => { o.q = v; }; put(2); put(3); Object.freeze(o); \
         put(4); o.q === 3",
        "const p = { q: 1 }, o = { __proto__: p }; const get = () => o.q; get(); get(); \
         Object.freeze(p); delete p.q; get() === 1",
        // A frozen prototype of a `super` write.
        "let n = 0; const p = Object.freeze({ set x(v) { n += v; } }), mid = { __proto__: p }; \
         const h = { __proto__: mid, set(v) { super.x = v; } }; \
         h.set.call({}, 1); h.set.call({}, 2); n === 3",
    ]);
}

/// An object with very many properties keeps its own list of them, and stays the same shape when
/// one is added.
#[test]
fn an_object_with_very_many_properties() {
    const BIG: &str =
        "const big = o => { for (let i = 0; i < 1100; i++) o['k' + i] = i; return o; };";
    for script in [
        // A new own property hides the one of the prototype.
        "const p = { x: 1 }, o = big({ __proto__: p }); const get = () => o.x; get(); get(); \
         o.x = 2; get() === 2",
        "let n = 0; const p = { set x(v) { n += v; } }, o = big({ __proto__: p }); \
         const put = v => { o.x = v; }; put(1); put(2); \
         Object.defineProperty(o, 'x', { value: 0, writable: true }); put(3); n === 3 && o.x === 3",
        "const p = { m() { return 1; } }, o = big({ __proto__: p }); const call = () => o.m(); \
         call(); call(); o.m = () => 2; call() === 2",
        "const p = { x: 1 }, mid = big({ __proto__: p }); \
         const h = { __proto__: mid, get() { return super.x; } }; h.get(); h.get(); \
         mid.x = 2; h.get() === 2",
        // The global object.
        "Object.prototype.q = 1; const get = () => q; get(); get(); globalThis.q = 2; get() === 2",
        "Object.prototype.r = 1; const get = () => globalThis.r; get(); get(); \
         globalThis.r = 2; get() === 2",
        // Delete and define on a prototype of that kind.
        "const p = big({ a: 0, x: 1 }), o = { __proto__: p }; const get = () => o.x; \
         get(); get(); delete p.k3; const x = get(); delete p.x; x === 1 && get() === undefined",
        "const p = big({ set x(v) {} }), o = { __proto__: p }; const put = v => { o.x = v; }; \
         put(1); put(2); Object.defineProperty(p, 'x', { value: 9, writable: true }); put(5); \
         o.x === 5 && p.x === 9",
        // A new prototype of an object of that kind.
        "const o = big({ __proto__: { x: 1 } }); const get = () => o.x; get(); get(); \
         Object.setPrototypeOf(o, { a: 0, x: 2 }); get() === 2",
        // Frozen.
        "const o = big({ q: 1 }); const put = v => { o.q = v; }; put(2); put(3); Object.freeze(o); \
         put(4); o.q === 3",
    ] {
        run_test_actions([TestAction::assert(format!("{{ {BIG} {script} }}"))]);
    }
}

/// A getter or setter changes an object while the access that will be cached runs it.
#[test]
fn a_change_by_the_accessor_itself() {
    all_hold(&[
        // The getter puts a value in its own place.
        "const p = { get x() { Object.defineProperty(this, 'x', { value: 2 }); return 1; } }; \
         const o = { __proto__: p }; const get = () => o.x; get() === 1 && get() === 2",
        "let n = 0; const p = { set x(v) { n += v; Object.defineProperty(this, 'x', \
         { value: 0, writable: true }); } }, o = { __proto__: p }; const put = v => { o.x = v; }; \
         put(1); put(2); n === 1 && o.x === 2",
        // The setter deletes a property of the object that holds it.
        "const make = () => ({ a: 0, set x(v) { delete this.a; }, y: 1 }); \
         const put = (o, v) => { o.x = v; return o.y; }; put(make(), 1); const second = make(); \
         delete second.a; put(second, 2) === 1 && second.y === 1",
        "const home = () => ({ a: 0, set x(v) { delete h.a; }, y: 1 }); let h = home(); \
         const m = { __proto__: h, set(v) { super.x = v; } }; m.set.call({}, 1); h = home(); \
         Object.setPrototypeOf(m, h); delete h.a; m.set.call({}, 2); h.y === 1",
        "const p = { a: 0, get x() { delete p.a; return 1; } }, o = { __proto__: p }; \
         const get = () => o.x; get() === 1 && get() === 1 && get() === 1",
    ]);
}

/// The same where the getter or setter moves or hides what was found before it ran.
#[test]
fn an_accessor_that_changes_what_was_found() {
    all_hold(&[
        // Of the object itself: read, call, `super` and a name of the global object.
        "let n = 0; const o = { a: 0, get x() { n++; delete this.a; return 7; } }; let s = 0; \
         for (let i = 0; i < 3; i++) s += o.x; n === 3 && s === 21",
        "let n = 0; const o = { a: 0, get m() { n++; delete this.a; return () => 7; } }; \
         let s = 0; for (let i = 0; i < 3; i++) s += o.m(); n === 3 && s === 21",
        "let n = 0; const p = { a: 0, get x() { n++; delete p.a; return 7; } }; \
         const h = { __proto__: p, get() { return super.x; } }; let s = 0; \
         for (let i = 0; i < 3; i++) s += h.get(); n === 3 && s === 21",
        "let n = 0; globalThis.a1 = 0; Object.defineProperty(globalThis, 'w', \
         { get() { n++; delete globalThis.a1; return 7; }, configurable: true }); let s = 0; \
         for (let i = 0; i < 3; i++) s += w; n === 3 && s === 21",
        // Of the prototype, changed by its own accessor: read, write and call.
        "let n = 0; const p = { a: 0, get x() { n++; delete p.a; return 7; }, y: 1 }, \
         o = { __proto__: p }; let s = 0; for (let i = 0; i < 3; i++) s += o.x; \
         n === 3 && s === 21",
        "let n = 0; const p = { a: 0, set x(v) { n += v; delete p.a; }, y: 1 }, \
         o = { __proto__: p }; const put = v => { o.x = v; }; put(1); put(2); put(3); \
         n === 6 && o.y === 1",
        "let n = 0; const p = { a: 0, get m() { n++; delete p.a; return () => 7; }, y: 1 }, \
         o = { __proto__: p }; let s = 0; for (let i = 0; i < 3; i++) s += o.m(); \
         n === 3 && s === 21",
        "let n = 0; const p = { get x() { n++; \
         Object.defineProperty(p, 'x', { value: 2 }); return 1; } }, o = { __proto__: p }; \
         const get = () => o.x; get() === 1 && get() === 2 && get() === 2 && n === 1",
    ]);
}

/// An object with its own list of properties keeps its shape when a getter adds one to it,
/// and that one hides the getter of the prototype.
#[test]
fn an_accessor_that_hides_itself_on_a_very_large_object() {
    run_test_actions([TestAction::assert(
        "{ const p = { get x() { Object.defineProperty(this, 'x', { value: 2 }); return 1; } }; \
         const o = { __proto__: p }; for (let i = 0; i < 1100; i++) o['k' + i] = i; \
         const get = () => o.x; get() === 1 && get() === 2 }",
    )]);
}

/// Shapes that were replaced do not make a site give up its cache: the global object gets a new
/// one with every property while it has one of its prototype cached.
#[test]
fn replaced_shapes_do_not_fill_a_cache() {
    run_test_actions([
        TestAction::run("Object.prototype.q = 1; function get() { return globalThis.q; }"),
        TestAction::run("for (let i = 0; i < 20; i++) { get(); globalThis['g' + i] = i; get(); }"),
        TestAction::inspect_context(|context| {
            let get = context
                .eval(Source::from_bytes("get"))
                .expect("get is there")
                .as_object()
                .expect("get is a function");
            let code = get
                .downcast_ref::<crate::builtins::function::OrdinaryFunction>()
                .expect("get is an ordinary function")
                .code
                .clone();
            for ic in &code.ic {
                assert!(!ic.megamorphic.get(), "{ic}");
                assert_eq!(ic.entries.borrow().len(), 1, "{ic}");
            }
        }),
    ]);
}

/// Numbers that are the same in every run (xorshift).
struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }

    fn one_of<'a>(&mut self, list: &[&'a str]) -> &'a str {
        list[self.below(list.len() as u64) as usize]
    }
}

/// The objects that a random program changes, the more often the more often they stand here.
#[rustfmt::skip]
const TARGETS: &[&str] = &["p", "p", "p", "p", "o", "o2", "g", "g", "f", "f", "Object.prototype"];

/// A program that changes objects and their prototypes and looks at them after every change,
/// always at the same places of the code, so that their caches are used. Its value is the list
/// of everything that it saw.
fn random_program(seed: u64) -> String {
    let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut program = String::from(
        "const log = [];
         const big = o => { for (let i = 0; i < 1100; i++) o['k' + i] = i; return o; };\n",
    );
    // The holder of what `o` inherits: an ordinary object, a built-in one or a very large one.
    let p = random.one_of(&["{}", "{}", "{}", "Math", "Object.prototype", "big({})"]);
    let o = random.one_of(&["{}", "{}", "{}", "big({})"]);
    write!(
        program,
        "const f = {{ z: 'fz', y: 'fy' }}, g = {{ __proto__: f, y: 'gy' }}, p = {p}, q = {{ x: 'qx', a: 'qa' }}, o = {o}, o2 = {{ own: 1 }};
         p.a = 'pa'; p.x = 'px'; p.m = function () {{ return 'pm'; }};
         if (p !== Object.prototype) Object.setPrototypeOf(p, g);
         Object.setPrototypeOf(o, p); Object.setPrototypeOf(o2, p);
         const h = {{ __proto__: p, x() {{ return super.x; }}, y() {{ return super.y; }},
                     m() {{ return super.m(); }}, w(v) {{ super.x = v; }} }};
         const see = v => typeof v === 'function' ? 'f' : String(v);
         const sites = [
             () => o.x, () => o.a, () => o.y, () => o.m(), () => o2.x, () => o2.y,
             v => {{ o.x = v; return o.x; }}, v => {{ o2.a = v; return o2.a; }},
             () => h.x(), () => h.y(), () => h.m(), v => {{ const r = {{}}; h.w.call(r, v); return r.x; }},
             () => o.z, () => o2.z, () => h.z, v => {{ o2.z = v; const r = o2.z; delete o2.z; return r; }},
             () => globalThis.x, () => x, () => 'text'.x, v => {{ p.a = v; return p.a; }},
         ];
         const look = n => {{
             for (let i = 0; i < sites.length; i++) {{
                 try {{ log.push(i + '=' + see(sites[i]('v' + n))); }}
                 catch (e) {{ log.push(i + '!' + e.constructor.name); }}
             }}
         }};
         look(0); look(1);\n"
    )
    .expect("a String takes any text");

    for step in 2..40 {
        let target = random.one_of(TARGETS);
        let name = random.one_of(&["a", "x", "x", "y", "m", "z", "z"]);
        let change = match random.below(16) {
            0 | 1 => format!("delete {target}.{name}"),
            2 => format!("{target}.{name} = 'n{step}'"),
            3 => format!("{target}.{name} = function () {{ return 'f{step}'; }}"),
            4 => format!(
                "Object.defineProperty({target}, '{name}', {{ value: 'd{step}', writable: {}, \
                 enumerable: {}, configurable: true }})",
                random.below(2) == 0,
                random.below(2) == 0,
            ),
            5 => format!(
                "Object.defineProperty({target}, '{name}', {{ get() {{ return 'g{step}'; }}, \
                 set(v) {{ log.push('s{step}:' + v); }}, configurable: true }})"
            ),
            6 => format!(
                "delete {target}.{name}; Object.defineProperty({target}, '{name}', \
                 {{ set(v) {{ log.push('s{step}:' + v); }}, configurable: true }})"
            ),
            7 => format!(
                "Object.defineProperty({target}, '{name}', {{ get() {{ return 'o{step}'; }}, \
                 configurable: true }})"
            ),
            // An accessor that changes an object while it runs.
            8 => format!(
                "Object.defineProperty({target}, '{name}', {{ get() {{ delete p.a; \
                 Object.defineProperty(this, '{name}', {{ value: 'z{step}', configurable: true }}); \
                 return 'y{step}'; }}, set(v) {{ delete p.a; p.a = v; }}, configurable: true }})"
            ),
            9 => format!(
                "Object.setPrototypeOf({}, {})",
                random.one_of(&["o", "o2", "h", "p", "g"]),
                random.one_of(&["p", "p", "q", "g", "f"]),
            ),
            10 if random.below(4) == 0 => format!("Object.freeze({target})"),
            11 => format!(
                "Object.preventExtensions({})",
                random.one_of(&["o", "o2", "p"])
            ),
            12 => format!("globalThis.{name} = 'G{step}'"),
            13 => format!("delete globalThis.{name}"),
            _ => format!("{target}.n{step} = 0; delete {target}.a; {target}.a = 'r{step}'"),
        };
        write!(
            program,
            "try {{ {change}; }} catch (e) {{ log.push('{step}!' + e.constructor.name); }}
             look({step}); look({step});\n"
        )
        .expect("a String takes any text");
    }
    program.push_str("log.join()");
    program
}

fn value_of(program: &str) -> String {
    let context = &mut Context::default();
    match context.eval(Source::from_bytes(program)) {
        Ok(value) => value.display().to_string(),
        Err(error) => error.to_string(),
    }
}

/// The caches change nothing that a program can see.
#[test]
fn random_programs_give_the_same_values_without_the_caches() {
    // `PRECK_PROGRAMS` is the number of programs. With `PRECK_DUMP`, a folder, every program and
    // its value are written there, to be compared with another engine.
    let count = std::env::var("PRECK_PROGRAMS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(150);
    let dump = std::env::var("PRECK_DUMP").ok();
    for seed in 0..count {
        let program = random_program(seed);
        let with_caches = value_of(&program);
        SWITCHED_OFF.set(true);
        let without = value_of(&program);
        SWITCHED_OFF.set(false);
        assert_eq!(with_caches, without, "seed {seed}:\n{program}");
        assert!(without.len() > 1000, "seed {seed} did not run: {without}");
        if let Some(dump) = &dump {
            std::fs::write(format!("{dump}/{seed}.js"), &program).expect("can write");
            std::fs::write(format!("{dump}/{seed}.out"), &with_caches).expect("can write");
        }
    }
}
