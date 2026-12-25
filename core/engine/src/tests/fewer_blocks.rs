//! Lists of parameters, short numbers, mapped `arguments` and calls through a proxy ask for no memory that they
//! do not keep (topic `fewer-blocks`, see `PRECK.md`). The rows stand on both sides of each border. V8 gives the
//! same answers.

use super::own_write::all_true;

#[test]
fn numbers_on_both_sides_of_nine_digits() {
    all_true(&[
        "0 === 1 - 1 && 7 + 3 === 10 && 10 === 5 * 2 && 105 === 21 * 5 && 1000000 === 1e6",
        "123456789 === 12345678 * 10 + 9 && 999999999 + 1 === 1000000000 && 1234567890 === 123456789 * 10",
        "2147483647 === 2 ** 31 - 1 && 2147483648 === 2 ** 31 && 12345678901234567890 === 12345678901234567000",
        "1_000 === 1000 && 123456789_0 === 1234567890 && 12_3456789 === 123456789 && 1_2.5 === 12.5",
        "10n === BigInt('10') && 0n === BigInt(0) && 1234567890n === BigInt('1234567890') && 123456789n === BigInt(123456789)",
        "1.5 === 3 / 2 && 1. === 1 && 0.5 === 1 / 2 && .5 === 1 / 2 && 100.25 === 401 / 4 && 123456789.5 === 246913579 / 2",
        "1e3 === 1000 && 12E-1 === 1.2 && 0e5 === 0 && 5e+2 === 500 && 1..toString() === '1' && 1.0.toFixed(1) === '1.0'",
        "0x1F === 31 && 0b11 === 3 && 0o17 === 15 && 017 === 15 && 019 === 19 && 08.5 === 8.5 && 00 === 0",
        "'3a 3$ 3_ 0a 12px 123456789x 1__0 0_1 1_ 01n 1n2 1e 1.a'.split(' ').every((s) => { try { eval(s); return false; } catch (e) { return e instanceof SyntaxError; } })",
        "[1,2,30].length === 3 && eval('7') === 7 && eval('70') === 70 && eval('0') === 0 && 3 in [1, 2, 3, 4]",
    ]);
}

#[test]
fn lists_of_parameters() {
    all_true(&[
        // The last of two equal names counts, in a short list and in a long one.
        "Function('a', 'a', 'return a')(1, 2) === 2 && Function('a', 'b', 'a', 'return a + b')(1, 2, 3) === 5",
        "Function('a,b,c,d,e,f,g,h,a', 'return a')(1, 2, 3, 4, 5, 6, 7, 8, 9) === 9 && Function('a,b,c,d,e,f,g,a', 'return a')(1, 2, 3, 4, 5, 6, 7, 8) === 8",
        "['a, a', 'a, b, a', 'a, b, c, d, e, f, g, a', 'a, b, c, d, e, f, g, h, a', 'a, [a]', '{ a }, a', 'a, ...a'].every((p) => { try { eval(`(function (${p}) { 'use strict'; })`); return false; } catch (e) { return e instanceof SyntaxError; } })",
        "['a, a', 'a, b, a', '[a], a', 'a = 1, a', 'a, b, c, d, e, f, g, h, a'].every((p) => { try { eval(`((${p}) => 1)`); return false; } catch (e) { return e instanceof SyntaxError; } })",
        "['function f(a) { let a; }', '(function (a) { let a; })', 'function f(eval) { \"use strict\"; }', '(function (x, arguments) { \"use strict\"; })'].every((s) => { try { eval(s); return false; } catch (e) { return e instanceof SyntaxError; } })",
        "(function (arguments) { return arguments; })(5) === 5 && (function (a, arguments) { return arguments; })(5, 6) === 6",
        // Where the rest begins depends on the number of parameters, which a constructor sets by itself.
        "const C = class { constructor(a, b, ...rest) { this.all = [a, b, rest.length, ...rest].join(); } }; new C(1, 2, 3, 4).all === '1,2,2,3,4' && new C(1, 2).all === '1,2,0' && new C(1).all === '1,,0'",
        "const f = function (a, b, ...rest) { return [a, b, rest.length, ...rest].join(); }; f(1, 2, 3, 4) === '1,2,2,3,4' && f(1, 2) === '1,2,0' && f(1) === '1,,0'",
        "((a, b, c) => 1).length === 3 && ((a, b = 1, c) => 1).length === 1 && ((a, ...b) => 1).length === 1 && (({ a }, [b]) => 1).length === 2",
    ]);
}

#[test]
fn mapped_arguments_follow_their_parameters() {
    all_true(&[
        "(function (a, b) { arguments[0] = 7; b = 8; return a === 7 && arguments[1] === 8 && arguments.length === 2; })(1, 2)",
        "(function (a, a, b) { arguments[0] = 7; const same = a === 2; arguments[1] = 9; return same && a === 9 && b === 3; })(1, 2, 3)",
        "(function (a, b) { b = 5; return arguments.length === 1 && arguments[1] === undefined && a === 1; })(1)",
        "(function (a) { const set = () => { a = 4; }; set(); return arguments[0] === 4; })(1)",
        "(function (a) { 'use strict'; arguments[0] = 7; return a === 1; })(1) && (function (a, b = 2) { arguments[0] = 7; return a === 1; })(1)",
        "(function (a) { eval('var x = 1; a = 6'); return arguments[0] === 6 && x === 1; })(1)",
        "(() => { const o = { m(a) { a = 3; return arguments[0] === 3; }, *g(a) { a = 3; yield arguments[0]; } }; return o.m(1) && o.g(1).next().value === 3; })()",
    ]);
}

#[test]
fn a_proxy_gives_all_arguments_to_its_trap() {
    all_true(&[
        "const p = new Proxy(function () {}, { apply: (t, self, list) => list }); [0, 1, 4, 5, 9].every((n) => { const list = p(...Array(n).keys()); return Array.isArray(list) && list.length === n && list.every((x, i) => x === i); })",
        "const p = new Proxy(function () {}, { construct: (t, list, target) => ({ list, target }) }); [0, 1, 4, 5, 9].every((n) => { const made = new p(...Array(n).keys()); return made.target === p && made.list.length === n && made.list.every((x, i) => x === i); })",
        "const p = new Proxy(Math.max, { apply(t, self, list) { list.push(100); return Reflect.apply(t, self, list); } }); p(1, 2) === 100 && p.call(null, 1, 2, 3, 4, 500) === 500",
    ]);
}
