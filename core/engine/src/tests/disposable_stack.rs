//! `DisposableStack`, `AsyncDisposableStack`, and the disposal of iterators.

use crate::{TestAction, run_test_actions};
use boa_macros::js_str;
use indoc::indoc;

#[test]
fn disposable_stack_disposes_the_last_first() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var log = [];
            var stack = new DisposableStack();
            var resource = { [Symbol.dispose]() { log.push("use " + (this === resource)); } };
            stack.use(resource);
            stack.use(null);
            stack.adopt(7, function (value) { log.push("adopt " + value); });
            stack.defer(function () { log.push("defer " + arguments.length); });
            var moved = stack.move();
            stack.dispose();
        "#}),
        TestAction::inspect_context(|ctx| ctx.run_jobs().unwrap()),
        TestAction::assert("stack.disposed && !moved.disposed && log.length === 0"),
        TestAction::run("moved[Symbol.dispose](); moved.dispose();"),
        TestAction::assert_eq("log.join()", js_str!("defer 0,adopt 7,use true")),
        TestAction::assert(indoc! {r#"
            [() => stack.use({}), () => stack.defer(() => {}), () => stack.move()].every(f => {
                try { f(); } catch (e) { return e instanceof ReferenceError; }
                return false;
            })
        "#}),
        TestAction::inspect_context(|ctx| ctx.run_jobs().unwrap()),
        TestAction::assert(indoc! {r#"
            [() => new DisposableStack().use(1), () => new DisposableStack().use({}),
             () => new DisposableStack().defer(1), () => DisposableStack(),
             () => AsyncDisposableStack.prototype.use.call(new DisposableStack(), null)].every(f => {
                try { f(); } catch (e) { return e instanceof TypeError; }
                return false;
            })
        "#}),
        TestAction::inspect_context(|ctx| ctx.run_jobs().unwrap()),
    ]);
}

#[test]
fn disposable_stack_keeps_every_error() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var stack = new DisposableStack();
            for (const name of ["a", "b", "c"]) stack.defer(() => { throw name; });
            var caught;
            try { stack.dispose(); } catch (e) { caught = e; }
        "#}),
        TestAction::inspect_context(|ctx| ctx.run_jobs().unwrap()),
        TestAction::assert(
            "caught instanceof SuppressedError && caught.error === 'a' && \
             caught.suppressed.error === 'b' && caught.suppressed.suppressed === 'c'",
        ),
    ]);
}

#[test]
fn async_disposable_stack_awaits_each_resource() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var log = [];
            var stack = new AsyncDisposableStack();
            stack.defer(async () => { await 0; log.push("first"); throw "first"; });
            stack.use({ [Symbol.dispose]() { log.push("sync"); return new Promise(() => {}); } });
            stack.defer(() => { log.push("second"); throw "second"; });
            stack.use(null);
            var caught;
            stack.disposeAsync().catch(e => { caught = e; log.push("rejected"); });
            log.push("returned");
        "#}),
        TestAction::inspect_context(|ctx| ctx.run_jobs().unwrap()),
        // `disposeAsync` calls up to the first promise that it awaits before it returns.
        TestAction::assert_eq("log.join()", js_str!("second,sync,returned,first,rejected")),
        TestAction::assert(
            "caught instanceof SuppressedError && caught.error === 'first' && \
             caught.suppressed === 'second'",
        ),
        TestAction::run(indoc! {r#"
            var order = [];
            var only_null = new AsyncDisposableStack();
            only_null.use(null);
            only_null.disposeAsync().then(() => order.push("disposed"));
            Promise.resolve().then(() => order.push("1")).then(() => order.push("2"))
                .then(() => order.push("3"));
        "#}),
        TestAction::inspect_context(|ctx| ctx.run_jobs().unwrap()),
        // `use(null)` still owes one `await`.
        TestAction::assert_eq("order.join()", js_str!("1,disposed,2,3")),
        TestAction::run(indoc! {r#"
            var refused;
            AsyncDisposableStack.prototype.disposeAsync.call({}).catch(e => { refused = e; });
        "#}),
        TestAction::inspect_context(|ctx| ctx.run_jobs().unwrap()),
        TestAction::assert("refused instanceof TypeError"),
    ]);
}

#[test]
fn iterators_are_disposed_of_by_their_return() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var log = [];
            var sync = Object.create(Iterator.prototype);
            sync.return = function () { log.push("sync " + arguments.length); };
            { using held = sync; }
            var AsyncProto = Object.getPrototypeOf(Object.getPrototypeOf((async function* () {}).prototype));
            var later = Object.create(AsyncProto);
            later.return = async function () { log.push("async " + arguments.length); };
            var failing = Object.create(AsyncProto);
            failing.return = () => Promise.reject("no");
            later[Symbol.asyncDispose]().then(v => log.push("done " + v));
            failing[Symbol.asyncDispose]().catch(e => log.push("caught " + e));
        "#}),
        TestAction::inspect_context(|ctx| ctx.run_jobs().unwrap()),
        TestAction::assert_eq(
            "log.join()",
            js_str!("sync 0,async 0,done undefined,caught no"),
        ),
    ]);
}
