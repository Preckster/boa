//! A write that adds a property is answered from the inline cache, and an object literal starts with the shape that it
//! will have. What a script sees stays the same. The rule is in `vm/inline_cache/mod.rs`. All values are those of V8.

use std::fmt::Write as _;

use boa_parser::Source;

use crate::{
    Context, JsValue, Script,
    builtins::function::OrdinaryFunction,
    vm::{Constant, SWITCHED_OFF},
};

/// Runs the scripts, each in a context of its own, and names every one that is wrong.
fn all_true(sources: &[&str]) {
    let mut wrong = Vec::new();
    for source in sources {
        match Context::default().eval(Source::from_bytes(source)) {
            Ok(value) if value.as_boolean() == Some(true) => {}
            other => wrong.push(format!("{source}\n    {other:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Something above the object takes the write, or refuses it, from the start.
#[test]
fn a_prototype_that_was_so_before() {
    all_true(&[
        "let n = 0; const p = { set x(v) { n += v; } }; const put = v => { const o = { __proto__: p }; o.x = v; return o; };
         put(1); put(2); !Object.hasOwn(put(3), 'x') && n === 6",
        "let n = 0; const p = { __proto__: { __proto__: { set x(v) { n += v; } } } };
         const put = v => { const o = { __proto__: p }; o.x = v; return o; };
         put(1); put(2); !Object.hasOwn(put(3), 'x') && n === 6",
        "const p = Object.freeze({ x: 0 }); const put = v => { const o = { __proto__: p }; o.x = v; return o; };
         put(1); put(2); !Object.hasOwn(put(3), 'x')",
        "'use strict'; const p = { get x() { return 1; } }; let n = 0;
         const put = v => { const o = { __proto__: p }; try { o.x = v; } catch (e) { n += e instanceof TypeError; } };
         put(1); put(2); put(3); n === 3",
        "let n = 0; const p = new Proxy({}, { set(t, k, v, r) { n += v; return true; } });
         const put = v => { const o = { __proto__: p }; o.x = v; return o; };
         put(1); put(2); !Object.hasOwn(put(3), 'x') && n === 6",
        // A setter that makes the property itself.
        "let n = 0; const p = { set x(v) { n++; Object.defineProperty(this, 'x',
             { value: v, writable: true, enumerable: true, configurable: true }); } };
         const put = v => { const o = { __proto__: p }; o.x = v; return o; };
         put(1); put(2); put(3).x === 3 && n === 3",
        // A setter that adds two properties and takes itself away: the later objects get one.
        "const p = { set x(v) { delete p.x; this.y = v; this.x = v; } };
         const put = v => { const o = { __proto__: p }; o.x = v; return Object.keys(o).join(); };
         put(1) === 'y,x' && put(2) === 'x' && put(3) === 'x'",
        // The same further up, where no entry for the setter is made.
        "const top = { set x(v) { delete top.x; this.y = v; this.x = v; } }, p = { __proto__: { __proto__: top } };
         const put = v => { const o = { __proto__: p }; o.x = v; return Object.keys(o).join() + o.x; };
         put(1) === 'y,x1' && put(2) === 'x2' && put(3) === 'x3'",
        // A setter that takes itself away: the later objects get the property.
        "let n = 0; const p = { set x(v) { n++; delete p.x; this.x = v; } };
         const put = v => { const o = { __proto__: p }; o.x = v; return o; };
         put(1); put(2); put(3).x === 3 && n === 1",
    ]);
}

/// The same, but only after the write was cached; and back again.
#[test]
fn a_prototype_that_changes_in_the_middle() {
    all_true(&[
        // At each height: a setter, a read-only value, a getter alone.
        "let ok = true;
         for (const height of [1, 2, 3, 5]) {
             const chain = [{}]; while (chain.length < 6) chain.push({ __proto__: chain.at(-1) });
             const put = v => { const o = { __proto__: chain[5] }; o.x = v; return Object.hasOwn(o, 'x'); };
             const at = chain[6 - height]; let n = 0;
             ok &&= put(1) && put(1) && put(1);
             Object.defineProperty(at, 'x', { set(v) { n += v; }, configurable: true });
             ok &&= !put(1) && !put(1) && n === 2;
             delete at.x; ok &&= put(1) && put(1) && n === 2;
             Object.defineProperty(at, 'x', { value: 0, configurable: true });
             ok &&= !put(1) && !put(1);
             Object.defineProperty(at, 'x', { writable: true });
             ok &&= put(1) && put(1);
             Object.defineProperty(at, 'x', { writable: false });
             ok &&= !put(1) && !put(1);
             delete at.x; ok &&= put(1);
             Object.defineProperty(at, 'x', { get() { return 1; }, configurable: true });
             ok &&= !put(1) && !put(1);
         }
         ok",
        // `Object.prototype`, which every object literal has.
        "let n = 0; const put = v => { const o = { a: 1 }; o.x = v; return Object.hasOwn(o, 'x'); };
         put(1); put(1); Object.defineProperty(Object.prototype, 'x', { set(v) { n += v; }, configurable: true });
         const during = put(1); delete Object.prototype.x; !during && n === 1 && put(1)",
        // The way up changes, below an object that stays the same.
        "let n = 0; const top = { set x(v) { n += v; } }, mid = {}, p = { __proto__: mid };
         const put = v => { const o = { __proto__: p }; o.x = v; return Object.hasOwn(o, 'x'); };
         put(1); put(1); Object.setPrototypeOf(mid, top); const during = put(1);
         Object.setPrototypeOf(mid, null); !during && n === 1 && put(1)",
        "let n = 0; const mid = {}, p = { __proto__: mid };
         const put = v => { const o = { __proto__: p }; o.x = v; return Object.hasOwn(o, 'x'); };
         put(1); put(1); Object.setPrototypeOf(mid, new Proxy({}, { set(t, k, v) { n += v; return true; } }));
         !put(1) && !put(1) && n === 2",
        // A value that the new property hides, and what it becomes.
        "const p = { x: 0 }; const put = v => { const o = { __proto__: p }; o.x = v; return Object.hasOwn(o, 'x'); };
         put(1); put(1); const before = put(1); Object.freeze(p); before && p.x === 0 && !put(1)",
        // The lower one of two is what counts.
        "let n = 0; const top = {}, p = { __proto__: top, x: 0 };
         const put = v => { const o = { __proto__: p }; o.x = v; return Object.hasOwn(o, 'x'); };
         put(1); put(1); Object.defineProperty(top, 'x', { set(v) { n += v; } });
         const hidden = put(1); delete p.x; hidden && !put(1) && n === 1",
        // Another change above comes first, so that the chain is looked at again.
        "let n = 0; const p = { a: 1 }; const put = v => { const o = { __proto__: p }; o.x = v; return Object.hasOwn(o, 'x'); };
         put(1); put(1); p.b = 1; const other = put(1) && put(1); delete p.a;
         Object.defineProperty(p, 'x', { set(v) { n += v; } }); other && !put(1) && n === 1",
        // The prototype of a class, in a constructor.
        "let n = 0; class A { constructor(v) { this.a = v; this.b = v; } } new A(1); new A(1);
         Object.defineProperty(A.prototype, 'b', { set(v) { n += v; } });
         const o = new A(1); Object.keys(o).join() === 'a' && n === 1",
        // The change comes from the value that is written.
        "let n = 0; const p = {}; const put = f => { const o = { __proto__: p }; o.x = f(); return Object.hasOwn(o, 'x'); };
         put(() => 1); put(() => 1);
         !put(() => { Object.defineProperty(p, 'x', { set(v) { n += v; } }); return 1; }) && n === 1",
    ]);
}

/// The object itself takes no new property, or takes it in a way of its own.
#[test]
fn an_object_that_is_not_like_the_others() {
    all_true(&[
        "let ok = true;
         for (const close of [Object.preventExtensions, Object.seal, Object.freeze]) {
             const put = o => { o.x = 1; return Object.hasOwn(o, 'x'); };
             ok &&= put({}) && put({}) && !put(close({})) && put({});
         }
         ok",
        "'use strict'; const put = o => { o.x = 1; }; put({}); put({});
         let thrown = false; try { put(Object.preventExtensions({})); } catch (e) { thrown = e instanceof TypeError; }
         thrown",
        // Closed between two writes.
        "const put = (o, close) => { o.x = 1; if (close) Object.preventExtensions(o); o.y = 2; return Object.keys(o).join(); };
         put({}); put({}) === 'x,y' && put({}, true) === 'x' && put({}) === 'x,y'",
        // A proxy has no properties and no prototype of its own, so its shape is that of `Object.create(null)`.
        "let n = 0; const put = o => { o.x = 1; }; put(Object.create(null)); put(Object.create(null));
         const t = {}; put(new Proxy(t, { defineProperty(t, k, d) { n++; return Reflect.defineProperty(t, k, d); } }));
         n === 1 && t.x === 1",
        // Of one prototype: an ordinary object, an array, a function, an error, a typed array.
        "const p = {}; const put = o => { o.x = 1; o.y = 2; return Object.keys(o).join(); };
         const make = [() => ({}), () => [], () => () => 1, () => new Error, () => new Map, () => Object('')];
         let ok = true;
         for (let i = 0; i < 4; i++) for (const f of make) ok &&= put(Object.setPrototypeOf(f(), p)) === 'x,y';
         ok",
        "const put = (a, v) => { a.x = v; a.length = 1; return a.x === v && a.length === 1 && !(1 in a); };
         put([1, 2], 1) && put([1, 2], 2) && put([1, 2, 3], 3)",
        // A primitive: the object made for it is gone at once, and strict code throws.
        "const put = (o, v) => { o.x = v; return o.x; }; put(Object(1), 1); put(Object(1), 1); put(1, 1) === undefined",
        "'use strict'; const put = o => { o.x = 1; }; put(Object(1)); put(Object(1));
         let thrown = false; try { put(1); } catch (e) { thrown = e instanceof TypeError; } thrown",
        // With a receiver of its own.
        "const h = { __proto__: {}, put(v) { super.x = v; } }; const a = {}, b = { x: 0 }, c = Object.freeze({});
         h.put.call(a, 1); h.put.call(a, 2); h.put.call(b, 3); h.put.call(c, 4);
         a.x === 2 && b.x === 3 && !('x' in c) && !Object.hasOwn(h, 'x')",
    ]);
}

/// The new property itself: its place, its attributes, and what is done to it later.
#[test]
fn the_added_property() {
    all_true(&[
        "const put = (o, v) => { o.b = v; return o; }; put({ a: 1 }, 1); put({ a: 1 }, 2);
         const o = put({ a: 1 }, 3), d = Object.getOwnPropertyDescriptor(o, 'b');
         d.value === 3 && d.writable && d.enumerable && d.configurable && Object.keys(o).join() === 'a,b' && o.a === 1",
        // The same place adds it, changes it, and adds it again.
        "const o = {}; const put = v => { o.x = v; return o.x; }; let ok = true;
         for (let i = 0; i < 9; i++) { ok &&= put(i) === i; if (i % 3 === 2) delete o.x; } ok && !('x' in o)",
        "const o = {}; const put = v => { o.x = v; }; let seen = '';
         for (let i = 0; i < 4; i++) { put(i); o.y = i; seen += Object.keys(o).join(); delete o.x; }
         seen === 'x,yy,xy,xy,x'",
        // Two ways to the same names.
        "const f = (o, first) => { if (first) { o.a = 1; o.b = 2; } else { o.b = 2; o.a = 1; } return Object.keys(o).join(); };
         let ok = true; for (let i = 0; i < 6; i++) ok &&= f({}, i % 2) === (i % 2 ? 'a,b' : 'b,a'); ok",
        // A name that is an index, and one that comes after many.
        "const put = (o, v) => { o['7'] = v; o.x = v; return Object.keys(o).join(); };
         put({}, 1); put({}, 1) === '7,x' && put([], 1) === '7,x'",
        "const put = o => { for (let i = 0; i < 3; i++) o.x = i; return o.x; };
         const many = () => { const o = {}; for (let i = 0; i < 1022; i++) o['k' + i] = i; return o; };
         let ok = true;
         for (let i = 0; i < 4; i++) { const o = many(); ok &&= put(o) === 2; o.y = 1; o.z = 2;
             ok &&= put(o) === 2 && o.y === 1 && o.z === 2 && o.k7 === 7 && Object.keys(o).length === 1025; } ok",
        // Many kinds of objects at one place, some of which have the property.
        "const put = (o, v) => { o.x = v; return o.x === v && Object.keys(o).length; };
         const make = [() => ({}), () => ({ x: 0 }), () => ({ a: 1 }), () => ({ b: 1, x: 0 }), () => ({ c: 1 }),
             () => ({ d: 1 }), () => ({ e: 1, x: 0 }), () => ({ f: 1, x: 0 }), () => ({ g: 1, x: 0 })];
         let sum = 0; for (let i = 0; i < 5; i++) for (const f of make) sum += put(f(), i); sum === 5 * 16",
    ]);
}

#[test]
fn object_literals() {
    all_true(&[
        "const f = v => ({ a: v, b: v + 1, c() { return this.a; } }); f(1); f(2); const o = f(3);
         o.a === 3 && o.b === 4 && o.c() === 3 && o.c.name === 'c' && Object.keys(o).join() === 'a,b,c'",
        "const f = () => ({ a: 1, b: 2 }); f(); f(); const d = Object.getOwnPropertyDescriptor(f(), 'b');
         d.writable && d.enumerable && d.configurable && d.value === 2",
        // Names that come twice, indexes, `__proto__` in its three forms.
        "const f = () => ({ a: 1, b: 2, a: 3, c: 4 }); f(); f(); const o = f();
         Object.keys(o).join() === 'a,b,c' && o.a === 3 && o.c === 4",
        "const f = () => ({ b: 1, 1: 2, a: 3, 0: 4 }); f(); f(); Object.keys(f()).join() === '0,1,b,a'",
        "const f = () => ({ b: 1, '1': 2, a: 3, '0': 4 }); f(); f(); const o = f(); o[1] = 5;
         Object.keys(o).join() === '0,1,b,a' && o['1'] === 5 && o[0] === 4",
        "const p = { q: 7 }; const f = () => ({ a: 1, __proto__: p, b: 2 }); f(); f(); const o = f();
         o.q === 7 && Object.keys(o).join() === 'a,b' && Object.getPrototypeOf(o) === p",
        "const __proto__ = 5; const f = () => ({ a: 1, __proto__, b: 2 }); f(); f(); const o = f();
         Object.keys(o).join() === 'a,__proto__,b' && Object.getPrototypeOf(o) === Object.prototype",
        "const f = () => ({ __proto__() { return 1; }, a: 2 }); f(); f(); Object.hasOwn(f(), '__proto__') && f().a === 2",
        // Accessors, computed names and a spread end the plain ones.
        "const f = k => ({ a: 1, get b() { return this.a + 1; }, [k]: 3, ...{ d: 4, a: 5 }, e: 6 }); f('c'); f('c');
         const o = f('c'); Object.keys(o).join() === 'a,b,c,d,e' && o.a === 5 && o.b === 6",
        "const f = () => ({ a: 1, b: 2, get a() { return 9; } }); f(); f(); f().a === 9",
        // No setter and no read-only property above has a say.
        "let n = 0; Object.defineProperty(Object.prototype, 'x', { set(v) { n++; }, configurable: true });
         const f = () => ({ x: 1, y: 2 }); f(); f(); const o = f(); delete Object.prototype.x; n === 0 && o.x === 1",
        // The values run in order, and one that throws, yields, waits or makes another such object changes nothing.
        "let s = ''; const f = n => (s += n, n); const g = () => ({ a: f(1), b: f(2), c: f(3) }); g(); g(); s === '123123'",
        "const f = t => { try { return { a: 1, b: t ? null.x : 2 }; } catch (e) { return { a: 5, b: 6 }; } };
         f(false); f(false); f(true).b === 6 && f(false).b === 2",
        "function* g(i) { return { a: yield i, b: yield i + 1 }; } let ok = true;
         for (let i = 0; i < 4; i++) { const it = g(i); it.next(); const other = g(9); other.next(); other.next('no');
             it.next('p' + i); const o = it.next('q' + i).value; ok &&= o.a === 'p' + i && o.b === 'q' + i; } ok",
        "const f = d => ({ d, next: d ? f(d - 1) : null, last: d }); f(3); const o = f(3);
         o.next.next.next.next === null && o.next.last === 2 && o.last === 3",
        "let o = { v: 1 }; for (let i = 0; i < 5; i++) o = { v: o.v + 1, old: o }; o.v === 6 && o.old.old.v === 4",
        "const f = () => ({ a: () => 1, b: function () {}, c: class {}, d: (() => 1) });
         f(); f(); const o = f(); [o.a.name, o.b.name, o.c.name, o.d.name].join() === 'a,b,c,d'",
        "const f = () => ({ a: 1, m() { return super.toString === Object.prototype.toString; } }); f(); f(); f().m()",
        // Each object is one of its own.
        "const f = () => ({ a: 1, b: [] }); f(); f(); const o = f(), q = f(); o.a = 2; o.c = 3; delete o.b;
         q.a === 1 && q.b.length === 0 && !('c' in q)",
        "let ok = true; for (const n of [1, 127, 128, 129, 300, 1100]) {
             const names = Array.from({ length: n }, (_, i) => 'k' + i);
             const f = Function('v', 'return {' + names.map((k, i) => k + ': v + ' + i).join() + '}');
             f(1); f(1); const o = f(2); ok &&= Object.keys(o).join() === names.join() && names.every((k, i) => o[k] === 2 + i); } ok",
    ]);
}

fn code_of(value: &JsValue) -> boa_gc::Gc<crate::vm::CodeBlock> {
    value
        .as_object()
        .expect("a function")
        .downcast_ref::<OrdinaryFunction>()
        .expect("an ordinary function")
        .code
        .clone()
}

/// The entries are made, and answer: two objects from one place have one shape.
#[test]
fn a_write_that_adds_is_cached() {
    let context = &mut Context::default();
    let mut run = |source: &str| {
        context
            .eval(Source::from_bytes(source))
            .expect("it does not throw")
    };
    let put = run("var put = function (o) { o.x = 1; return o; }; put({}); put({}); put");
    let entries = |value: &JsValue| code_of(value).ic[0].entries.borrow().len();
    assert_eq!(entries(&put), 1);
    // More kinds than there are places do not give up the cache.
    run("put({ a: 1 }); put({ b: 1 }); put({ c: 1 }); put({ d: 1 }); put({ e: 1 });");
    assert_eq!(entries(&put), 4);
    assert!(!code_of(&put).ic[0].megamorphic.get());
    // Objects that have the property come first.
    run("for (const k of 'abcd') put({ [k]: 1, x: 0 });");
    assert_eq!(entries(&put), 4);
    assert!(!code_of(&put).ic[0].megamorphic.get());
    run("put({ e: 1, x: 0 });");
    assert!(code_of(&put).ic[0].megamorphic.get());
    // Not where the write is no plain one.
    for other in [
        "put = function (o) { o.x = 1; return o; }; for (let i = 0; i < 3; i++) put(new Proxy({}, {})); put",
        "put = function (o) { o.x = 1; return o; }; for (let i = 0; i < 3; i++) put({ __proto__: new Proxy({}, {}) }); put",
        "put = function (o) { o.x = 1; return o; }; for (let i = 0; i < 3; i++) put(new Uint8Array(1)); put",
        "put = function (o) { o.x = 1; return o; }; for (let i = 0; i < 3; i++) put(i); put",
        "put = function (o) { o.x = 1; return o; }; put(Math); delete Math.x; put(Math); delete Math.x; put",
    ] {
        let put = run(other);
        assert_eq!(
            code_of(&put).ic[0]
                .entries
                .borrow()
                .iter()
                .filter(|entry| matches!(entry.holder, crate::vm::Holder::Added { .. }))
                .count(),
            0,
            "{other}"
        );
    }
}

/// The first names of a literal are in the object from the start.
#[test]
fn a_literal_starts_with_its_names() {
    let code = |source: &str| {
        let context = &mut Context::default();
        let script = Script::parse(Source::from_bytes(source), None, context).expect("it is right");
        let block = script.codeblock(context).expect("it compiles");
        assert!(
            block
                .constants
                .iter()
                .all(|constant| !matches!(constant, Constant::Keys(keys) if keys.len() == 0))
        );
        block.to_string()
    };
    let plain = code("({ a: 1, 'b c': 2, d() {} })");
    assert_eq!(plain.matches("InitializeOwnProperty").count(), 3, "{plain}");
    assert_eq!(
        plain.matches("DefineOwnPropertyByName").count(),
        0,
        "{plain}"
    );
    let mixed = code("({ a: 1, get b() { return 1; }, c: 2 })");
    assert_eq!(mixed.matches("InitializeOwnProperty").count(), 1, "{mixed}");
    assert_eq!(
        mixed.matches("DefineOwnPropertyByName").count(),
        1,
        "{mixed}"
    );
    let none = code("({ 0: 1 })");
    assert_eq!(none.matches("StoreEmptyObject").count(), 1, "{none}");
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

/// A program that adds properties to new objects of many kinds at a few places, and changes their prototypes in
/// between. Its value is a log of all that can be seen.
fn random_program(seed: u64) -> String {
    let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let strict = random.one_of(&["", "'use strict';"]);
    let mut program = format!(
        "(function () {{ {strict}
const log = [];
const top = {{}}, mid = {{ __proto__: top }}, low = {{ __proto__: mid }}, other = {{ y: 0 }};
class C {{ constructor(v) {{ this.x = v; this.y = v; this.z = v; }} }}
class D extends C {{ constructor(v) {{ super(v); this.w = v; }} }}
const make = [
    () => ({{}}), () => ({{ __proto__: low }}), () => ({{ __proto__: low, a: 1 }}), () => ({{ __proto__: mid }}),
    () => Object.create(null), () => Object.setPrototypeOf([], low), () => Object.setPrototypeOf(() => 1, low),
    () => new Proxy({{}}, {{}}), () => new Proxy({{ __proto__: low }}, {{}}), () => Object.preventExtensions({{ __proto__: low }}),
    () => ({{ __proto__: low, x: 5 }}), () => ({{ __proto__: other }}), () => ({{ x: 1, y: 2 }}), () => 7,
];
const see = o => {{
    if (typeof o !== 'object' && typeof o !== 'function') return String(o);
    return Reflect.ownKeys(o).filter(k => !['length', 'name'].includes(k)).map(k => {{
        const d = Reflect.getOwnPropertyDescriptor(o, k);
        return String(k) + ('value' in d ? ':' + d.value : '!') + (d.writable ? 'w' : '') + (d.enumerable ? 'e' : '');
    }}).join();
}};
const sites = [
    (o, v) => {{ o.x = v; }}, (o, v) => {{ o.y = v; }}, (o, v) => {{ o.x = v; o.y = v; }},
    (o, v) => {{ o.z = v; o.x = v; delete o.z; }}, (o, v) => {{ o.y = v; o.z = v; o.x = v; }},
];
const look = n => {{
    for (let i = 0; i < sites.length; i++) for (let j = 0; j < make.length; j++) {{
        let o; try {{ o = make[j](); sites[i](o, n); }} catch (e) {{ log.push(e.constructor.name); }}
        log.push(i + '/' + j + '=' + see(o));
    }}
    for (const K of [C, D]) try {{ log.push(see(new K(n))); }} catch (e) {{ log.push(e.constructor.name); }}
}};
look(0); look(1);
"
    );
    for step in 2..22 {
        let target = random.one_of(&[
            "top",
            "mid",
            "low",
            "low",
            "other",
            "C.prototype",
            "D.prototype",
            "Object.prototype",
        ]);
        let name = random.one_of(&["x", "x", "y", "z", "w"]);
        let change = match random.below(12) {
            0..=2 => format!("delete {target}.{name}"),
            3 => format!("{target}.{name} = 'n{step}'"),
            4 => format!("{target}.n{step} = 0"),
            5 | 6 => format!(
                "Object.defineProperty({target}, '{name}', {{ set(v) {{ log.push('s{step}:' + v); }}, configurable: true }})"
            ),
            7 => format!(
                "Object.defineProperty({target}, '{name}', {{ value: 'd{step}', writable: {}, configurable: true }})",
                random.below(2) == 0
            ),
            // A setter that makes the property on the object, or changes a prototype.
            8 => format!(
                "Object.defineProperty({target}, '{name}', {{ set(v) {{ {} }}, configurable: true }})",
                random.one_of(&[
                    "Object.defineProperty(this, 'x', { value: v, writable: true, enumerable: true, configurable: true });",
                    "delete low.x; delete mid.y; low.x = v;",
                    "delete top.x; delete Object.prototype.x; if (typeof this === 'object') Object.preventExtensions(this);",
                ])
            ),
            9 => format!(
                "Object.setPrototypeOf({}, {})",
                random.one_of(&["low", "mid", "C.prototype"]),
                random.one_of(&["top", "other", "null", "Object.prototype"])
            ),
            10 => format!(
                "Object.preventExtensions({})",
                random.one_of(&["low", "C.prototype", "other"])
            ),
            _ => format!(
                "Object.setPrototypeOf(mid, new Proxy({{}}, {{ set(t, k, v, r) {{ log.push('p{step}' + String(k)); \
                 return Reflect.set(t, k, v, r); }} }}))"
            ),
        };
        writeln!(
            program,
            "try {{ {change}; }} catch (e) {{ log.push('{step}!' + e.constructor.name); }} look({step}); look({step});"
        )
        .expect("a String takes any text");
    }
    program.push_str("return log.join(';'); })()");
    program
}

fn value_of(program: &str) -> String {
    let context = &mut Context::default();
    match context.eval(Source::from_bytes(program)) {
        Ok(value) => value.display().to_string(),
        Err(error) => error.to_string(),
    }
}

/// The caches change nothing that a program can see. With `ADDED_PROGRAMS=DIR` the programs and their values are
/// written there, to be run in another engine; `ADDED_COUNT` is how many.
#[test]
fn random_programs_give_the_same_values_without_the_caches() {
    let folder = std::env::var("ADDED_PROGRAMS").ok();
    let count = std::env::var("ADDED_COUNT")
        .ok()
        .and_then(|count| count.parse().ok())
        .unwrap_or(40);
    for seed in 0..count {
        let program = random_program(seed);
        let with = value_of(&program);
        SWITCHED_OFF.set(true);
        let without = value_of(&program);
        SWITCHED_OFF.set(false);
        assert!(with.len() > 1000, "seed {seed}: {with}");
        assert_eq!(with, without, "seed {seed}:\n{program}");
        if let Some(folder) = &folder {
            std::fs::write(format!("{folder}/{seed}.js"), &program).expect("the folder is there");
            std::fs::write(format!("{folder}/{seed}.txt"), &with).expect("the folder is there");
        }
    }
}
