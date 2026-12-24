//! Reads of properties of every kind: a read takes the value or the getter without a descriptor. V8 gives the
//! same answers.

use crate::{Context, Source};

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

#[test]
fn named_properties() {
    all_true(&[
        "(function (k) { var o = { a: 1, b: 2, c: 3 }; return o[k] === 2 && o['c'] === 3 && o[k + 'x'] === undefined; })('b')",
        "(function (k) { var o = { get b() { return this.a; }, a: 7 }; return o[k] === 7; })('b')",
        "(function (k) { var o = { a: 1, set b(v) {} }; return o[k] === undefined && k in o; })('b')",
        "(function (k) { var o = Object.defineProperty({}, k, { get: undefined, set: undefined }); return o[k] === undefined; })('b')",
        "(function (k) { var o = Object.defineProperty({}, k, { get: undefined, set: function () {} }); return o[k] === undefined; })('b')",
        "(function (k) { var o = Object.defineProperty({}, k, {}); return o[k] === undefined && k in o; })('b')",
        "(function (k) { var o = { [k]: 5 }; return o[k] === 5; })(Symbol())",
        "(function (k) { var o = { get [k]() { throw 5; } }; try { o[k]; } catch (e) { return e === 5; } })('b')",
        // The same place in the code, with what the first read left in the cache of it.
        "(function () { function f(o) { return o.b; } var o = { a: 1, b: 2 }, r = []; for (var i = 0; i < 4; i++) { r.push(f(o)); o.b++; } return r.join() === '2,3,4,5'; })()",
        "(function () { function f(o) { return o.b; } var o = { a: 1, get b() { return this.a++; } }, r = []; for (var i = 0; i < 4; i++) r.push(f(o)); return r.join() === '1,2,3,4'; })()",
        "(function () { function f(o) { return o.b; } var o = { a: 1, set b(v) {} }; for (var i = 0; i < 4; i++) if (f(o) !== undefined) return false; return true; })()",
    ]);
}

#[test]
fn properties_of_prototypes() {
    all_true(&[
        "(function (k) { var p = { x: 0, b: 2 }, o = Object.create(Object.create(p)); o.y = 1; return o[k] === 2; })('b')",
        "(function (k) { var p = { get b() { return this; } }, o = Object.create(p); return o[k] === o && p[k] === p; })('b')",
        "(function (k) { var p = { b: 2 }, o = Object.create(p, { b: { set: function () {} } }); return o[k] === undefined; })('b')",
        "(function (k) { return Object.create(null)[k] === undefined && Object.create({})[k] === undefined; })('b')",
        "(function (k) { var o = Object.create(new Proxy({}, { get: function (t, n, r) { return r === o ? n + '!' : 0; } })); return o[k] === 'b!'; })('b')",
        "(function (k) { var o = Object.create([4, 5, 6]); return o[k] === 5 && o.length === 3; })(1)",
        "(function (k) { var o = Object.create(new String('xyz')); return o[k] === 'y' && o.length === 3; })(1)",
        "(function (k) { var o = Object.create(new Uint8Array([4, 5])); return o[k] === 5 && o[7] === undefined; })(1)",
        "(function (k) { 'use strict'; Object.defineProperty(Number.prototype, k, { get: function () { return typeof this; } }); return (5)[k] === 'number'; })('b')",
        "(function (k) { return Reflect.get({ get b() { return this; } }, k, 5) instanceof Number; })('b')",
        "(function (k) { class A { get b() { return this.c; } } class B extends A { c = 9; d() { return super[k]; } } return new B().d() === 9; })('b')",
        "(function () { function f(o) { return o.b; } var p = { x: 0, b: 2 }, o = Object.create(p), r = []; for (var i = 0; i < 4; i++) { r.push(f(o)); p.b++; } return r.join() === '2,3,4,5'; })()",
    ]);
}

#[test]
fn elements() {
    all_true(&[
        "(function (k) { var o = { 0: 1, 1: 2 }; return o[k] === 2 && o[2] === undefined; })(1)",
        "(function (k) { var o = { 0: 1.5, 1: 2.5 }; return o[k] === 2.5 && o[2] === undefined; })(1)",
        "(function (k) { var o = { 0: 'a', 1: 'b' }; return o[k] === 'b' && o[2] === undefined; })(1)",
        "(function (k) { var o = { 5: 'a', 90000: 'b' }; return o[k] === 'b' && o[6] === undefined; })(90000)",
        "(function (k) { var o = { 5: 'a', get 90000() { return this[5]; }, set 7(v) {} }; return o[k] === 'a' && o[7] === undefined && o[5] === 'a'; })(90000)",
        "(function (k) { var o = Object.freeze({ 0: 'a', 1: 'b' }); return o[k] === 'b'; })(1)",
        "(function (k) { var o = Object.create({ get 1() { return this.a; } }); o.a = 3; return o[k] === 3; })(1)",
        "(function (k) { var a = [1, , 3]; Array.prototype[1] = 'p'; return a[k] === 'p' && a[2] === 3 && a[3] === undefined; })(1)",
        "(function (a, k) { a = 4; return arguments[k] === 4 && arguments[5] === undefined; })(3, 0)",
    ]);
}

/// Built-in functions that ask whether a property is there and read it in one go.
#[test]
fn reads_of_built_ins() {
    all_true(&[
        "[1, , 3].concat([4, , 6]).length === 6 && !(1 in [1, , 3].concat())",
        "(function () { var n = 0, a = [1, , 3]; a.forEach(function () { n++; }); return n === 2; })()",
        "(function () { var a = { length: 3, 0: 'a', get 2() { return 'c'; } }; return Array.prototype.map.call(a, function (v) { return v + v; }).join() === 'aa,,cc'; })()",
        "(function () { var a = { length: 2, set 1(v) {} }, n = 0; Array.prototype.forEach.call(a, function (v) { n += v === undefined ? 1 : 9; }); return n === 1; })()",
        "(function () { with ({ get b() { return 4; } }) { return b === 4; } })()",
    ]);
}
