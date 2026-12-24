//! A write with a receiver of its own (`super.x = v`, `Reflect.set`) looks the property up on one object
//! and writes to another. The inline cache of a write is looked up by the shape of the first, so it must not
//! hold or give a data slot then (topic `super-write`, see `PRECK.md`). Every script writes at one place
//! more than once, with objects that differ.

use super::own_write::all_true;

#[test]
fn the_receiver_gets_the_value_also_after_a_write_to_the_object_itself() {
    all_true(&[
        // `this` is the object of the lookup in one call and its prototype in the next.
        r#"const p = { x: 1 }, c = { __proto__: p }; const h = { __proto__: c, set(v) { super.x = v; } }; for (let i = 0; i < 4; i++) { h.set.call(c, i); h.set.call(p, i + 5); } p.x === 8 && c.x === 3"#,
        // The same, with the other one first.
        r#"const p = { x: 1 }, c = { __proto__: p }; const h = { __proto__: c, set(v) { super.x = v; } }; for (let i = 0; i < 4; i++) { h.set.call(p, i + 5); h.set.call(c, i); } p.x === 8 && c.x === 3"#,
        // An object that is in no relation to the one of the lookup.
        r#"const c = { x: 1 }, o = { x: 2 }; const h = { __proto__: c, set(v) { super.x = v; } }; h.set.call(c, 10); h.set.call(o, 20); h.set.call(o, 21); c.x === 10 && o.x === 21"#,
        // An object without the property gets one of its own.
        r#"const c = { x: 1 }; const h = { __proto__: c, set(v) { super.x = v; } }; const all = [c, {}, {}, { y: 0 }]; for (let i = 0; i < 4; i++) h.set.call(all[i], i); c.x === 0 && all.every((o, i) => Object.hasOwn(o, 'x') && o.x === i)"#,
        // In a class, `this` is an instance and the lookup starts at the prototype of the parent.
        r#"class A {} A.prototype.x = 1; class B extends A { set(v) { super.x = v; } } const all = [new B(), new B(), new B()]; all.forEach((b, i) => b.set(i + 2)); A.prototype.x === 1 && all.every((b, i) => b.x === i + 2)"#,
    ]);
}

#[test]
fn a_property_that_no_object_on_the_way_has() {
    all_true(&[
        // The last object of the lookup is `this` in the first call: the slot is one of its storage, and not
        // of the storage of the object at which the lookup started.
        r#"const end = Object.create(null); const mid = { __proto__: end, a: 1 }; const h = { __proto__: mid, set(v) { super.y = v; } }; h.set.call(end, 1); h.set.call(mid, 2); end.y === 1 && mid.y === 2 && mid.a === 1"#,
        r#"const end = Object.create(null); end.b = 0; const mid = { __proto__: end }; const h = { __proto__: mid, set(v) { super.y = v; } }; const o = { a: 1 }; h.set.call(end, 1); h.set.call(o, 2); h.set.call(mid, 3); end.y === 1 && end.b === 0 && o.y === 2 && o.a === 1 && mid.y === 3"#,
    ]);
}

#[test]
fn a_proxy_at_which_the_lookup_starts() {
    all_true(&[
        // The proxy's target as `this`.
        r#"const p = { x: 1 }, px = new Proxy(p, {}); const home = { __proto__: px, set(v) { super.x = v; } }; for (let i = 10; i < 14; i++) home.set.call(p, i); p.x === 13"#,
        // And then the proxy itself.
        r#"const p = { x: 1 }, px = new Proxy(p, {}); const home = { __proto__: px, set(v) { super.x = v; } }; home.set.call(p, 2); home.set.call(px, 3); home.set.call(px, 4); p.x === 4 && Object.keys(p).join() === 'x'"#,
        // A trap sees every write.
        r#"const seen = []; const px = new Proxy({ x: 1 }, { set(t, k, v, r) { seen.push(v); return Reflect.set(t, k, v, r); } }); const home = { __proto__: px, set(v) { super.x = v; } }; const o = {}; home.set.call(o, 1); home.set.call(o, 2); home.set.call(px, 3); seen.join() === '1,2,3' && o.x === 2"#,
    ]);
}

#[test]
fn reflect_set_with_a_receiver() {
    all_true(&[
        r#"const t = { a: 1 }, one = { a: 0 }, two = {}; const ok = []; for (const r of [t, one, two, t, one]) ok.push(Reflect.set(t, 'a', ok.length + 2, r)); ok.every(x => x) && t.a === 5 && one.a === 6 && two.a === 4"#,
        r#"const p = { a: 1 }, c = { __proto__: p }, o = {}; for (let i = 0; i < 4; i++) { Reflect.set(c, 'a', i, c); Reflect.set(c, 'a', i + 5, o); } c.a === 3 && o.a === 8 && p.a === 1"#,
        r#"let got = []; const t = { set a(v) { got.push(this.n + v); } }; for (const n of [1, 2, 3]) Reflect.set(t, 'a', 10, { n }); got.join() === '11,12,13'"#,
        r#"const t = { a: 1 }, r = Object.freeze({ a: 0 }); !Reflect.set(t, 'a', 2, r) && !Reflect.set(t, 'a', 3, 5) && r.a === 0 && t.a === 1"#,
    ]);
}

#[test]
fn setters_on_the_way_get_the_receiver() {
    all_true(&[
        // A setter of the object of the lookup, of its prototype, and further up.
        r#"const got = []; const c = { set x(v) { got.push(this.n + v); } }; const h = { __proto__: c, set(v) { super.x = v; } }; for (const o of [{ n: 1 }, { n: 2 }, c, { n: 4 }]) { o.n ??= 3; h.set.call(o, 10); } got.join() === '11,12,13,14'"#,
        r#"const got = []; class A { set x(v) { got.push(this.n + v); } } class M extends A {} class B extends M { set(v) { super.x = v; } } for (const n of [1, 2, 3]) { const b = new B(); b.n = n; b.set(10); } got.join() === '11,12,13'"#,
        r#"const got = []; class Z { set x(v) { got.push(this.n + v); } } class A extends Z {} class M extends A {} class B extends M { set(v) { super.x = v; } } for (const n of [1, 2, 3]) { const b = new B(); b.n = n; b.set(10); } got.join() === '11,12,13'"#,
        // A setter gets a primitive `this` as it is.
        r#"const got = []; class A { set x(v) { got.push(typeof this); } } class B extends A { set(v) { super.x = v; } } for (const t of [5, 6, 'a']) B.prototype.set.call(t, 1); got.join() === 'number,number,string'"#,
    ]);
}

#[test]
fn a_setter_that_changes_the_object_of_the_lookup() {
    all_true(&[
        // It deletes a property before its own, so its slot moves.
        r#"let n = 0; const c = { a: 0, set x(v) { n += v; delete c.a; } }; const h = { __proto__: c, set(v) { super.x = v; } }; for (let i = 0; i < 3; i++) h.set.call({}, 1); n === 3"#,
        // And another function is at the old place.
        r#"let n = 0, bad = 0; const c = { a: 0, set x(v) { n += v; delete c.a; }, y(v) { bad++; } }; const h = { __proto__: c, set(v) { super.x = v; } }; for (let i = 0; i < 3; i++) h.set.call({}, 1); n === 3 && bad === 0"#,
        r#"let n = 0, bad = 0; class A { first() {} set x(v) { n += v; delete A.prototype.first; } last() { bad++; } } class B extends A { set(v) { super.x = v; } } const b = new B(); for (let i = 0; i < 3; i++) b.set(1); n === 3 && bad === 0"#,
        // It turns itself into a data property.
        r#"const c = { set x(v) { Object.defineProperty(c, 'x', { value: 0, writable: true, configurable: true, enumerable: true }); } }; const h = { __proto__: c, set(v) { super.x = v; } }; const o = {}; for (let i = 0; i < 3; i++) h.set.call(o, i); o.x === 2 && c.x === 0"#,
        // The same without `super`.
        r#"let n = 0; const o = { a: 0, set x(v) { n += v; delete this.a; } }; for (let i = 0; i < 3; i++) o.x = 1; n === 3"#,
        r#"let n = 0, bad = 0; const o = { a: 0, set x(v) { n += v; delete this.a; }, y(v) { bad++; } }; for (let i = 0; i < 3; i++) o.x = 1; n === 3 && bad === 0"#,
        // A setter of the prototype that changes the prototype of the object.
        r#"let n = 0, m = 0, bad = 0; const b = { y: 0, z(v) { bad++; }, set x(v) { m += v; } }; const a = { set x(v) { n += v; Object.setPrototypeOf(o, b); } }; const o = { __proto__: a }; for (let i = 0; i < 3; i++) o.x = 1; n === 1 && m === 2 && bad === 0"#,
        // A setter that adds to the object.
        r#"let n = 0; const c = { a: 0, set x(v) { n += v; c['k' + n] = 1; } }; const h = { __proto__: c, set(v) { super.x = v; } }; for (let i = 0; i < 4; i++) h.set.call({}, 1); n === 4"#,
    ]);
}

#[test]
fn an_accessor_without_a_setter_and_a_property_that_is_not_writable_refuse() {
    all_true(&[
        // The setter goes away between two writes at the same place: the shape stays the same.
        r#"class A { get x() { return 1; } set x(v) {} } class B extends A { set(v) { super.x = v; } } const b = new B(); b.set(2); b.set(3); Object.defineProperty(A.prototype, 'x', { set: undefined }); let e; try { b.set(4); } catch (t) { e = t; } e instanceof TypeError"#,
        r#"class A { put(o, v) { o.x = v; } } const o = { get x() { return 1; }, set x(v) {} }; const a = new A(); a.put(o, 2); a.put(o, 3); Object.defineProperty(o, 'x', { set: undefined }); let e; try { a.put(o, 4); } catch (t) { e = t; } e instanceof TypeError"#,
        r#"const o = { get x() { return 1; }, set x(v) {} }; const put = v => { o.x = v; return o.x; }; put(2); put(3); Object.defineProperty(o, 'x', { set: undefined }); put(4) === 1"#,
        // Read-only on the way: nothing is written, strict code throws.
        r#"const p = Object.defineProperty({}, 'x', { value: 1 }); class A {} Object.setPrototypeOf(A.prototype, p); class B extends A { set(v) { super.x = v; } } let n = 0; for (const b of [new B(), new B()]) { try { b.set(2); } catch (t) { n += t instanceof TypeError; } } n === 2 && p.x === 1"#,
        r#"const c = { x: 1 }; const h = { __proto__: c, set(v) { super.x = v; } }; h.set.call(c, 2); const o = Object.freeze({ x: 0 }); h.set.call(o, 3); h.set.call(o, 4); o.x === 0 && c.x === 2"#,
        // `this` is a primitive.
        r#"class A {} A.prototype.x = 1; class B extends A { set(v) { super.x = v; } } let n = 0; for (const t of [5, 5]) { try { B.prototype.set.call(t, 2); } catch (e) { n += e instanceof TypeError; } } n === 2 && A.prototype.x === 1"#,
    ]);
}
