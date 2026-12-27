//! A value goes straight into the register of its variable where the result of the assignment is not read, and
//! nothing that a script can see changes by it. V8 gives the same answers.

use crate::{Context, Script, Source};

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

/// How often the byte code of the function `f` of the script has the opcode.
fn count(source: &str, opcode: &str) -> usize {
    let context = &mut Context::default();
    context.set_late_functions(false);
    let script = Script::parse(Source::from_bytes(source), None, context).expect("it is right");
    let block = script.codeblock(context).expect("it compiles");
    let function = block
        .constants
        .iter()
        .find_map(|constant| match constant {
            crate::vm::Constant::Function(function) => Some(function.to_string()),
            _ => None,
        })
        .expect("there is a function");
    function
        .split_whitespace()
        .filter(|word| *word == opcode)
        .count()
}

#[test]
fn no_copy_where_the_result_is_not_read() {
    for source in [
        "function f() { var x = 1, y = 2; x = x ^ y; x = y * 2, y = x - 1; }",
        "function f() { let x = 1, y = 2; x ^= y; x += 5, y >>>= x; }",
        "function f() { var x = g(), y = x.a, z = y[x]; x = g(y), y = (z, x[z]); }",
        "function f() { var x = 1, y = 2; for (x = 0; x < 9; x++, y--) x < 3 && (y = x + 1); }",
        "function f() { var x = 1; x ? x = 2 : (x = x + 3); x = x ? 4 : 5; }",
        "function f() { var x = 1, y = 2; x || (x = y + 1), void (y = x < y); }",
        "function f() { var x = g(), i = 0, y = x[i]; x[i] = y; x[i + 1] = x, x.a = i; y = x.b; }",
        "function f() { var x = g(), i = 0; x.at(i); x[i](x); if (x) i = 1; }",
    ] {
        assert_eq!(count(source, "Move"), 0, "{source}");
    }
}

#[test]
fn a_copy_where_the_old_value_can_still_be_read() {
    for source in [
        "function f() { var x = 1; x = x && x + 1; }",
        "function f() { var x = 1; x = -x; }",
        "function f() { var x = 1; x = [x]; }",
        "function f() { var x = 1; x += (x = 5); }",
        "function f() { var x = 1, y; y = x = x + 1; }",
    ] {
        assert_ne!(count(source, "Move"), 0, "{source}");
    }
}

#[test]
fn the_old_value_stays_when_something_is_thrown() {
    all_true(&[
        "(function () { var x = 1; try { x = y; } catch { return x === 1; } let y; })()",
        "(function () { var x = 1; try { x = nowhere; } catch { return x === 1; } })()",
        "(function () { var x = 1; try { x = (() => { throw 0; })(); } catch { return x === 1; } })()",
        "(function () { var x = 1; try { x = new (function () { throw 0; }); } catch { return x === 1; } })()",
        "(function () { var x = 1; try { x = null.a; } catch { return x === 1; } })()",
        "(function () { var x = 1; try { x = ({ get a() { throw 0; } }).a; } catch { return x === 1; } })()",
        "(function () { var x = 1; try { x = x + Symbol(); } catch { return x === 1; } })()",
        "(function () { var x = 1n; try { x = x * 2; } catch { return x === 1n; } })()",
        "(function () { var x = 1n; try { x *= 2; } catch { return x === 1n; } })()",
        "(function () { var x = 1; try { x += Symbol(); } catch { return x === 1; } })()",
        "(function () { var x = Symbol(), y = x; try { x = -x; } catch { return x === y; } })()",
        "(function () { var x = Symbol(), y = x; try { x = ~x; } catch { return x === y; } })()",
        "(function () { var x = 1; try { x = [2, nowhere]; } catch { return x === 1; } })()",
        "(function () { var x = 1; try { x = { a: nowhere }; } catch { return x === 1; } })()",
        "(function () { var x = 1; try { x = 2 && nowhere; } catch { return x === 1; } })()",
        "(function () { var x = 1; try { x = 0 || nowhere; } catch { return x === 1; } })()",
        "(function () { var x = 1; try { x = x ? nowhere : 2; } catch { return x === 1; } })()",
        "(function () { var x = 1, y = 2; try { x = y && nowhere; } catch { return x === 1; } })()",
        "(function () { var x = 1, y = 0; try { x = y || nowhere; } catch { return x === 1; } })()",
        "(function () { var x = 1, y = null; try { x = y ?? nowhere; } catch { return x === 1; } })()",
        "(function () { var x = 1, y = 2; try { x = y ? [nowhere] : 3; } catch { return x === 1; } })()",
        "(function () { var x = 1, y = 0; try { x = y ? 3 : [nowhere]; } catch { return x === 1; } })()",
        "(function () { var x = 1, y = 2; try { x = (y++, [nowhere]); } catch { return x === 1; } })()",
        "(function () { var x = 1; try { x = (2, nowhere); } catch { return x === 1; } })()",
        "(function () { var x = 1; try { x = `${2}${Symbol()}`; } catch { return x === 1; } })()",
        "(function () { var x = Symbol(), y = x; try { x++; } catch { return x === y; } })()",
        "(function () { var x = 1; try { var x = nowhere; } catch { return x === 1; } })()",
        "(function () { var x = 1; try { var x = [nowhere]; } catch { return x === 1; } })()",
        "(function () { 'use strict'; var x = 1, o = Object.freeze({ p: 0 });
            try { x = o.p = 2; } catch { return x === 1; } })()",
    ]);
}

#[test]
fn the_value_is_the_one_of_the_moment() {
    all_true(&[
        "(function () { var x = 1; x = x + (x = 5); return x === 6; })()",
        "(function () { var x = 1; x += (x = 5); return x === 6; })()",
        "(function () { var x = 1; x += x++ + x; return x === 4; })()",
        "(function () { var x = 1; x = x++ + x; return x === 3; })()",
        "(function () { var x = 1; x = x++; return x === 1; })()",
        "(function () { var x = 1; x = ++x; return x === 2; })()",
        "(function () { var x = '5'; var y = x++; return x === 6 && y === 5; })()",
        "(function () { var x = '5'; x++; return x === 6; })()",
        "(function () { var x = '5'; x--, x; return x === 4; })()",
        "(function () { var x = 5n; x++; return x === 6n; })()",
        "(function () { var x = [7, 8, 9], i = 1; x = x[i]; return x === 8; })()",
        "(function () { var x = [0, 2, 9]; x = x[x[1]]; return x === 9; })()",
        "(function () { var x = [1, 2]; x = [x, x]; return x[0] === x[1] && x[0][1] === 2; })()",
        "(function () { var x = { a: 1 }; x = { b: x, c: x }; return x.b === x.c && x.b.a === 1; })()",
        "(function () { var x = 3; x = x && x + 1; return x === 4; })()",
        "(function () { var x = 3; x = (x = 0) || x; return x === 0; })()",
        "(function () { var x = 3; x = null ?? x; return x === 3; })()",
        "(function () { var x = 3; x = (x = 4) ? x : 9; return x === 4; })()",
        "(function () { var x = 3; x = (x = 4, x * x); return x === 16; })()",
        "(function () { var x = 3, y = 4; x = y, y = x; return x === 4 && y === 4; })()",
        "(function () { var x = 3, y = 4, z; z = x = y; return x === 4 && z === 4; })()",
        "(function () { var x = 3, y = (x = 8) + x; return y === 16; })()",
        "(function () { var x = 3; x = x - x; return x === 0 && 1 / x === Infinity; })()",
        "(function () { var x = 'a'; x += x + x; return x === 'aaa'; })()",
        "(function () { var x = { valueOf() { return 4; } }; x = 1 + x; return x === 5; })()",
        "(function (a) { a = a + 1; return arguments[0] === 2 && a === 2; })(1)",
        "(function (a) { arguments[0] = 7; a += 1; return arguments[0] === 8; })(1)",
        "(function (a) { 'use strict'; a = a + 1; return arguments[0] === 1 && a === 2; })(1)",
        "(function () { var x = 1; var g = () => x; x = x + 1; return g() === 2; })()",
        "(function () { var x = 1; eval('x = 5'); x = x + 1; return x === 6; })()",
        "(function () { var x = 1; with ({ x: 7 }) { x = x + 1; } return x === 1; })()",
        "(function () { let x = 1; { let x = 5; x = x + 1; } return x === 1; })()",
        "(function () { let s = ''; for (let i = 0; i < 3; i++) { let x = i; x = x * 2; s += x; } return s === '024'; })()",
        "(function () { function* g() { var x = 1; x = x + (yield x); x += yield x; return x; }
            var i = g(); i.next(); return i.next(5).value === 6 && i.next(4).value === 10; })()",
        "(function () { function* g() { var x = 1; x = yield x; return x; }
            var i = g(); i.next(); return i.next(5).value === 5; })()",
    ]);
}

#[test]
fn an_operand_is_the_one_of_the_moment() {
    all_true(&[
        "(function () { var x = [1, 2]; var y = x[x = 1]; return y === 2 && x === 1; })()",
        "(function () { var x = [1, 2]; x = x[(x = [5], 1)]; return x === 2; })()",
        "(function () { var x = [1, 2], i = 0; x[i] = i = 1; return x[0] === 1 && x[1] === 2 && i === 1; })()",
        "(function () { var x = [1, 2], y = x; x[0] = x = 7; return y[0] === 7 && x === 7; })()",
        "(function () { var x = {}, y = x; x.a = x = 7; return y.a === 7 && x === 7; })()",
        "(function () { var x = [], y = x; x[(x = 3, 0)] = 7; return y[0] === 7 && x === 3; })()",
        "(function () { var x = [], i = 0; x[i++] = i++; x[i] = i; return x[0] === 1 && x[2] === 2; })()",
        "(function () { var x = []; x[0] = x; return x[0] === x; })()",
        "(function () { var x = {}, n = 0, k = { toString() { n++; return 'a'; } };
            x[k] = 5; x[k] += 1; x[k]++; var y = x[k]; return n === 4 && y === 7 && typeof k === 'object'; })()",
        "(function () { var x = { a: 1 }, k = 'a'; x[k] += 1; return x.a === 2 && k === 'a'; })()",
        "(function () { var x = { a: 1 }, k = 1; x[k] = 2; x[k] += 1; return x[1] === 3 && k === 1; })()",
        "(function () { var x = { f() { return this === x; } }; return x.f() && x['f'](); })()",
        "(function () { var x = { f() { return this; } }, y = x; return x[(x = null, 'f')]() === y; })()",
        "(function () { var x = { f(a) { return this === y && a === 1; } }, y = x; return x.f(x = 1); })()",
        "(function () { var x = { f(a) { return this === y && a === 1; } }, y = x, k = 'f'; return x[k](x = 1); })()",
        "(function () { var x; try { x.f(); } catch (e) { return e instanceof TypeError; } })()",
        "(function () { var x, n = 0; try { x.a = n++; } catch (e) { return e instanceof TypeError && n === 1; } })()",
        "(function () { var x = 0, n = 0; if (x) n = 1; while (x) n = 2; return n === 0 && (x ? 1 : 2) === 2; })()",
        "(function () { 'use strict'; var x = Object.freeze([1]), i = 0;
            try { x[i] = 2; } catch (e) { return e instanceof TypeError && x[0] === 1; } })()",
        "(function () { function* g() { var x = [1], i = 0; x[i] = yield; return x[i]; }
            var i = g(); i.next(); return i.next(5).value === 5; })()",
        "eval('var x = []; x[0] = 5') === 5",
    ]);
}

#[test]
fn what_cannot_be_written_is_not_written() {
    all_true(&[
        "(function () { const x = 1; try { x = 2; } catch (e) { return e instanceof TypeError && x === 1; } })()",
        "(function () { const x = 1; try { x += 2; } catch (e) { return e instanceof TypeError && x === 1; } })()",
        "(function () { const x = 1; try { x++; } catch (e) { return e instanceof TypeError && x === 1; } })()",
        "(function () { const x = 1; var n = 0; try { x = n++; } catch { return n === 1; } })()",
        "(function g() { g = 1; return typeof g === 'function'; })()",
        "(function g() { g += 1; g++; return typeof g === 'function'; })()",
        "(function g() { 'use strict'; try { g = 1; } catch (e) { return e instanceof TypeError; } })()",
        "(function () { try { x += 1; } catch (e) { return e instanceof ReferenceError; } let x; })()",
        "(function () { try { let x = x + 1; } catch (e) { return e instanceof ReferenceError; } })()",
    ]);
}

#[test]
fn what_is_not_read_still_runs() {
    all_true(&[
        "(function () { var n = 0; (n++, n++), n++; return n === 3; })()",
        "(function () { var n = 0, f = () => ++n; f(), f() && f(), 0 || f(), null ?? f(); return n === 5; })()",
        "(function () { var n = 0, f = () => ++n; 0 && f(), 1 || f(), 1 ?? f(); return n === 0; })()",
        "(function () { var n = 0, f = () => ++n; n ? f() : (f(), f()); return n === 2; })()",
        "(function () { var n = 0; void n++; void (n = n + 4, 9); return n === 5; })()",
        "(function () { try { nowhere, 1; } catch (e) { return e instanceof ReferenceError; } })()",
        "(function () { try { void nowhere; } catch (e) { return e instanceof ReferenceError; } })()",
        "(function () { typeof nowhere, 1; return true; })()",
        "(function () { try { null.a, 1; } catch (e) { return e instanceof TypeError; } })()",
        "(function () { var n = 0; ({ get a() { n++; } }).a, 1; return n === 1; })()",
        "(function () { var n = 0; ({ valueOf() { n++; } }) + 1, 1; return n === 1; })()",
        "eval('var x = 1; x = x + 1, x * 3') === 6",
        "eval('var x = 1; x += 4') === 5",
        "eval('1 && 7') === 7 && eval('0 ? 1 : 8') === 8 && eval('void 1') === undefined",
    ]);
}

#[test]
fn a_var_begins_as_undefined() {
    all_true(&[
        "(function () { return x === undefined; var x = 1; })()",
        "(function (a, b) { var x, y; return x === undefined && y === undefined && a === 1; })(1, 2)",
        "(function (a = [1, 2][1] + 3) { var x, y; return x === undefined && y === undefined && a === 5; })()",
        "(function ({ a, b: [c] }) { var x, y; return x === undefined && y === undefined && c === 2; })({ a: 1, b: [2] })",
        "(function (a) { var a; return a === 1; })(1)",
        "(function (a = 4) { var a; return a === 4; })()",
        "(function f(n) { var x; if (x !== undefined) return false; x = n; return n === 0 || f(n - 1); })(5)",
        "(function () { var n = 0; for (var i = 0; i < 2; i++) { var x; if (x === 7) n++; x = 7; } return n === 1; })()",
        "(function () { function* g() { var x; yield x; x = 1; yield x; }
            var [a, b] = g(); return a === undefined && b === 1; })()",
        "(function () { var before = f; { function f() {} } return before === undefined && typeof f === 'function'; })()",
        "(function () { class A { static { var x; this.x = x === undefined; } } return A.x; })()",
    ]);
}

#[test]
fn a_long_row_of_commas_does_not_end_the_program() {
    let row = "x = x + 1, ".repeat(5_000);
    all_true(&[&format!(
        "(function () {{ var x = 0; {row} 0; return x === 5000; }})()"
    )]);
}
