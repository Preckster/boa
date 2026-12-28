//! A small array that never leaves its function is not made: its elements are in registers. No script can tell.
//! V8 gives the same answers.

use crate::{Context, JsValue, Script, Source, vm::CodeBlock};
use std::fmt::Write;

/// Functions whose arrays are kept in registers, and what is true of them.
const KEPT: &[(&str, &str)] = &[
    (
        "function f(a, b) { var k; return k = [b, a], k[1 ^ 0] - k[1 & 2]; }",
        "f(7, 3) === 4",
    ),
    (
        "function f(a) { const k = [a, 2]; let l = [k[0]]; return k[1] + l[0]; }",
        "f(3) === 5",
    ),
    (
        "function f(a) { let k; k = ([a, a, a, a, a, 6]); return k[5] + k[0]; }",
        "f(3) === 9",
    ),
    (
        "function f(a) { k = [a]; var k; return k[0]; }",
        "f(3) === 3",
    ),
    ("function f(a) { var k = [a]; return 1; }", "f(3) === 1"),
    // Writes.
    (
        "function f(a) { var k = [a, 0]; k[1] = k[0] * 2; k[0] += 1; k[1]++; --k[0]; return k[0] + k[1]; }",
        "f(5) === 16",
    ),
    (
        "function f(a) { var k = [a, 0, 1]; k[0] ??= 4; k[1] ||= k[0]; k[2] &&= 9; return k[0] * 100 + k[1] * 10 + k[2]; }",
        "f(null) === 449 && f(2) === 229",
    ),
    (
        "function f() { var k = ['5'], x = k[0]++, y = ++k[0], z = k[0]--; return x + ',' + y + ',' + z + ',' + k[0]; }",
        "f() === '5,7,7,6'",
    ),
    (
        "function f(a) { var k = [0, 0], x = k[0] = k[1] = a; return x + k[0] + k[1]; }",
        "f(2) === 6",
    ),
    // The operand is the value from before.
    (
        "function f() { var k = [1, 2]; return k[0] + (k[0] = 5) + k[0]; }",
        "f() === 11",
    ),
    (
        "function f() { var k = [1]; return k[0] < (k[0] = 5); }",
        "f()",
    ),
    (
        "function f() { var k = [1]; k[0] += (k[0] = 5); return k[0]; }",
        "f() === 6",
    ),
    (
        "function f(o) { var k = [o]; k[0][(k[0] = 'a', 'b')] = 1; return k[0]; }",
        "var o = {}; f(o) === 'a' && o.b === 1",
    ),
    (
        "function f(g) { var k = [1]; return g(k[0], k[0] = 2, k[0]); }",
        "f((a, b, c) => a === 1 && b === 2 && c === 2)",
    ),
    // Statements around it.
    (
        "function f(n) { var k, s = 0; for (var i = 0; i < n; i++) { k = [i, s]; s = k[0] + k[1]; } return s; }",
        "f(5) === 10",
    ),
    (
        "function f(a, x) { var k; switch (k = [x], a) { case 1: return k[0]; case k[0]: return 'x'; } return -k[0]; }",
        "f(1, 5) === 5 && f(6, 6) === 'x' && f(3, 5) === -5",
    ),
    (
        "function f(x) { for (var k = [x, 0]; k[0] > 0; k[0]--) k[1] += k[0]; return k[1]; }",
        "f(4) === 10",
    ),
    (
        "function f(x) { for (let k = [x, 0]; ; k[0]--) { if (k[0] < 1) return k[1]; k[1] += k[0]; } }",
        "f(4) === 10",
    ),
    (
        "function f(x) { var k, s = 0; for (; k = [s], k[0] < x;) s = k[0] + 1; return k[0]; }",
        "f(4) === 4",
    ),
    (
        "function f(x) { var k, s = 0; while (k = [s], k[0] < x) s = k[0] + 1; return k[0]; }",
        "f(4) === 4",
    ),
    (
        "function f(a) { var k = [a]; l: for (;;) do { if (k[0]-- < 1) break l; } while (true); return k[0]; }",
        "f(3) === -1",
    ),
    (
        "function f(a) { let k; if (a) { k = [a]; return `${k[0]}!`; } return 'none'; }",
        "f(1) === '1!' && f(0) === 'none'",
    ),
    (
        "function f(o) { var k = [o]; var { a, b = k[0].c } = k[0]; return a + b; }",
        "f({ a: 1, c: 2 }) === 3",
    ),
    (
        "function f(a) { switch (a) { case 0: let k = [1]; return k[0]; case 1: return 2; } }",
        "f(0) === 1 && f(1) === 2",
    ),
    (
        "function f(n) { var k = [n]; if (n) f(n - 1); return k[0]; }",
        "f(3) === 3",
    ),
    (
        "function f(o) { var k = [o]; return { k: k[0], [k[0]]: 1, l() { return 2; } }; }",
        "f('x').k === 'x' && f('x').x === 1",
    ),
    // Only a call of the element hands the array on.
    (
        "function f(g, x) { var k = [g, x]; return (0, k[0])(k[1], new k[0](1) instanceof k[0]); }",
        "f(function (a, b) { 'use strict'; return this === undefined && a === 3 && b; }, 3)",
    ),
    (
        "function f(x) { var k = [x]; return k[0].at(1) + k[0][0] + k[0].length; }",
        "f('ab') === 'ba2'",
    ),
    // Exceptions.
    (
        "function f(g) { var k = [1, 2]; try { k[0] = g(); } catch { return k[0] + k[1]; } }",
        "f(() => { throw 0; }) === 3",
    ),
    (
        "function f(g) { var k = [1, 2]; try { k[0] += g(); } catch { return k[0] + k[1]; } }",
        "f(() => { throw 0; }) === 3",
    ),
    (
        "function f(g) { try { g(); } catch (e) { var k = [e]; return k[0]; } }",
        "f(() => { throw 4; }) === 4",
    ),
    (
        "function f(a) { var k = [a]; try { return k[0]; } finally { k[0] = 7; } }",
        "f(1) === 1",
    ),
    (
        "function f(g) { try { var k = [1, g(), 3]; return k[0]; } catch (e) { return e; } }",
        "f(() => { throw 4; }) === 4 && f(() => 0) === 1",
    ),
    // Generators.
    (
        "function* f(a) { var k = [a, yield 1]; k[0] += yield k[1]; return k[0]; }",
        "var g = f(1); g.next(); g.next(7).value === 7 && g.next(2).value === 3",
    ),
    (
        "function* f(a) { var k = [a]; try { yield k[0]; } finally { k[0]++; yield k[0]; } }",
        "var g = f(1); g.next(); g.return(9).value === 2 && g.next().value === 9",
    ),
    (
        "function* f(a) { var k = [a]; try { yield k[0]; } catch (e) { yield k[0] + e; } }",
        "var g = f(1); g.next(); g.throw(9).value === 10",
    ),
    // Nothing on `Array.prototype` is ever asked.
    (
        "function f() { var k = [1]; k[0] = k[0] + 1; return k[0]; }",
        "Object.defineProperty(Array.prototype, 0, { get() { return 'no'; }, set() { throw 0; } });
         Array.prototype[Symbol.iterator] = null; f() === 2",
    ),
    // `arguments` has only the parameters.
    (
        "function f(a) { var k = [a]; arguments[0] = 9; return k[0]; }",
        "f(1) === 1",
    ),
    // An index by a constant of a function around.
    (
        "var f = (function () { const C = 3; return function (a) { var k = [0, a]; return k[C ^ 2]; }; })();",
        "f(5) === 5",
    ),
    // The brackets of the other function are its own.
    (
        "function f(a) { var k = [a]; return (k => k[0])('ab') + k[0]; }",
        "f(1) === 'a1'",
    ),
];

/// Functions that need the array, and what is true of them.
const REAL: &[(&str, &str)] = &[
    (
        "function f() { var k = [1, 2]; return k; }",
        "f().length === 2 && f() !== f()",
    ),
    (
        "function f() { var k = [1, 2]; return k.length; }",
        "f() === 2",
    ),
    (
        "function f(i) { var k = [1, 2]; return k[i]; }",
        "f(1) === 2",
    ),
    ("function f() { var k = [1]; return k['0']; }", "f() === 1"),
    (
        "function f() { var k = [1]; k[1] = 2; return k[1]; }",
        "f() === 2",
    ),
    (
        "function f() { var k, l; l = k = [1]; l[0] = 2; return k[0]; }",
        "f() === 2",
    ),
    (
        "function f() { var k; return (k = [1]).length + k[0]; }",
        "f() === 2",
    ),
    (
        "function f() { var k = [1]; var k = 'ab'; return k[0]; }",
        "f() === 'a'",
    ),
    (
        "function f() { var k = [1]; delete k[0]; return k[0]; }",
        "f() === undefined",
    ),
    // Changed prototypes.
    (
        "function f() { var k = [1]; return k[1]; }",
        "Array.prototype[1] = 'p'; f() === 'p'",
    ),
    (
        "function f() { var k = [, 1]; return k[0]; }",
        "Array.prototype[0] = 'p'; f() === 'p'",
    ),
    (
        "function f() { var k = [1]; return k[-1]; }",
        "Array.prototype[-1] = 'p'; f() === 'p'",
    ),
    // Iterators.
    (
        "function f() { var k = [1, 2], s = 0; for (var x of k) s += x; return s; }",
        "Array.prototype[Symbol.iterator] = function* () { yield 40; }; f() === 40",
    ),
    (
        "function f() { var k = [1, 2]; var [a] = k; return a; }",
        "Array.prototype[Symbol.iterator] = function* () { yield 40; }; f() === 40",
    ),
    (
        "function f() { var k = [...'ab']; return k[0]; }",
        "String.prototype[Symbol.iterator] = function* () { yield 40; }; f() === 40",
    ),
    (
        "function f() { var k = [1]; for (k of ['ab']); return k[0]; }",
        "f() === 'a'",
    ),
    (
        "function f() { var k = [1]; for (k[0] of ['ab']); return k[0]; }",
        "f() === 'ab'",
    ),
    (
        "function f() { var k = [1]; [k[0]] = 'xy'; return k[0]; }",
        "f() === 'x'",
    ),
    // The array is `this`.
    (
        "function f(g) { var k = [g, 5]; return k[0](); }",
        "f(function () { return this[1]; }) === 5",
    ),
    (
        "function f(g) { var k = [g, 5]; return (k[0])(); }",
        "f(function () { return this[1]; }) === 5",
    ),
    (
        "function f(g) { var k = [g, 5]; return k[0]?.(); }",
        "f(function () { return this[1]; }) === 5",
    ),
    (
        "function f(g) { var k = [g, 5]; return k[0]``; }",
        "f(function () { return this[1]; }) === 5",
    ),
    // Closures.
    (
        "function f(a) { var k = [a]; return function () { return k[0]++ + k[0]; }; }",
        "var g = f(1); g() === 3 && g() === 5",
    ),
    (
        "function f() { var k = [1]; (() => { k[0] = 2; })(); return k[0]; }",
        "f() === 2",
    ),
    (
        "function f() { var k = [1]; class A { [k[0]]() { return 5; } } return new A()[1](); }",
        "f() === 5",
    ),
    (
        "function f() { let k = [1]; class A { a = k[0]; } k[0] = 2; return new A().a; }",
        "f() === 2",
    ),
    // `eval`, `with` and `arguments`.
    (
        "function f() { var k = [1]; eval('k = [2]'); return k[0]; }",
        "f() === 2",
    ),
    (
        "function f() { var k = [1]; return eval('k').length + k[0]; }",
        "f() === 2",
    ),
    (
        "function f(o) { var k = [1]; with (o) { return k[0]; } }",
        "f({ k: ['w'] }) === 'w' && f({}) === 1",
    ),
    (
        "function f(k) { k = [1]; k[0] = 2; return arguments[0]; }",
        "f(0)[0] === 2",
    ),
    (
        "function f() { var arguments = [3]; return arguments[0]; }",
        "f() === 3",
    ),
    // The literal may not have been evaluated.
    (
        "function f() { var k, r; try { k[0]; } catch (e) { r = e instanceof TypeError; } k = [1]; return r && k[0]; }",
        "f() === 1",
    ),
    (
        "function f(a) { var k; if (a) k = [1]; try { return k[0]; } catch { return 'none'; } }",
        "f(1) === 1 && f(0) === 'none'",
    ),
    (
        "function f(a) { var k; if (a); else k = [1]; try { return k[0]; } catch { return 'none'; } }",
        "f(0) === 1 && f(1) === 'none'",
    ),
    (
        "function f(a) { var k; a && (k = [1]); try { return k[0]; } catch { return 'none'; } }",
        "f(1) === 1 && f(0) === 'none'",
    ),
    (
        "function f(a) { var k; a && (k = [1], 0); try { return k[0]; } catch { return 'none'; } }",
        "f(1) === 1 && f(0) === 'none'",
    ),
    (
        "function f(a) { var k; a ? (k = [1], 0) : 0; try { return k[0]; } catch { return 'none'; } }",
        "f(1) === 1 && f(0) === 'none'",
    ),
    (
        "function f(a) { var k; a ? 0 : (k = [1], 0); try { return k[0]; } catch { return 'none'; } }",
        "f(0) === 1 && f(1) === 'none'",
    ),
    (
        "function f(a) { var k; a?.[k = [1], 0]; try { return k[0]; } catch { return 'none'; } }",
        "f(1) === 1 && f(null) === 'none'",
    ),
    (
        "function f(a) { var k; a ??= (k = [1], 0); try { return k[0]; } catch { return 'none'; } }",
        "f(null) === 1 && f(1) === 'none'",
    ),
    (
        "function f(a) { var k; var { b = (k = [1], 0) } = a; try { return k[0]; } catch { return 'none'; } }",
        "f({}) === 1 && f({ b: 1 }) === 'none'",
    ),
    (
        "function f(a) { var k, b; ({ b = (k = [1], 0) } = a); try { return k[0]; } catch { return 'none'; } }",
        "f({}) === 1 && f({ b: 1 }) === 'none'",
    ),
    (
        "function f(a) { var k; switch (a) { case 1: k = [1]; case 2: try { return k[0]; } catch { return 'none'; } } }",
        "f(1) === 1 && f(2) === 'none'",
    ),
    (
        "function f(a) { var k; switch (a) { case 1: case (k = [1], 2): } try { return k[0]; } catch { return 'none'; } }",
        "f(2) === 1 && f(1) === 'none'",
    ),
    (
        "function f(a) { var k; switch (a) { case 1: case (k = [1], 2): try { return k[0]; } catch { return 'none'; } } }",
        "f(2) === 1 && f(1) === 'none'",
    ),
    (
        "function f(a) { var k; l: { if (a) break l; k = [1]; } try { return k[0]; } catch { return 'none'; } }",
        "f(0) === 1 && f(1) === 'none'",
    ),
    (
        "function f(a) { var k; while (a) { k = [1]; a = 0; } try { return k[0]; } catch { return 'none'; } }",
        "f(1) === 1 && f(0) === 'none'",
    ),
    (
        "function f(a) { var k; for (; a; a = 0) k = [1]; try { return k[0]; } catch { return 'none'; } }",
        "f(1) === 1 && f(0) === 'none'",
    ),
    (
        "function f(a) { var k; for (;; k = [1]) { if (a) break; a = 1; } try { return k[0]; } catch { return 'none'; } }",
        "f(0) === 1 && f(1) === 'none'",
    ),
    (
        "function f(a) { var k; for (var x in a) k = [1]; try { return k[0]; } catch { return 'none'; } }",
        "f({ b: 1 }) === 1 && f({}) === 'none'",
    ),
    (
        "function f(a) { var k; for (var x of a) k = [1]; try { return k[0]; } catch { return 'none'; } }",
        "f('b') === 1 && f('') === 'none'",
    ),
    (
        "function f(a) { var k; do { if (a) continue; k = [1]; } while (false); try { return k[0]; } catch { return 'none'; } }",
        "f(0) === 1 && f(1) === 'none'",
    ),
    (
        "function f(a) { var k; do { if (a) break; } while (k = [1], false); try { return k[0]; } catch { return 'none'; } }",
        "f(0) === 1 && f(1) === 'none'",
    ),
    (
        "function f(g) { var k; try { g(); k = [1]; } catch {} try { return k[0]; } catch { return 'none'; } }",
        "f(() => 0) === 1 && f(() => { throw 0; }) === 'none'",
    ),
    (
        "function f(g) { var k; try { g(); } catch { k = [1]; } try { return k[0]; } catch { return 'none'; } }",
        "f(() => 0) === 'none' && f(() => { throw 0; }) === 1",
    ),
    (
        "function f(g) { var k; try { g(); k = [1]; } finally { try { return k[0]; } catch { return 'none'; } } }",
        "f(() => 0) === 1 && f(() => { throw 0; }) === 'none'",
    ),
    (
        "function* f() { var k; try { yield 1; k = [1]; } finally { try { yield k[0]; } catch { yield 'none'; } } }",
        "var g = f(); g.next(); g.return().value === 'none'",
    ),
    // An array that is made again and not to its end stays as it was.
    (
        "function f(g) { var k, r; for (var i = 0; i < 2; i++) try { k = [i, g(i)]; } catch { r = k[0]; } return r; }",
        "f(i => { if (i) throw 0; }) === 0",
    ),
    (
        "function f(g) { var k = [5, 6]; try { k = [7, g()]; } catch {} return k[0]; }",
        "f(() => { throw 0; }) === 5",
    ),
    (
        "function f() { var k; try { k = [k[0]]; } catch (e) { return e instanceof TypeError; } }",
        "f()",
    ),
    // Another variable of the same name.
    (
        "var f = function k() { k = [1]; return k[0]; };",
        "f() === undefined",
    ),
    (
        "function f() { try { k = [1]; k[0]; } catch (e) { return e instanceof ReferenceError; } let k; }",
        "f()",
    ),
    (
        "function f() { var k = [1]; { try { k[0]; } catch (e) { return e instanceof ReferenceError; } let k; } }",
        "f()",
    ),
    (
        "function f() { var k = [1]; switch (1) { case 0: let k; case 1: try { k[0]; } catch (e) { return e instanceof ReferenceError; } } }",
        "f()",
    ),
    (
        "function f() { var k = [1]; for (let k; ;) { try { k[0]; } catch (e) { return e instanceof TypeError; } } }",
        "f()",
    ),
    (
        "function f(a) { switch (a) { case 0: let k; return 0; case 1: try { k = [1]; return k[0]; } catch (e) { return e instanceof ReferenceError; } } }",
        "f(1) === true",
    ),
    (
        "var k = 'ab'; function f() { { let k = [1]; if (k[0] !== 1) return 0; } return k[0]; }",
        "f() === 'a'",
    ),
    (
        "var k = 'ab'; function f() { for (let k = [1]; ;) { if (k[0] !== 1) return 0; break; } return k[0]; }",
        "f() === 'a'",
    ),
    (
        "function f() { var k = [1]; { function k() {} } return typeof k[0]; }",
        "f() === 'undefined'",
    ),
    (
        "function f() { try { throw 'ab'; } catch (k) { var k = [1]; return k[0]; } }",
        "f() === 1",
    ),
    (
        "function f() { const k = 'ab'; try { k = [1]; } catch { return k[0]; } }",
        "f() === 'a'",
    ),
    // The name in the index is another one there.
    (
        "var f = (function () { const C = 1; return function () { var k = [1, 2]; { let C = 0; return k[C]; } }; })();",
        "f() === 1",
    ),
    (
        "var f = (function () { const C = 1; return function (C) { var k = [1, 2]; return k[C]; }; })();",
        "f(0) === 1",
    ),
    // Too many elements.
    (
        "function f() { var k = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]; return k[16]; }",
        "f() === 16",
    ),
];

/// How often the byte code of the script and its functions has an opcode that makes an array.
fn arrays(source: &str) -> usize {
    fn count(block: &CodeBlock) -> usize {
        let inside: usize = block
            .constants
            .iter()
            .map(|constant| match constant {
                crate::vm::Constant::Function(function) => count(function),
                _ => 0,
            })
            .sum();
        let here = block
            .to_string()
            .split_whitespace()
            .filter(|word| ["StoreSmallArray", "StoreNewArray"].contains(word))
            .count();
        inside + here
    }

    let context = &mut Context::default();
    context.set_late_functions(false);
    let script = Script::parse(Source::from_bytes(source), None, context).expect("it is right");
    count(&script.codeblock(context).expect("it compiles"))
}

/// Runs the functions and names each of which the condition is not true.
fn all_true(cases: &[(&str, &str)]) {
    let mut wrong = Vec::new();
    for (function, condition) in cases {
        for late in [true, false] {
            let context = &mut Context::default();
            context.set_late_functions(late);
            let source = format!("{function}\n{condition}");
            match context.eval(Source::from_bytes(&source)) {
                Ok(value) if value.as_boolean() == Some(true) => {}
                other => wrong.push(format!("{source}\n    {other:?}")),
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn arrays_that_stay_in_their_function_are_not_made() {
    let made: Vec<_> = KEPT
        .iter()
        .filter(|(function, _)| arrays(function) != 0)
        .collect();
    assert!(made.is_empty(), "{made:#?}");
    all_true(KEPT);
}

#[test]
fn all_others_are_made() {
    let not_made: Vec<_> = REAL
        .iter()
        .filter(|(function, _)| arrays(function) == 0)
        .collect();
    assert!(not_made.is_empty(), "{not_made:#?}");
    all_true(REAL);
}

#[test]
fn a_parameter_sees_the_variable_outside() {
    all_true(&[(
        "var k = ['out']; function f(a = k[0]) { var k = ['in']; return a + k[0]; }",
        "f() === 'outin'",
    )]);
}

#[test]
fn a_function_gets_no_more_than_64_registers_for_elements() {
    let sixteen = "a, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15";
    let many = |count: usize| {
        let mut arrays = String::new();
        for n in 0..count {
            write!(arrays, "var k{n} = [{sixteen}]; s += k{n}[0] + k{n}[15];").expect("a text");
        }
        format!("function f(a) {{ var s = 0; {arrays} return s; }}")
    };
    assert_eq!(arrays(&many(4)), 0);
    assert_eq!(arrays(&many(5)), 1);
    all_true(&[(&many(5), "f(2) === 85")]);
}

#[test]
fn an_async_function_keeps_its_elements_while_it_waits() {
    let context = &mut Context::default();
    let source = "var r; (async function (a) { var k = [a, await 2]; await 0; k[0] += k[1]; r = k[0]; })(1); 0";
    context.eval(Source::from_bytes(source)).expect("it runs");
    context.run_jobs().expect("they run");
    let result = context.eval(Source::from_bytes("r")).expect("it runs");
    assert_eq!(result, JsValue::new(3));
}

/// The elements are found by a collection as every other register is.
#[test]
fn a_collection_keeps_the_elements() {
    let context = &mut Context::default();
    let source = "function f() {
            var k = [{ a: 1 }, 'b' + Math.max(1, 2)];
            for (var i = 0, o; i < 200000; i++) o = { o };
            return k[0].a + k[1];
        }
        f() === '1b2'";
    let result = context.eval(Source::from_bytes(source)).expect("it runs");
    assert_eq!(result, JsValue::new(true));
}
