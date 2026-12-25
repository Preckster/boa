//! A pattern as a parameter of `Function` and its kin, and numbers with a 0 in front and an exponent
//! (topic `function-patterns`, see `PRECK.md`). V8 gives the same answers.

use super::own_write::all_true;

#[test]
fn a_pattern_can_be_a_parameter_of_a_made_function() {
    all_true(&[
        "Function('{ h }', 'return h')({h: 1}) === 1",
        "Function('[h]', 'return h')([1]) === 1",
        "Function('{ a: b }', 'return b')({a: 3}) === 3",
        // Alone, after and before other parameters, and with no body.
        "new Function('a', '[b]', 'return a + b')(1, [2]) === 3 && Function('[a]', 'b', 'return a + b')([1], 2) === 3",
        "Function('a, {b}', 'return a + b')(1, {b: 2}) === 3 && Function('[a]', '')([1]) === undefined",
        "Function('{}', 'return 1')({}) === 1 && Function('[]', 'return 1')([]) === 1",
        // An object pattern that ends the text after a default, a rest, a key or a comma.
        "Function('{a = 1}', 'return a')({}) === 1 && Function('{...r}', 'return r.a')({a: 2}) === 2",
        "Function('{a: {b}}', 'return b')({a: {b: 3}}) === 3 && Function('{a,}', 'return a')({a: 4}) === 4",
        // With a default, nested, and as a rest.
        "Function('{a} = {a: 4}', 'return a')() === 4 && Function('[a] = [5]', 'return a')() === 5",
        "Function('{a: [b, {c}]}', 'return b + c')({a: [1, {c: 2}]}) === 3",
        "Function('...[a, b]', 'return a + b')(1, 2) === 3 && Function('...{length}', 'return length')(1, 2) === 2",
        // The other three kinds.
        "Object.getPrototypeOf(function* () {}).constructor('{a}', 'yield a')({a: 1}).next().value === 1",
        "Object.getPrototypeOf(async () => {}).constructor('[a]', 'return a')([1]) instanceof Promise",
        "Object.getPrototypeOf(async function* () {}).constructor('{a}', 'yield a')({a: 1}).next() instanceof Promise",
    ]);
}

#[test]
fn a_made_function_still_refuses_wrong_patterns() {
    all_true(&[
        "const wrong = (...of) => { try { Function(...of); return false; } catch (e) { return e instanceof SyntaxError; } }; \
         wrong('{', '') && wrong('[a', '') && wrong('{a} b', '') && wrong('[a] =', '') && wrong('[a]', '[a]', '') && wrong('{a}', '\"use strict\"')",
    ]);
}

#[test]
fn the_parameters_of_a_made_function_are_all_of_their_text() {
    all_true(&[
        // The text ends before a `)` or goes on after it, in all four kinds of function.
        "const kinds = [Function, function* () {}.constructor, (async () => {}).constructor, (async function* () {}).constructor]; \
         const wrong = (...of) => kinds.every((kind) => { try { kind(...of); return false; } catch (e) { return e instanceof SyntaxError; } }); \
         wrong('a) , b', 'return 1') && wrong('a)', 'return a') && wrong(')', 'return 1') && wrong('a', 'b)', '') \
         && wrong('...a)', '') && wrong('a b', '') && wrong('a;', '') && wrong('a}', '') && wrong('...a,', '') \
         && wrong('{a})', '') && wrong('a = 1)', '') && wrong('a,)', '') && wrong('/*', '*/){')",
        // A comma, comments and line breaks may end it.
        "Function('a,', 'return a')(1) === 1 && Function('a //', 'return a')(2) === 2",
        "Function('a /* x */\\n', 'return a')(3) === 3 && Function('a\\n\\n', 'return a')(4) === 4",
        "Function('', 'return 5')() === 5 && Function(' ', 'return 6')() === 6 && Function('\\n// x', 'return 7')() === 7",
    ]);
}

#[test]
fn a_number_with_a_0_in_front_has_an_exponent_only_if_it_is_decimal() {
    all_true(&[
        "const wrong = (text) => { try { eval(text); return false; } catch (e) { return e instanceof SyntaxError; } }; \
         ['00e0', '00E8', '0012E+7', '07e-1', '0o1e1', '0b1e1'].every(wrong)",
        // `0` itself, and a number with an 8 or a 9 after the 0, are decimal.
        "0e1 === 0 && 0E+1 === 0 && 08e1 === 80 && 019E-1 === 1.9 && 09.5e1 === 95 && 0x1e1 === 481",
        "00 === 0 && 0012 === 10 && 00.toString() === '0'",
    ]);
}
