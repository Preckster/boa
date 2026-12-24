//! Names that a direct `eval` declares, beside a `let`, a `const`, a parameter or a `catch`
//! parameter of the same name. Every expected answer is what V8 gives.

use crate::{TestAction, run_test_actions};

/// Runs each case as a script of its own, and compares its `var result` afterwards, so that its
/// `let` and `const` are those of the global scope.
fn assert_each_script_leaves(cases: &[(&str, &str)]) {
    for (script, expected) in cases {
        run_test_actions([
            TestAction::run(*script),
            TestAction::assert(format!("String(result) === {expected:?}")),
        ]);
    }
}

/// Runs each script on its own and compares `String` of what it gives.
fn assert_each_gives(cases: &[(&str, &str)]) {
    for (script, expected) in cases {
        run_test_actions([TestAction::assert(format!(
            "String((0, eval)({script:?})) === {expected:?}"
        ))]);
    }
}

/// A variable of an `eval` of an earlier call is not there in the next one: the name stands for
/// the `let`, the parameter or the `catch` parameter around the function, and not for what is
/// further out.
#[test]
fn a_deleted_variable_of_eval_hides_nothing_between_it_and_the_function() {
    assert_each_gives(&[
        (
            r"(function () { var a = 'outer', R = []; { let a = 1; var g = function () { R.push(eval('a')); eval('var a') }; g(); g() } return R.join() })()",
            "1,1",
        ),
        (
            r"(function () { var a = 'outer', R = []; function f(a = 1) { R.push(eval('a')); eval('var a') } f(); f(); return R.join() })()",
            "1,1",
        ),
        (
            r"(function () { var a = 'outer', R = []; try { throw 1 } catch (a) { var g = function () { R.push(eval('a')); eval('var a') }; g(); g() } return R.join() })()",
            "1,1",
        ),
        (
            r"(function () { var a = 'outer', R = []; { let a = 1; var g = function () { R.push(eval('a = 5')); eval('var a') }; g(); g(); R.push(a) } return R.concat(a).join() })()",
            "5,5,5,outer",
        ),
        (
            r"(function () { var a = 'outer', R = []; { let a = 1; var g = function () { eval('var a = 2; delete a'); R.push(eval('a'), eval('typeof a'), eval('delete a')) }; g() } return R.join() })()",
            "1,number,false",
        ),
        (
            r"(function () { var a = 'outer', R = []; { let a = 1; (function (s) { eval(s); var g = function (t) { eval(t); R.push(eval('a')) }; g('var a = 3'); g('') })('') } return R.join() })()",
            "3,1",
        ),
        (
            r"(function () { var R = []; function o(s) { eval(s); return function (t) { eval(t); return eval('a') } } var a = 'global'; R.push(o('var a = 1')('var a = 2'), o('')('')); return R.join() })()",
            "2,global",
        ),
        (
            r"var o = { a: 'with' }; var R = []; { let a = 1; with (o) { var g = function () { R.push(eval('a')); eval('var a') } } g(); g() } R.join()",
            "with,with",
        ),
        (
            r"var o = { a: 'with' }; var R = []; with (o) { { let b = 1; var g = function () { R.push(eval('a')); eval('var a') } } } g(); g(); R.join()",
            "with,with",
        ),
        (
            r"var o = { a: 'with' }; var R = []; with (o) { { let a = 1; var g = function () { R.push(eval('a')); eval('var a') } } } g(); g(); R.join()",
            "1,1",
        ),
    ]);
}

/// A `let` or a `const` of the global scope is not a property of the global object.
#[test]
fn a_deleted_variable_of_eval_can_stand_for_a_global_name() {
    assert_each_script_leaves(&[
        (
            r"let a = 'let'; var f = function () { var r = eval('a'); eval('var a'); return r }; var result = [f(), f()].join(); result",
            "let,let",
        ),
        (
            r"let a = 'let'; var f = function () { var r = () => a; return r() }; var g = function (s) { eval(s); return eval('(() => a)()') }; var result = [g('var a = 1'), g('')].join(); result",
            "1,let",
        ),
        (
            r"const k = 1; var f = function (d) { if (d) eval('var k = 2'); eval('k = 3') }; f(1); var result; try { f(0); result = 'silent' } catch (e) { result = e.name + k } result",
            "TypeError1",
        ),
    ]);
}

/// Code that was compiled after an `eval` declared a `var` takes the name for that variable. In a
/// call that does not have it, the name stands for the `const`.
#[test]
fn a_const_is_not_written_where_a_variable_of_eval_is_missing() {
    assert_each_gives(&[
        (
            r"var r; for (const c of [1]) { (() => c); var f = function (d) { if (d) eval('var c = 2'); eval('c = 3') }; f(1); try { f(0); r = 'silent' + c } catch (e) { r = e.name + c } } r",
            "TypeError1",
        ),
        (
            r"var r; for (const c of [1]) { (() => c); var f = function (d) { if (d) eval('var c = 2'); eval('c += 3') }; f(1); try { f(0); r = 'silent' + c } catch (e) { r = e.name + c } } r",
            "TypeError1",
        ),
        (
            r"var r; for (const c of [1]) { (() => c); var f = function (d) { if (d) eval('var c = 2'); eval('c++') }; f(1); try { f(0); r = 'silent' + c } catch (e) { r = e.name + c } } r",
            "TypeError1",
        ),
        (
            r"var r; for (const c of [1]) { (() => c); var f = function (d) { if (d) eval('var c = 2'); eval('--c') }; f(1); try { f(0); r = 'silent' + c } catch (e) { r = e.name + c } } r",
            "TypeError1",
        ),
        (
            r"var r; for (const c of [1]) { (() => c); var f = function (d) { if (d) eval('var c = 2'); eval('c ||= 3, c &&= 4') }; f(1); try { f(0); r = 'silent' + c } catch (e) { r = e.name + c } } r",
            "TypeError1",
        ),
        (
            r"var r; for (const c of [1]) { (() => c); var f = function (d) { if (d) eval('var c = 2'); eval('[c] = [3]') }; f(1); try { f(0); r = 'silent' + c } catch (e) { r = e.name + c } } r",
            "TypeError1",
        ),
        (
            r"var r; for (const c of [1]) { (() => c); var f = function (d) { if (d) eval('var c = 2'); eval('({ c } = { c: 3 })') }; f(1); try { f(0); r = 'silent' + c } catch (e) { r = e.name + c } } r",
            "TypeError1",
        ),
        (
            r"var r; for (const c of [1]) { (() => c); var f = function (d) { if (d) eval('var c = 2'); eval('for (c of [3]);') }; f(1); try { f(0); r = 'silent' + c } catch (e) { r = e.name + c } } r",
            "TypeError1",
        ),
        (
            r"var r; for (const c of [1]) { (() => c); var f = function (d) { if (d) eval('var c = 2'); eval('for (c in { z: 1 });') }; f(1); try { f(0); r = 'silent' + c } catch (e) { r = e.name + c } } r",
            "TypeError1",
        ),
        (
            r"var r; for (const c of [1]) { (() => c); var f = function (d) { if (d) eval('var c = 2'); eval('c = (0, 3)') }; f(1); try { f(0); r = 'silent' + c } catch (e) { r = e.name + c } } r",
            "TypeError1",
        ),
        (
            r"var r; { const c = 1; var f = function (d) { if (d) eval('var c = 2'); return eval('(function () { c = 3 })') }; var w = f(1); w = f(0); try { w(); r = 'silent' } catch (e) { r = e.name + c } } r",
            "TypeError1",
        ),
        (
            r"var R = []; (function g(d) { if (d === 1) eval('var g = 2'); eval('g = 3'); R.push(typeof g); if (d === 1) g0(0) }); var g0 = function g(d) { if (d) eval('var g = 2'); eval('g = 3'); return typeof g }; [g0(1), g0(0)].join()",
            "number,function",
        ),
        (
            r"var R = []; (function g(d) { if (d === 1) eval('var g = 2'); eval('g += 3'); R.push(typeof g); if (d === 1) g0(0) }); var g0 = function g(d) { if (d) eval('var g = 2'); eval('g += 3'); return typeof g }; [g0(1), g0(0)].join()",
            "number,function",
        ),
        (
            r"var R = []; (function g(d) { if (d === 1) eval('var g = 2'); eval('g++'); R.push(typeof g); if (d === 1) g0(0) }); var g0 = function g(d) { if (d) eval('var g = 2'); eval('g++'); return typeof g }; [g0(1), g0(0)].join()",
            "number,function",
        ),
        (
            r"var R = []; (function g(d) { if (d === 1) eval('var g = 2'); eval('[g] = [3]'); R.push(typeof g); if (d === 1) g0(0) }); var g0 = function g(d) { if (d) eval('var g = 2'); eval('[g] = [3]'); return typeof g }; [g0(1), g0(0)].join()",
            "number,function",
        ),
        (
            r#"var g0 = function g(d) { if (d) eval('var g = 2'); return eval('(function () { "use strict"; g = 3 })') }; g0(1); try { g0(0)(); 'silent' } catch (e) { e.name }"#,
            "TypeError",
        ),
    ]);
}

/// B.3.4: only where the parameter is a plain name. A function is declared in the function around
/// the `catch`, not in the parameter.
#[test]
fn a_var_of_eval_may_have_the_name_of_a_catch_parameter() {
    assert_each_gives(&[
        (
            r"try { throw 1 } catch (c) { eval('function c() {}'); typeof c }",
            "number",
        ),
        (
            r"(function () { var r; try { throw 1 } catch (c) { eval('function c() {}'); r = c } return [r, typeof c] })().join()",
            "1,function",
        ),
        (
            r"(function () { var r; try { throw 1 } catch (c) { eval('var c = 2'); r = c } return [r, typeof c, c] })().join()",
            "2,undefined,",
        ),
        (
            r"(function () { var r; try { throw 1 } catch (c) { eval('for (var c of [3]);'); r = c } return [r, typeof c, c] })().join()",
            "3,undefined,",
        ),
        (
            r"(function () { var r; try { throw 1 } catch (c) { eval('for (var c in { z: 1 });'); r = c } return [r, typeof c, c] })().join()",
            "z,undefined,",
        ),
        (
            r"(function () { var r; try { throw 1 } catch (c) { eval('{ function c() {} }'); r = c } return [r, typeof c] })().join()",
            "1,function",
        ),
        (
            r"var r; try { throw 1 } catch (c) { eval('var c = 2'); r = c } [r, typeof c, c].join()",
            "2,undefined,",
        ),
        (
            r"(function () { try { throw [1] } catch ([c]) { try { eval('var c') } catch (e) { return e.name } } })()",
            "SyntaxError",
        ),
        (
            r"(function () { try { throw [1] } catch ([c]) { try { eval('function c() {}') } catch (e) { return e.name } } })()",
            "SyntaxError",
        ),
        (
            r"(function () { try { throw 1 } catch (c) { let d; try { eval('var d') } catch (e) { return e.name } } })()",
            "SyntaxError",
        ),
    ]);
}

/// A block that a closure keeps and a suspended generator or async function are not on the stack
/// when the `eval` declares its variable.
#[test]
fn an_environment_that_was_off_the_stack_sees_a_later_evals_variable() {
    assert_each_gives(&[
        (
            r"var x = 'global'; (function () { let x = 1; return (function m(s) { function* g() { yield; yield x } var i = g(); i.next(); eval(s); return i.next().value })('var x = 5') })()",
            "5",
        ),
        (
            r"var x = 'global'; (function () { let x = 1; return (function m(s) { function* g() { { let q = 0; (() => q); yield; yield x + q } } var i = g(); i.next(); eval(s); return i.next().value })('var x = 5') })()",
            "5",
        ),
        (
            r"var x = 'global'; (function () { let x = 1; return (function m(s) { var h; { let q = 0; h = () => q + x } eval(s); return h() })('var x = 5') })()",
            "5",
        ),
        (
            r"var x = 'global'; (function () { let x = 1; return (function m(s) { var h; { let q = 0; h = () => () => q + x } eval(s); return h()() })('var x = 5') })()",
            "5",
        ),
        (
            r"var x = 'global'; (function () { let x = 1; return (function m(s) { var h; for (let q of [0]) { h = function () { return q + x } } eval(s); return h() })('var x = 5') })()",
            "5",
        ),
        (
            r"var x = 'global'; (function () { let x = 1; return (function m(s) { var h; { let q = 0; h = function () { x = 9; return q } } eval(s); h(); return x })('var x = 5') })()",
            "9",
        ),
        (
            r"var x = 'global'; (function () { let x = 1; return (function m(s) { var h; { let q = 0; h = function () { return q + [delete x, typeof x] } } eval(s); return h() })('var x = 5') })()",
            "0true,number",
        ),
        (
            r"var x = 'global'; (function () { let x = 1; return (function m(s) { var h; { let q = 0; h = function () { return new function () { this.v = q + x } } } eval(s); return h().v })('var x = 5') })()",
            "5",
        ),
        (
            r"var x = 'global'; (function () { let x = 1; return (function m(s) { var h; { let q = 0; h = function () { this.v = q + x } } eval(s); return new h().v })('var x = 5') })()",
            "5",
        ),
        (
            r"var x = 'global'; (function () { let x = 1; return (function m(s) { var H; { let q = 0; H = class { v = q + x } } eval(s); return new H().v })('var x = 5') })()",
            "5",
        ),
        (
            r"var x = 'global'; (function () { let x = 1; return (function m(s) { var h; { let q = 0; h = function* () { yield q + x } } eval(s); return h().next().value })('var x = 5') })()",
            "5",
        ),
    ]);
}

/// A lexical name that a `var` declares too is an error in the functions of an `eval` as well.
#[test]
fn a_name_declared_twice_in_a_function_of_an_eval() {
    assert_each_gives(&[
        (
            r#"try { eval("(function () { let a; var a })"); 'accepted' } catch (e) { e.name }"#,
            "SyntaxError",
        ),
        (
            r#"try { eval("(() => { const a = 1; var a })"); 'accepted' } catch (e) { e.name }"#,
            "SyntaxError",
        ),
        (
            r#"try { eval("({ m() { let a; var a } })"); 'accepted' } catch (e) { e.name }"#,
            "SyntaxError",
        ),
        (
            r#"try { eval("(async function* () { let a; var a })"); 'accepted' } catch (e) { e.name }"#,
            "SyntaxError",
        ),
        (
            r#"try { eval("new Function('let a; var a')"); 'accepted' } catch (e) { e.name }"#,
            "SyntaxError",
        ),
    ]);
}
