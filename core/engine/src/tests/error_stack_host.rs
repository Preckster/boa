//! What a host does with the `stack` of errors (`builtins/error/stack.rs`).

use std::rc::Rc;

use crate::{
    Context, JsObject, JsValue, Source,
    builtins::error::{Error, StackTrace},
    context::{ContextBuilder, HostHooks},
    js_string,
    property::Attribute,
};

// Stands for a host whose errors are the arrays, which Boa does not take for errors.
struct Hooks;

impl HostHooks for Hooks {
    fn error_stack(&self, object: &JsObject) -> Option<StackTrace> {
        object
            .is_array()
            .then(|| StackTrace::from_text(js_string!("from the host")))
    }
}

fn eval(context: &mut Context, source: &str) -> JsValue {
    context
        .eval(Source::from_bytes(source))
        .expect("the script runs")
}

fn check(context: &mut Context, source: &str) {
    assert!(eval(context, source).to_boolean(), "{source} is false");
}

fn error_object(context: &mut Context, source: &str) -> JsObject {
    eval(context, source).as_object().expect("an object")
}

#[test]
fn a_copy_gives_the_stack_that_it_was_given() {
    let context = &mut Context::default();
    let original = error_object(context, "function f() { return new RangeError() } f()");
    let stack = original
        .downcast_ref::<Error>()
        .expect("an error")
        .stack_string()
        .expect("it has a stack");
    let copy = error_object(context, "var copy = new RangeError(); copy");
    copy.downcast_mut::<Error>()
        .expect("an error")
        .set_copied_stack(Some(stack.clone()));
    context
        .register_global_property(js_string!("stack"), stack, Attribute::all())
        .expect("a new name");
    check(context, "stack.includes('at f (') && copy.stack === stack");
    check(context, "!Object.hasOwn(copy, 'stack')");
    // A copy of the copy reads the same.
    assert_eq!(
        copy.downcast_ref::<Error>()
            .expect("an error")
            .stack_string(),
        original
            .downcast_ref::<Error>()
            .expect("an error")
            .stack_string()
    );
    // The stack stays after a throw through the host, which records where an error came from.
    check(
        context,
        "try { throw copy } catch (e) { e.stack === stack }",
    );
}

#[test]
fn a_copy_of_an_error_without_a_stack_has_none() {
    let context = &mut Context::default();
    let copy = error_object(context, "var copy = new Error(); copy");
    copy.downcast_mut::<Error>()
        .expect("an error")
        .set_copied_stack(None);
    check(context, "copy.stack === undefined");
}

#[test]
fn the_host_gives_the_stack_of_its_own_errors() {
    let context = &mut ContextBuilder::new()
        .host_hooks(Rc::new(Hooks))
        .build()
        .expect("a context");
    let get = "Object.getOwnPropertyDescriptor(Error.prototype, 'stack').get";
    check(context, &format!("{get}.call([]) === 'from the host'"));
    check(context, &format!("{get}.call({{}}) === undefined"));
    check(context, "new Error().stack !== 'from the host'");
}

#[test]
fn a_host_object_records_the_calls_without_the_function_that_makes_it() {
    let context = &mut Context::default();
    context
        .register_global_builtin_callable(
            js_string!("made"),
            0,
            crate::NativeFunction::from_copy_closure(|_, _, context| {
                Ok(StackTrace::capture(context).to_js_string().into())
            }),
        )
        .expect("a new name");
    check(
        context,
        "function outer() { return made() } var s = outer(); \
         s.startsWith('    at outer (') && !s.includes('made')",
    );
}
