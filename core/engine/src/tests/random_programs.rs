//! Faults that random programs found by comparing with other engines.

use crate::{TestAction, run_test_actions};
use indoc::indoc;

/// 13.4.2.1 and 13.4.3.1: a postfix operator gives `ToNumeric` of the old value.
#[test]
fn postfix_update_of_a_lexical_variable_gives_a_number() {
    run_test_actions([
        TestAction::assert("{ let a; Number.isNaN(a++) }"),
        TestAction::assert("{ let a = '5'; a++ === 5 && a === 6 }"),
        TestAction::assert("{ let a = null; a-- === 0 && a === -1 }"),
        TestAction::assert("(function (p) { return p--; })(true) === 1"),
        TestAction::assert(
            "{ let n = 0; let a = { valueOf() { n++; return 7; } }; a++ === 7 && a === 8 && n === 1 }",
        ),
    ]);
}

/// The same for a computed property of `super`.
#[test]
fn update_of_a_computed_super_property() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class A {}
            A.prototype.q = '3';
            class B extends A {
                post(k) { return [super[k]++, this[k]]; }
                pre(k) { return [++super[k], this[k]]; }
                down(k) { return [super[k]--, this[k]]; }
            }
            const same = (a, b) => a.length === b.length && a.every((v, i) => v === b[i]);
        "#}),
        TestAction::assert("same(new B().post('q'), [3, 4])"),
        TestAction::assert("same(new B().pre('q'), [4, 4])"),
        TestAction::assert("same(new B().down('q'), [3, 2])"),
    ]);
}

/// 14.15.3: what waits for the end of a `finally` block is not changed by what is thrown and
/// caught inside of it.
#[test]
fn a_catch_inside_finally_keeps_the_waiting_exception() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function caught(f) { try { f(); return 'no'; } catch (e) { return e; } }
            function inner() { try { throw 3; } catch (z) {} }
        "#}),
        TestAction::assert(
            "caught(() => { try { throw 1; } catch (e) { throw 2; } finally { inner(); } }) === 2",
        ),
        TestAction::assert(
            "caught(() => { try { throw 1; } catch (e) { throw 2; } finally { try { throw 3; } catch {} } }) === 2",
        ),
        TestAction::assert(indoc! {r#"
            function* g() {
                try { yield 1; } catch (e) { yield 'catch'; } finally { inner(); }
                return 'end';
            }
            const it = g();
            it.next();
            const r = it.return(7);
            r.value === 7 && r.done
        "#}),
        TestAction::assert(indoc! {r#"
            function* h() {
                try { throw 1; } catch (e) { throw 2; } finally { yield 'finally'; inner(); }
            }
            const i = h();
            i.next();
            caught(() => i.next()) === 2
        "#}),
    ]);
}

/// 14.15.3 and 14.10: the value of a `return` is not changed by what is thrown and caught inside
/// of the `finally` blocks on its way out, also where the throw leaves values on the stack (the
/// arguments of a call that was not made).
#[test]
fn a_catch_inside_finally_keeps_the_return_value() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function inner() { try { missing(1); } catch (z) {} }
            function direct() { try { return 1; } finally { try { missing(1); } catch (z) {} } }
            function nested() {
                try {
                    try { return 2; } finally { try { Math.max(9, missing); } catch (z) {} }
                } finally { inner(); try { missing(1); } catch (z) {} }
            }
            function fromCatch() {
                try { throw 1; } catch (e) { return 3; }
                finally { try { missing(1); } catch (z) {} }
            }
            function* generator() {
                try { return 4; } finally { try { missing(1); } catch (z) {} yield 'finally'; }
            }
        "#}),
        TestAction::assert("direct() === 1"),
        TestAction::assert("nested() === 2"),
        TestAction::assert("fromCatch() === 3"),
        TestAction::assert(indoc! {r#"
            const it = generator();
            it.next().value === 'finally' && it.next().value === 4
        "#}),
        // A `break` or `continue` in `finally` drops the value of the `return`.
        TestAction::assert(
            "(function () { for (;;) { try { return 5; } finally { break; } } })() === undefined",
        ),
        TestAction::assert(indoc! {r#"
            (function () {
                let n = 0;
                for (let i = 0; i < 3; i++) { try { return 6; } finally { n++; continue; } }
                return n;
            })() === 3
        "#}),
    ]);
}

/// 19.2.1.3: a variable that `eval` declares is created when the `eval` runs, and can be deleted.
#[test]
fn a_variable_of_eval_is_new_in_every_call() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var outside = 'global';
            function gone() {
                eval('var a = 4;');
                const deleted = delete a;
                return deleted + ' ' + typeof a;
            }
            function later(code) { eval(code); return typeof outside + ' ' + outside; }
            function before(code) { const t = typeof b; eval(code); return t + ' ' + typeof b; }
        "#}),
        TestAction::assert("gone() === 'true undefined'"),
        TestAction::assert("gone() === 'true undefined'"),
        TestAction::assert("later('var outside = 1') === 'number 1'"),
        TestAction::assert("later('') === 'string global'"),
        TestAction::assert("later('var outside') === 'undefined undefined'"),
        TestAction::assert("before('var b = 1') === 'undefined number'"),
        TestAction::assert("before('var b = 1') === 'undefined number'"),
        TestAction::assert("before('') === 'undefined undefined'"),
    ]);
}

/// The same while another call of the function is still running.
#[test]
fn a_variable_of_eval_is_not_in_an_older_call() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function f(depth) {
                if (depth === 0) { eval('var c = 1'); return String(delete c); }
                const inner = f(depth - 1);
                eval('');
                return inner + ' ' + typeof c;
            }
        "#}),
        TestAction::assert("f(1) === 'true undefined'"),
    ]);
}

/// The same for functions that `eval` declares, also the ones of Annex B.3.2.3 in a block.
#[test]
fn a_function_of_eval_is_new_in_every_call() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function declared() {
                eval('function d() {}');
                return (delete d) + ' ' + typeof d;
            }
        "#}),
        TestAction::assert("declared() === 'true undefined'"),
        TestAction::assert("declared() === 'true undefined'"),
        #[cfg(feature = "annex-b")]
        TestAction::run(indoc! {r#"
            function inBlock() {
                eval('{ function e() {} }');
                const t = typeof e;
                return t + ' ' + (delete e) + ' ' + typeof e;
            }
        "#}),
        #[cfg(feature = "annex-b")]
        TestAction::assert("inBlock() === 'function true undefined'"),
        #[cfg(feature = "annex-b")]
        TestAction::assert("inBlock() === 'function true undefined'"),
    ]);
}

/// 15.7.14: the computed name of a method is evaluated in the scope of the class, so what it uses
/// has to be there for it.
#[test]
fn a_computed_method_name_sees_the_bindings_around_the_class() {
    run_test_actions([
        TestAction::assert(indoc! {r#"
            (function () {
                let k = 'm';
                return (function () { class A { [k]() { return 1; } } return new A().m(); })();
            })() === 1
        "#}),
        TestAction::assert(indoc! {r#"
            (function () {
                let k = 'm';
                class A { static [(() => k)()]() { return 2; } }
                return A.m();
            })() === 2
        "#}),
        TestAction::assert(indoc! {r#"
            (function () {
                let k = 'm';
                const A = class { get [(function () { return k; })()]() { return 3; } };
                return new A().m;
            })() === 3
        "#}),
        // A function inside of the name that has scopes of its own.
        TestAction::assert(indoc! {r#"
            (function () {
                let k = 'm';
                return (function () {
                    let j = 'n';
                    class A {
                        [(function () { let z = k; return (() => z + j)(); })()]() { return 4; }
                    }
                    return new A().mn();
                })();
            })() === 4
        "#}),
    ]);
}

/// `using` and `await using` declare constants.
#[test]
fn a_name_of_using_cannot_be_written() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function refused(f) {
                try { f(); return false; } catch (e) { return e instanceof TypeError; }
            }
            var done = false;
        "#}),
        TestAction::assert("refused(() => { { using x = null; x = 1; } })"),
        TestAction::assert("refused(() => { { using x = null; (() => { x = 1; })(); } })"),
        TestAction::assert("refused(() => { switch (0) { case 0: { using x = null; x++; } } })"),
        TestAction::run(indoc! {r#"
            (async () => {
                { await using x = null; try { x = 1; } catch (e) { done = e instanceof TypeError; } }
            })();
        "#}),
        TestAction::inspect_context(|context| context.run_jobs().unwrap()),
        TestAction::assert("done"),
    ]);
}

/// Annex B.3.2.3: the variable for a function in a block is there also when the block never runs,
/// and a variable that is there already keeps its value.
#[cfg(feature = "annex-b")]
#[test]
fn a_block_function_of_eval_that_is_not_reached() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var e = 'global';
            function alone() { eval('if (false) { function e() {} }'); return typeof e; }
            function after() {
                eval('var e = 1');
                eval('if (false) { function e() {} }');
                return typeof e;
            }
        "#}),
        TestAction::assert("alone() === 'undefined'"),
        TestAction::assert("alone() === 'undefined'"),
        TestAction::assert("after() === 'number'"),
        TestAction::assert("after() === 'number'"),
    ]);
}

/// `continue` reaches a loop through every one of its labels.
#[test]
fn continue_reaches_a_loop_with_several_labels() {
    // `n` ends a loop that starts again instead of going on.
    run_test_actions([
        TestAction::assert_eq(
            "var n = 0; a: b: c: for (var i = 0; i < 3; i++) { if (++n > 9) break; continue a; } n",
            3,
        ),
        TestAction::assert_eq(
            "var n = 0; a: b: for (var i = 0; i < 3; i++) { for (;;) { if (++n > 9) break a; continue b; } } n",
            3,
        ),
        TestAction::assert_eq(
            "var n = 0; a: b: while (n < 3) { if (++n > 9) break; continue a; } n",
            3,
        ),
        TestAction::assert_eq(
            "var n = 0; a: b: do { if (++n > 9) break; continue a; } while (n < 3); n",
            3,
        ),
        TestAction::assert_eq(
            "var n = 0; a: b: for (var k in [1, 2, 3]) { if (++n > 9) break; continue a; } n",
            3,
        ),
        TestAction::assert_eq(
            "var n = 0; a: b: for (var v of [1, 2, 3]) { if (++n > 9) break; try { continue a; } finally {} } n",
            3,
        ),
    ]);
}
