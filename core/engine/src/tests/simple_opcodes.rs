//! The opcodes that run within the loop of the machine, each with operands that it takes itself and with
//! operands that it leaves to its handler. V8 gives the same answers.

use crate::{Context, JsValue, Source, js_string};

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
fn numbers_and_what_is_none() {
    all_true(&[
        "(function (a, b) { return a + b === 5 && a - b === -1 && a * b === 6; })(2, 3)",
        "(function (a, b) { return a + b === 2147483648 && -a - b - b === -2147483649; })(2147483647, 1)",
        "(function (a, b) { return a * b === 4611686014132420609; })(2147483647, 2147483647)",
        "(function (a, b) { return Object.is(a * b, -0) && Object.is(b * a, -0); })(0, -5)",
        "(function (a, b) { return a + b === 0.75 && a - b === 0.25 && a * b === 0.125; })(0.5, 0.25)",
        "(function (a, b) { return a + b === '12' && a - b === -1 && a * b === 2; })('1', 2)",
        "(function (a, b) { return a + b === 3n && a - b === -1n && a * b === 2n; })(1n, 2n)",
        "(function (a, b) { return a + b === '[object Object]1' && isNaN(a - b); })({}, 1)",
        "(function (a, b) { try { return a - b; } catch (e) { return e instanceof TypeError; } })(1n, 1)",
        "(function (a, b) { return (a & b) === 2 && (a | b) === 7 && (a ^ b) === 5; })(6, 3)",
        "(function (a, b) { return a << b === -8 && a >> b === -1 && 1 << 33 === 2; })(-1, 3)",
        "(function (a, b) { return (a & b) === 1 && (a | b) === 3 && a << b === 6; })(3.7, '1')",
        "(function (a) { a++; return a === 2147483648; })(2147483647)",
        "(function (a) { a--; return a === -2147483649; })(-2147483648)",
        "(function (a) { var b = a++; return b === 1 && a === 2 && a-- === 2 && a === 1; })('1')",
        "(function (a) { a++; return a === 2n; })(1n)",
        "(function (a) { a++; return a === 1.5; })(0.5)",
    ]);
}

#[test]
fn comparisons_and_jumps() {
    all_true(&[
        "(function (n) { var c = 0; for (var i = 0; i < n; i++) c++; for (i = 0; i <= n; i++) c++; return c === 21; })(10)",
        "(function (a) { return !(a < 1) && !(a <= 1) && !(1 < a) && a != a && a !== a; })(NaN)",
        "(function (a) { if (a < 1) return false; if (a <= 1) return false; return true; })(NaN)",
        "(function (a, b) { if (a < b) return false; if (!(b <= a)) return false; return true; })('b', 'a')",
        "(function (a) { if (!(a < 5)) return false; return a <= 4; })({ valueOf() { return 4; } })",
        "(function (a, b) { return a == b && a !== b && !(a === b) && !(a != b); })(1, '1')",
        "(function (a, b) { return a === b && a == b && !(a !== b); })(0, -0)",
        "(function (a, b) { return a === b && a !== b + 'c'; })('ab', 'ab')",
        "(function (a, b) { return a === b && !(a !== b); })(10n, 10n)",
        "(function (a, b) { return a !== b && a != b && a === a; })({}, {})",
        "(function () { var n = 0; for (var v of [0, -0, NaN, '', null, undefined, false, 0n]) { if (v) return false; if (!v) n++; n += v || 1; v && n.x.y; } return n === 16; })()",
        "(function () { for (var v of [1, -1, 0.5, 'a', {}, [], true, 1n, Symbol()]) { if (!v) return false; if ((v && 7) !== 7 || (v || 7) !== v) return false; } return true; })()",
        "(function (a = 3, b = 4) { return a === 3 && b === null; })(undefined, null)",
        "(function (a, b) { return (a ?? 1) === 1 && (b ?? 1) === 0 && a?.x.y === undefined; })(null, 0)",
    ]);
}

#[test]
fn arguments_registers_and_results() {
    all_true(&[
        "(function (a, b, c) { return a === 1 && b === undefined && c === undefined; })(1)",
        "(function (a) { return a === 1 && arguments.length === 3; })(1, 2, 3)",
        // The registers behind the arguments hold the promise of an async function.
        "(function () { var r = 0; (async function (a, b, c, d) { r = [a, b, c, d]; })(); return r.length === 4 && r.every(v => v === undefined); })()",
        "(function () { var a = [undefined, null, true, false, 0, 1, -7, 300, 70000]; return a.join() === ',,true,false,0,1,-7,300,70000'; })()",
        "(function (f) { return f(f(1, 2), f(3, f(4, 5))) === '1,2,3,4,5'; })((a, b) => a + ',' + b)",
        "(function () { var a = 1, b = 2; [a, b] = [b, a]; return a === 2 && b === 1; })()",
        "(function () { function F() { this.a = 1; return 5; } function G() { return { b: 2 }; } return new F().a === 1 && new G().b === 2; })()",
        "(function () { class A {} class B extends A { constructor() { return 1; } } try { new B(); } catch (e) { return e instanceof TypeError; } })()",
        "(function () { class A {} class B extends A { constructor() { } } try { new B(); } catch (e) { return e instanceof ReferenceError; } })()",
    ]);
}

#[test]
fn captured_variables() {
    all_true(&[
        "(function () { let a = 1; const f = () => a; a = 2; return f() === 2; })()",
        "(function () { const f = () => a; try { f(); } catch (e) { let r = e instanceof ReferenceError; return r; } let a = 1; })()",
        "(function () { const g = []; for (let i = 0; i < 3; i++) { const k = i * 2; g.push(() => i + k); } return g.map(f => f()).join() === '0,3,6'; })()",
        "(function (o) { let a = 1; with (o) { return (() => a)() === 7; } })({ a: 7 })",
        "(function () { let a = 1; function f(s) { eval(s); return (() => a)(); } return f('var a = 3') === 3; })()",
    ]);
}

/// The place of an error is the one of the opcode that threw, also after others that kept no place. (`b -= a`:
/// the compiler notes a place for an assignment, but none for `b - a`.)
#[test]
fn an_error_after_simple_opcodes_is_caught_and_placed() {
    let context = &mut Context::default();
    let source = "var r = '';\nfunction f(a) { var b = 1, c = b + 1; b = c;\n try { b = b - a; } catch (e) { r = b; }\n\
                  return b;\n}\nf(1n);\nr";
    let value = context.eval(Source::from_bytes(source));
    assert_eq!(value.expect("it is caught"), JsValue::new(2));

    let source = "function g(a) {\n  var b = 1;\n  b = b + 1;\n  b -= a;\n  return b;\n}\ng(1n)";
    let error = context
        .eval(Source::from_bytes(source))
        .expect_err("a number and a bigint");
    assert!(error.to_string().contains(":4:"), "{error}");
}

/// An object that only registers hold stays alive while the stack grows and moves.
#[test]
fn the_stack_moves_while_opcodes_run() {
    let context = &mut Context::default();
    let source = "function f(n, o) { return n === 0 ? o.a : f(n - 1, { a: o.a }); }\n\
                  f(300, { a: 'x' + 1 })";
    let value = context.eval(Source::from_bytes(source));
    assert_eq!(value.expect("it is right"), js_string!("x1").into());
}

/// `this` is made at its first use in a call and kept; the loop takes only the kept one.
#[test]
fn this_again_and_again() {
    all_true(&[
        "(function () { return this === this && this.a + this.a === 2; }).call({ a: 1 })",
        "(function () { return typeof this === 'object' && this === this; }).call(5)",
        "(function () { 'use strict'; return this === 5 && this === this; }).call(5)",
        "(function () { return this === globalThis && this === globalThis; })()",
        "(function () { 'use strict'; return this === undefined && this === undefined; })()",
        "(function () { var f = () => this.a + this.a; return f() + this.a + f() === 5; }).call({ a: 1 })",
        "(function () { class A {} class B extends A { constructor() { var n = 0; try { this; } catch (e) { n += e instanceof ReferenceError; } try { this; } catch (e) { n += e instanceof ReferenceError; } super(); this.n = n; this.same = this === this; } } var b = new B(); return b.n === 2 && b.same; })()",
        "(function () { var o = { f() { var t = this; return (function () { return this; }).call(1) != t && this === t; } }; return o.f(); })()",
        "(function () { function* g() { yield this.a; yield this.a; } return [...g.call({ a: 3 })].join() === '3,3'; })()",
    ]);
}

#[test]
fn elements_of_arrays_and_of_other_objects() {
    all_true(&[
        "(function (a) { var s = 0; for (var i = 0; i < 4; i++) s += a[i]; return s === 10; })([1, 2, 3, 4])",
        "(function (a) { var s = 0; for (var i = 0; i < 3; i++) s += a[i]; return s === 2.25; })([0.5, 0.75, 1])",
        "(function (a) { return a[0] === 'x' && a[1] === a && a[2] === undefined && a[3] === undefined; })((a => (a[1] = a, a))(['x', 0, undefined]))",
        "(function (a, i) { return a[i] === undefined && a[-i] === 2 && a['-1'] === undefined; })([1, 2], -1)",
        "(function (a, z, h, s) { return a[z] === 1 && a[h] === undefined && a[s] === 2 && a[1.0] === 2; })([1, 2], -0, 0.5, '1')",
        "(function (a) { a[-1] = 7; a[0.5] = 8; var i = -1, h = 0.5; return a[i] === 7 && a[h] === 8 && a.length === 1; })([1])",
        // A place without an element of its own asks the prototype.
        "(function (a, i) { Array.prototype[1] = 'p'; return a[i] === 'p' && a[i + 1] === 3; })([1, , 3], 1)",
        "(function (a, i) { Array.prototype[5] = 'p'; return a[i] === 'p'; })([1, 2], 5)",
        "(function (a, i) { delete a[i]; return a[i] === undefined && a[0] === 1; })([1, 2], 1)",
        "(function (a, i) { var n = 0; Object.defineProperty(a, 0, { get() { return ++n + this.length; } }); return a[i] === 3 && a[i] === 4; })([1, 2], 0)",
        "(function (a, i) { a[4000000000] = 1; return a[i] === 2 && a[4000000000] === 1; })([1, 2], 1)",
        "(function (a, i) { return a[i] === 2 && Object.freeze(a)[i] === 2; })([1, 2], 1)",
        "(function (a, i) { a.length = 1; return a[i] === undefined; })([1, 2], 1)",
        // Objects that are no arrays, and values that are no objects.
        "(function (s, i) { return s[i] === 'b' && s[i + 5] === undefined; })('abc', 1)",
        "(function (o, i) { return o[i] === 'one' && o[i + 1] === undefined; })({ 1: 'one' }, 1)",
        "(function (t, i) { return t[i] === 255 && t[i + 5] === undefined; })(new Uint8Array([1, -1]), 1)",
        "(function (a, b) { arguments[1] = 9; var i = 1; return arguments[i] === 9 && b === 9; })(1, 2)",
        "(function (p, i) { return p[i] === 'get 1'; })(new Proxy([1, 2], { get(t, k) { return 'get ' + k; } }), 1)",
        "(function (a, i) { return a[i] === 2 && a instanceof Array; })(new (class extends Array {})(1, 2), 1)",
        "(function (i) { try { null[i]; } catch (e) { return e instanceof TypeError; } })(1)",
        "(function (i) { Number.prototype[1] = 'n'; return (5)[i] === 'n'; })(1)",
        // The place where the element goes is the array or the index itself.
        "(function (a) { var i = 0; while (typeof a !== 'number') a = a[i]; return a === 6; })([[[6]]])",
        "(function (a, i) { i = a[i]; i = a[i]; return i === 0; })([1, 2, 0], 1)",
    ]);
}

#[test]
fn literals() {
    all_true(&[
        "(function () { var s = ''; for (var i = 0; i < 3; i++) s += 'ab'; return s === 'ababab'; })()",
        "(function () { var n = 0n; for (var i = 0; i < 3; i++) n += 12345678901234567890n; return n === 37037036703703703670n; })()",
        "(function () { var f = () => 'x' + '\\u{1F600}'; return f() + f() === 'x\\u{1F600}x\\u{1F600}'; })()",
    ]);
}
