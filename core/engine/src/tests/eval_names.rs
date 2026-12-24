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

/// A `const` of the global scope is not a property of the global object.
#[test]
fn a_const_of_a_script_is_not_written_through_a_global_name() {
    assert_each_script_leaves(&[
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
