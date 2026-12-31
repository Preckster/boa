//! The short ways of `RegExp.prototype.test`, `Array.prototype.slice`, `ArraySpeciesCreate` and
//! `Object.keys` (topic `cheap-builtins`): where a script could see the steps, they are all still
//! taken.

use crate::{JsNativeErrorKind, TestAction, js_string, run_test_actions};

#[test]
fn test_of_an_unchanged_expression() {
    run_test_actions([
        TestAction::assert("/b+/.test('abbc')"),
        TestAction::assert("!/d/.test('abc')"),
        TestAction::assert("/é€/.test('é€')"),
        TestAction::run("const g = /a/g;"),
        TestAction::assert("g.test('aa') && g.lastIndex === 1"),
        TestAction::assert("g.test('aa') && g.lastIndex === 2"),
        TestAction::assert("!g.test('aa') && g.lastIndex === 0"),
        TestAction::run("const y = /a/y; y.lastIndex = 1;"),
        TestAction::assert("y.test('ba') && y.lastIndex === 2"),
        TestAction::run("const plain = /a/; plain.lastIndex = 5;"),
        TestAction::assert("plain.test('a') && plain.lastIndex === 5"),
        TestAction::run("let asked = 0; plain.lastIndex = { valueOf() { asked++; return 0; } };"),
        TestAction::assert("plain.test('a') && asked === 1"),
    ]);
}

#[test]
fn test_cannot_write_a_fixed_last_index() {
    run_test_actions([
        TestAction::run(
            "const r = /a/g; Object.defineProperty(r, 'lastIndex', { writable: false });",
        ),
        TestAction::assert_native_error(
            "r.test('a')",
            JsNativeErrorKind::Type,
            "cannot set non-writable property: lastIndex",
        ),
    ]);
}

#[test]
fn test_calls_another_exec() {
    run_test_actions([
        // An own one, one of the class, one of the prototype, and one behind a getter.
        TestAction::run("const own = /a/; own.exec = () => null;"),
        TestAction::assert("!own.test('a')"),
        TestAction::run("class R extends RegExp { exec(s) { return {}; } }"),
        TestAction::assert("new R('x').test('a')"),
        TestAction::run(
            "const exec = RegExp.prototype.exec; let calls = 0;
             RegExp.prototype.exec = function (s) { calls++; return exec.call(this, s); };",
        ),
        TestAction::assert("/a/.test('a') && calls === 1"),
        TestAction::run(
            "let reads = 0;
             Object.defineProperty(RegExp.prototype, 'exec', { get() { reads++; return exec; } });",
        ),
        TestAction::assert("/a/.test('a') && reads === 1"),
    ]);
}

#[test]
fn test_of_what_is_no_regular_expression() {
    run_test_actions([TestAction::assert_native_error(
        "RegExp.prototype.test.call({ exec: RegExp.prototype.exec }, 'a')",
        JsNativeErrorKind::Type,
        "RegExp.prototype.exec called with invalid value",
    )]);
}

#[test]
fn slice_of_an_unchanged_array() {
    run_test_actions([
        TestAction::assert_eq("[1, 2, 3, 4].slice(1).join()", js_string!("2,3,4")),
        TestAction::assert_eq("[1.5, 2, 3].slice(-2).join()", js_string!("2,3")),
        TestAction::assert_eq(
            "['a', {}, 3].slice(0, 2).join()",
            js_string!("a,[object Object]"),
        ),
        TestAction::assert_eq("[1, 2].slice(2, 1).length", 0),
        TestAction::run("const a = [1, 2]; const b = a.slice(); b.push(3); b[0] = 9;"),
        TestAction::assert("a.join() === '1,2' && b.join() === '9,2,3'"),
        TestAction::assert("Object.getPrototypeOf(b) === Array.prototype"),
    ]);
}

#[test]
fn slice_asks_the_prototypes_for_what_is_not_there() {
    run_test_actions([
        TestAction::run("Array.prototype[2] = 'p'; const a = [0, 1]; a.length = 4;"),
        TestAction::assert("a.slice().hasOwnProperty(2) && a.slice()[2] === 'p'"),
        TestAction::assert("!(3 in a.slice()) && a.slice().length === 4"),
        TestAction::assert("!(1 in [0, , 2].slice()) && [0, , 2].slice().length === 3"),
    ]);
}

#[test]
fn slice_of_an_array_that_its_argument_shortens() {
    run_test_actions([
        TestAction::run(
            "const a = [1, 2, 3]; const b = a.slice({ valueOf() { a.length = 1; return 0; } });",
        ),
        TestAction::assert("b.length === 3 && b[0] === 1 && !(1 in b)"),
    ]);
}

// Every way to say another species, for each of the built-ins that take the short way.
const METHODS: [&str; 3] = ["slice()", "concat()", "filter(() => true)"];

#[test]
fn another_species_of_the_array() {
    for method in METHODS {
        for change in [
            "a.constructor = S;",
            "Array.prototype.constructor = S;",
            "Object.defineProperty(Array, Symbol.species, { get() { return S; } });",
            "Object.defineProperty(Array, Symbol.species, { value: S });",
            "Object.setPrototypeOf(a, { __proto__: Array.prototype, constructor: S });",
        ] {
            run_test_actions([
                TestAction::run("class S extends Array {} const a = [1, 2];"),
                TestAction::run(change),
                TestAction::assert(format!("a.{method} instanceof S")),
            ]);
        }
    }
}

#[test]
fn getters_of_constructor_and_species_are_called() {
    for method in METHODS {
        run_test_actions([
            TestAction::run(
                "let calls = 0; const a = [1];
                 Object.defineProperty(Array.prototype, 'constructor', { get() { calls++; return Array; } });",
            ),
            TestAction::run(format!("a.{method};")),
            TestAction::assert_eq("calls", 1),
        ]);
        run_test_actions([
            TestAction::run(
                "let calls = 0; const a = [1];
                 Object.defineProperty(Array, Symbol.species, { get() { calls++; return undefined; } });",
            ),
            TestAction::run(format!("a.{method};")),
            TestAction::assert_eq("calls", 1),
        ]);
    }
}

#[test]
fn keys_of_an_ordinary_object() {
    run_test_actions([
        TestAction::run(
            "const o = { b: 1, 10: 2, a: 3, 2: 4, [Symbol()]: 5, get g() { throw 1; } };
             Object.defineProperty(o, 'hidden', { value: 6 });
             Object.defineProperty(o, 'a', { enumerable: false });",
        ),
        TestAction::assert_eq("Object.keys(o).join()", js_string!("2,10,b,g")),
        TestAction::run(
            "const many = {}; for (let i = 0; i < 2000; i++) many['k' + i] = i; delete many.k0;",
        ),
        TestAction::assert("Object.keys(many).length === 1999 && Object.keys(many)[0] === 'k1'"),
        TestAction::assert_eq("Object.keys([7, 8]).join()", js_string!("0,1")),
        // An element with a descriptor of its own, and a text, which lists in its own way.
        TestAction::run("const e = [1, 2]; Object.defineProperty(e, 0, { enumerable: false });"),
        TestAction::assert_eq("Object.keys(e).join()", js_string!("1")),
        TestAction::assert_eq("Object.keys('ab').join()", js_string!("0,1")),
        TestAction::assert_eq("Object.keys(new Int8Array(2)).join()", js_string!("0,1")),
    ]);
}

#[test]
fn in_with_a_name() {
    run_test_actions([
        TestAction::run(
            "const proto = { up: undefined, get g() { throw 1; } };
             const o = { __proto__: proto, own: 1 };
             const a = [1];",
        ),
        // Twice: the second question is answered from the remembered place.
        TestAction::assert("['own', 'up', 'g', 'toString'].every(k => k in o && k in o)"),
        TestAction::assert("!('no' in o) && !('no' in o)"),
        TestAction::assert("'0' in a && !('1' in a) && 'length' in a && '0' in 'x'.split('')"),
        TestAction::run("delete proto.up; o.late = 1;"),
        TestAction::assert("!('up' in o) && 'late' in o"),
        TestAction::assert("'0' in new Int8Array(1) && !('-0' in new Int8Array(1))"),
    ]);
}

#[test]
fn in_asks_a_proxy() {
    run_test_actions([
        TestAction::run(
            "let asked = 0;
             const p = new Proxy({}, { has() { asked++; return true; } });
             const below = { __proto__: p };",
        ),
        TestAction::assert("'a' in p && 'a' in below && asked === 2"),
    ]);
}

#[test]
fn keys_asks_a_proxy() {
    run_test_actions([
        TestAction::run(
            "let log = '';
             const p = new Proxy({ a: 1 }, {
                 ownKeys(t) { log += 'k'; return Reflect.ownKeys(t); },
                 getOwnPropertyDescriptor(t, k) { log += 'd'; return Reflect.getOwnPropertyDescriptor(t, k); },
             });",
        ),
        TestAction::assert("Object.keys(p).join() === 'a' && log === 'kd'"),
    ]);
}
