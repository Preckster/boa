//! A handler puts the value stack back to the height that it had when its `try` began.
//!
//! Every round of these loops leaves nine or more values on the stack if nothing drops them. The
//! limit of the stack (10,240 values) is checked at a call, so the loops make one after the
//! handler: without it a full stack goes unnoticed until the frame returns and drops the values.

use crate::{Context, TestAction, js_string, run_test_actions};
use indoc::indoc;

#[test]
fn a_catch_drops_the_values_of_a_call_that_was_not_made() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function inTheSameFrame() {
                let kept = 'kept', n = 0;
                for (let i = 0; i < 5000; i++) {
                    try { Math.max(1, 2, 3, 4, 5, 6, 7, missing); } catch { n++; }
                    Math.abs(0);
                }
                return kept === 'kept' && n === 5000;
            }
            function thrower() { throw 1; }
            function fromACallee() {
                let kept = 'kept', n = 0;
                for (let i = 0; i < 5000; i++) {
                    try { Math.max(1, 2, 3, 4, 5, 6, 7, thrower()); } catch { n++; }
                    Math.abs(0);
                }
                return kept === 'kept' && n === 5000;
            }
            function inAPattern() {
                let a, n = 0;
                for (let i = 0; i < 5000; i++) {
                    try { Math.max(1, 2, 3, 4, 5, 6, 7, [a = missing] = []); } catch { n++; }
                    Math.abs(0);
                }
                return n === 5000;
            }
        "#}),
        TestAction::assert("inTheSameFrame()"),
        TestAction::assert("fromACallee()"),
        TestAction::assert("inAPattern()"),
        // The code of a script.
        TestAction::assert(indoc! {r#"
            let n = 0;
            for (let i = 0; i < 5000; i++) {
                try { Math.max(1, 2, 3, 4, 5, 6, 7, missing); } catch { n++; }
                Math.abs(0);
            }
            n === 5000
        "#}),
    ]);
}

#[test]
fn a_finally_drops_the_values_of_a_call_that_was_not_made() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function left() {
                let n = 0;
                for (let i = 0; i < 5000; i++) {
                    Math.abs(0);
                    try { Math.max(1, 2, 3, 4, 5, 6, 7, missing); } finally { n++; continue; }
                }
                return n === 5000;
            }
            function inside() {
                let n = 0;
                for (let i = 0; i < 5000; i++) {
                    try {
                        try { Math.max(1, 2, 3, 4, 5, 6, 7, missing); } finally { n++; }
                    } catch {}
                    Math.abs(0);
                }
                return n === 5000;
            }
        "#}),
        TestAction::assert("left()"),
        TestAction::assert("inside()"),
    ]);
}

#[test]
fn a_handler_of_a_generator_or_an_async_function_drops_them_too() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function* generator() {
                let n = 0;
                for (let i = 0; i < 5000; i++) {
                    try { Math.max(1, 2, 3, 4, 5, 6, 7, missing); } catch { n++; }
                    Math.abs(0);
                }
                yield n;
            }
            // The values are on the stack while the generator waits, and the error comes from outside.
            function* thrownInto() {
                let kept = 'kept', n = 0;
                // Bounded, so that a stack that stays full fails the test instead of running for ever.
                for (let round = 0; round <= 5000; round++) {
                    try { Math.max(1, 2, 3, 4, 5, 6, 7, yield n); }
                    catch { if (kept === 'kept') n++; }
                }
            }
            const it = thrownInto();
            it.next();
            let last;
            for (let i = 0; i < 5000; i++) last = it.throw(1).value;

            let asyncCount = 0, asyncGeneratorCount = 0;
            (async function () {
                for (let i = 0; i < 5000; i++) {
                    try { Math.max(1, 2, 3, 4, 5, 6, 7, await Promise.reject(1)); }
                    catch { asyncCount++; }
                    Math.abs(0);
                }
            })();
            (async function* () {
                for (let i = 0; i < 5000; i++) {
                    try { Math.max(1, 2, 3, 4, 5, 6, 7, missing); }
                    catch { asyncGeneratorCount++; }
                    Math.abs(0);
                }
            })().next();
        "#}),
        TestAction::assert("generator().next().value === 5000"),
        TestAction::assert("last === 5000"),
        TestAction::inspect_context(|context| context.run_jobs().unwrap()),
        TestAction::assert("asyncCount === 5000"),
        TestAction::assert("asyncGeneratorCount === 5000"),
    ]);
}

/// The handler of an array pattern begins inside of the call, with values already on the stack.
#[test]
fn a_pattern_inside_of_a_call_throws_on() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            const throwing = {
                [Symbol.iterator]() { return { next() { throw 'next'; } }; }
            };
            function inALoop() {
                let a, n = 0;
                for (let i = 0; i < 5000; i++) {
                    try { Math.max(1, 2, 3, 4, 5, 6, 7, [a] = throwing); }
                    catch (e) { if (e === 'next') n++; }
                }
                return n === 5000;
            }
            // `return()` of a generator that waits in the pattern goes through the handler.
            let closed = 0, finished = 0;
            const endless = {
                [Symbol.iterator]() {
                    return { next: () => ({ done: false }), return() { closed++; return {}; } };
                }
            };
            function* waiting() {
                let a;
                // Bounded, so that a stack that stays full fails the test instead of running for ever.
                for (let round = 0; round <= 5000; round++) {
                    try { Math.max(1, 2, 3, 4, 5, 6, 7, [a = yield] = endless); }
                    finally { finished++; continue; }
                }
            }
            const it = waiting();
            it.next();
            for (let i = 0; i < 5000; i++) it.return(i);
        "#}),
        TestAction::assert("inALoop()"),
        TestAction::assert("closed === 5000 && finished === 5000"),
    ]);
}

/// The built-in function handles the error itself, so no handler of the script sees it.
#[test]
fn an_error_that_a_built_in_function_handles_leaves_nothing_behind() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class A {}
            for (let i = 0; i < 5000; i++) new Promise(A);
        "#}),
        TestAction::assert("Math.max(1, 2) === 2"),
    ]);
}

/// The same for a host that calls or constructs and handles the error.
#[test]
fn an_error_that_the_host_handles_leaves_nothing_behind() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            const revocable = Proxy.revocable(function () {}, {});
            var revoked = revocable.proxy;
            revocable.revoke();
        "#}),
        TestAction::inspect_context(|context: &mut Context| {
            let global = context.global_object();
            let revoked = global.get(js_string!("revoked"), context).unwrap();
            let revoked = revoked.as_object().unwrap();
            let height = context.vm.stack.height();
            for _ in 0..100 {
                assert!(revoked.call(&1.into(), &[2.into()], context).is_err());
                assert!(revoked.construct(&[2.into()], None, context).is_err());
            }
            assert_eq!(context.vm.stack.height(), height);
        }),
    ]);
}
