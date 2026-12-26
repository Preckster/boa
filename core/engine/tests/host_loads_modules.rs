//! A host that loads a module graph itself: `requested_modules`, `set_imported_module`, `link`.

#![allow(unused_crate_dependencies)]

use boa_engine::builtins::promise::PromiseState;
use boa_engine::module::{Module, ModuleRequest};
use boa_engine::{Context, JsValue, Source, js_string};

fn parse(context: &mut Context, text: &str) -> Module {
    Module::parse(Source::from_bytes(text), None, context).expect("the module parses")
}

/// Gives every request of `module` the module in `graph` with its specifier.
fn connect(module: &Module, graph: &[(&str, &Module)]) {
    for request in module.requested_modules() {
        let name = request.specifier().to_std_string_escaped();
        let (_, imported) = graph
            .iter()
            .find(|(specifier, _)| *specifier == name)
            .expect("the graph has the module");
        module.set_imported_module(request, imported);
    }
}

#[test]
fn links_and_evaluates_a_cycle_without_load() {
    let context = &mut Context::default();
    let a = parse(
        context,
        "import { b } from 'b'; export function a() { return 1; } export * from 'c'; \
         globalThis.sum = a() + b;",
    );
    let b = parse(context, "import { a } from 'a'; export const b = a() + 1;");
    let c = parse(context, "export const c = 3;");

    let specifiers: Vec<String> = a
        .requested_modules()
        .iter()
        .map(|request| request.specifier().to_std_string_escaped())
        .collect();
    assert_eq!(specifiers, ["b", "c"]);
    assert!(c.requested_modules().is_empty());

    connect(&a, &[("b", &b), ("c", &c)]);
    connect(&b, &[("a", &a)]);

    a.link(context).expect("the graph links");
    let promise = a.evaluate(context).expect("the graph evaluates");
    context.run_jobs().expect("no job fails");

    assert_eq!(
        promise.state(),
        PromiseState::Fulfilled(JsValue::undefined())
    );
    let sum = context
        .global_object()
        .get(js_string!("sum"), context)
        .expect("sum is set");
    assert_eq!(sum, JsValue::from(3));
}

#[test]
fn a_request_keeps_its_first_module() {
    let context = &mut Context::default();
    let main = parse(context, "import { x } from 'x'; globalThis.x = x;");
    let first = parse(context, "export const x = 1;");
    let second = parse(context, "export const x = 2;");

    connect(&main, &[("x", &first)]);
    connect(&main, &[("x", &second)]);
    main.link(context).expect("the graph links");
    main.evaluate(context).expect("the graph evaluates");
    context.run_jobs().expect("no job fails");

    let x = context
        .global_object()
        .get(js_string!("x"), context)
        .expect("x is set");
    assert_eq!(x, JsValue::from(1));
}

#[test]
fn an_attribute_makes_another_request() {
    let context = &mut Context::default();
    let main = parse(
        context,
        "import a from 'x'; import b from 'x' with { type: 'json' };",
    );
    let requests = main.requested_modules();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].get_attribute("type"), Some(&js_string!("json")));
}

#[test]
#[should_panic(expected = "does not request this module")]
fn another_request_is_refused() {
    let context = &mut Context::default();
    let main = parse(context, "export {};");
    let other = parse(context, "export {};");
    main.set_imported_module(ModuleRequest::from_specifier(js_string!("y")), &other);
}
