//! A native function gets a few arguments without memory of their own, and more of them in a list (topic
//! `few-arguments`, see `PRECK.md`). The rows stand on both sides of the border. V8 gives the same answers.

use super::own_write::all_true;

#[test]
fn native_functions_get_all_arguments_in_order() {
    all_true(&[
        "Math.max() === -Infinity && Math.max(1) === 1 && Math.max(1, 2, 3, 4) === 4 && Math.max(1, 2, 3, 4, 5) === 5 && Math.max(6, 2, 3, 4, 5, 1) === 6",
        "String.fromCharCode() === '' && String.fromCharCode(97, 98, 99, 100) === 'abcd' && String.fromCharCode(97, 98, 99, 100, 101) === 'abcde'",
        "'x'.concat('a', 'b', 'c', 'd') === 'xabcd' && 'x'.concat('a', 'b', 'c', 'd', 'e') === 'xabcde'",
        "[].concat([1], 2, [3, 4], 5).join() === '1,2,3,4,5' && [].concat([1], 2, [3, 4], 5, [6]).join() === '1,2,3,4,5,6'",
        "const a = []; a.push() === 0 && a.push(1, 2, 3, 4) === 4 && a.push(5, 6, 7, 8, 9) === 9 && a.join('') === '123456789'",
        "[1, 2, 3].splice(1, 1).join() === '2' && (() => { const a = [1, 2, 3]; a.splice(1, 1, 7, 8, 9); return a.join(); })() === '1,7,8,9,3'",
        "Array.of(...Array(300).keys()).length === 300 && Math.max(...Array(300).keys()) === 299",
        "Math.max.apply(null, [1, 2, 3, 4]) === 4 && Math.max.call(null, 1, 2, 3, 4, 5) === 5 && Reflect.apply(Math.min, null, [3, 2, 1]) === 1",
    ]);
}

#[test]
fn native_constructors_get_all_arguments_in_order() {
    all_true(&[
        "new Array(1, 2, 3, 4).join() === '1,2,3,4' && new Array(1, 2, 3, 4, 5).join() === '1,2,3,4,5' && new Array(3).length === 3",
        "new Date(2020, 1, 2, 3).getHours() === 3 && new Date(2020, 1, 2, 3, 4, 5, 6).getMilliseconds() === 6",
        "class A extends Array {} const a = new A(1, 2, 3, 4), b = new A(1, 2, 3, 4, 5); a instanceof A && a.length === 4 && b.length === 5 && b[4] === 5",
        "new Function('a', 'b', 'c', 'return a + b + c')(1, 2, 3) === 6 && new Function('a', 'b', 'c', 'd', 'return a + b + c + d')(1, 2, 3, 4) === 10",
        "Reflect.construct(Array, [1, 2, 3, 4, 5]).length === 5 && Reflect.construct(Map, [[[1, 2]]], Map).get(1) === 2",
    ]);
}

#[test]
fn a_script_in_the_middle_of_a_native_call_leaves_the_arguments() {
    all_true(&[
        // The callback calls native functions itself, and throws.
        "const log = []; [3, 1, 2].forEach(function (x) { log.push(Math.max(x, this.y), [x].map((z) => z + 1)[0]); }, { y: 2 }); log.join() === '3,4,2,2,2,3'",
        "let e; const o = { valueOf() { throw new RangeError('stop'); } }; try { Math.max(1, o, { valueOf() { e = 'too far'; } }); } catch (x) { e = x; } e instanceof RangeError && Math.max(1, 2) === 2",
        "const o = { valueOf() { return Math.max(1, 2, 3, 4, 5); } }; Math.max(o, 1, { valueOf() { return Math.min(9, 8); } }) === 8",
        // An argument that only the call holds.
        "const r = [0].map(() => 0).concat([[1, 2]].map((x) => { let s = ''; for (let i = 0; i < 2000; i++) s += [i].concat([i]).length; return s.length + x.length; })); r[1] === 2002",
        "function f(n) { return n === 0 ? 0 : [n].map((x) => f(x - 1) + 1)[0]; } f(50) === 50",
        "eval() === undefined && eval('1 + 1', 2, 3, 4, 5) === 2 && (0, eval)('2 + 2', 1) === 4",
    ]);
}
