//! A host settles promises that a script made.
#![allow(unused_crate_dependencies)]

use std::{cell::RefCell, rc::Rc};

use boa_engine::builtins::promise::{OperationType, Promise, PromiseState};
use boa_engine::context::{ContextBuilder, HostHooks};
use boa_engine::object::builtins::JsPromise;
use boa_engine::{Context, JsObject, JsValue, Source, js_string};

fn eval(context: &mut Context, source: &str) -> JsValue {
    context.eval(Source::from_bytes(source)).unwrap()
}

fn promise(context: &mut Context, source: &str) -> JsPromise {
    JsPromise::from_object(eval(context, source).as_object().unwrap()).unwrap()
}

fn fulfilled(value: impl Into<JsValue>) -> PromiseState {
    PromiseState::Fulfilled(value.into())
}

fn rejected(value: impl Into<JsValue>) -> PromiseState {
    PromiseState::Rejected(value.into())
}

/// Pending promises, made in every way that a script has.
const MAKERS: [&str; 10] = [
    "new Promise(() => {})",
    "Promise.withResolvers().promise",
    "new Promise(() => {}).then(() => {})",
    "new Promise(() => {}).catch(() => {})",
    "new Promise(() => {}).finally(() => {})",
    "Promise.all([new Promise(() => {})])",
    "Promise.race([])",
    "(async () => { await new Promise(() => {}) })()",
    "(async function* () { await new Promise(() => {}) })().next()",
    "new (class extends Promise {})(() => {})",
];

#[test]
fn promises_of_a_script_are_settled() {
    for maker in MAKERS {
        let context = &mut Context::default();
        let one = promise(context, maker);
        assert_eq!(one.state(), PromiseState::Pending, "{maker}");
        one.resolve_from_host(5, context).unwrap();
        assert_eq!(one.state(), fulfilled(5), "{maker}");
        one.reject_from_host(6, context).unwrap();
        assert_eq!(one.state(), fulfilled(5), "{maker}");

        let two = promise(context, maker);
        two.reject_from_host(7, context).unwrap();
        assert_eq!(two.state(), rejected(7), "{maker}");
        two.resolve_from_host(8, context).unwrap();
        assert_eq!(two.state(), rejected(7), "{maker}");
    }
}

#[test]
fn the_reactions_of_the_script_run() {
    let context = &mut Context::default();
    let one = promise(
        context,
        "var seen = []; var one = new Promise(() => {}); one.then(v => seen.push('f' + v)); one",
    );
    let two = promise(
        context,
        "var two = new Promise(() => {}); two.catch(v => seen.push('r' + v)); two",
    );
    one.resolve_from_host(1, context).unwrap();
    two.reject_from_host(2, context).unwrap();
    context.run_jobs().unwrap();
    assert_eq!(
        eval(context, "seen.sort().join()"),
        js_string!("f1,r2").into()
    );
}

/// The promise follows another that never settles, before and after the job that calls that one's `then`.
#[test]
fn a_promise_that_the_script_resolved_is_left_alone() {
    let context = &mut Context::default();
    let one = promise(context, "new Promise(r => r(new Promise(() => {})))");
    one.resolve_from_host(1, context).unwrap();
    one.reject_from_host(1, context).unwrap();
    assert_eq!(one.state(), PromiseState::Pending);
    context.run_jobs().unwrap();
    one.resolve_from_host(1, context).unwrap();
    one.reject_from_host(1, context).unwrap();
    assert_eq!(one.state(), PromiseState::Pending);
}

#[test]
fn the_script_cannot_settle_what_the_host_resolved() {
    let context = &mut Context::default();
    let one = promise(
        context,
        "var w = Promise.withResolvers(), other = Promise.withResolvers(); w.promise",
    );
    let other = eval(context, "other.promise");
    one.resolve_from_host(other, context).unwrap();
    eval(context, "w.resolve(1); w.reject(2)");
    context.run_jobs().unwrap();
    eval(context, "w.resolve(1); w.reject(2)");
    assert_eq!(one.state(), PromiseState::Pending);
    eval(context, "other.resolve(3)");
    context.run_jobs().unwrap();
    assert_eq!(one.state(), fulfilled(3));
}

#[test]
fn a_thenable_is_followed_and_the_promise_itself_is_refused() {
    let context = &mut Context::default();
    let one = promise(context, "new Promise(() => {})");
    let thenable = eval(context, "({ then(resolve) { resolve(4) } })");
    one.resolve_from_host(thenable, context).unwrap();
    assert_eq!(one.state(), PromiseState::Pending);
    context.run_jobs().unwrap();
    assert_eq!(one.state(), fulfilled(4));

    let two = promise(context, "var two = new Promise(() => {}); two");
    two.resolve_from_host(two.clone(), context).unwrap();
    eval(context, "var error; two.catch(e => error = e)");
    context.run_jobs().unwrap();
    assert_eq!(eval(context, "error instanceof TypeError"), true.into());
}

#[test]
fn a_promise_lives_through_collections_and_still_settles() {
    let context = &mut Context::default();
    eval(context, "var kept = new Promise(() => {})");
    boa_gc::force_collect();
    let one = promise(context, "kept");
    one.resolve_from_host(9, context).unwrap();
    assert_eq!(one.state(), fulfilled(9));
}

#[derive(Default)]
struct Told(RefCell<Vec<OperationType>>);

impl HostHooks for Told {
    fn promise_rejection_tracker(
        &self,
        _: &JsObject<Promise>,
        operation: OperationType,
        _: &mut Context,
    ) {
        self.0.borrow_mut().push(operation);
    }
}

#[test]
fn the_host_is_told_of_a_rejection_that_nobody_handles() {
    let told = Rc::new(Told::default());
    let context = &mut ContextBuilder::new()
        .host_hooks(told.clone())
        .build()
        .unwrap();
    let one = promise(context, "new Promise(() => {})");
    one.reject_from_host(1, context).unwrap();
    assert_eq!(*told.0.borrow(), [OperationType::Reject]);
    let two = promise(
        context,
        "var two = new Promise(() => {}); two.catch(() => {}); two",
    );
    two.reject_from_host(1, context).unwrap();
    assert_eq!(*told.0.borrow(), [OperationType::Reject]);
}
