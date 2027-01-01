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
    assert_eq!(c.requested_modules().len(), 0);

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

/// `a` imports `b` and a name that `c` lacks, and `b` imports `a`: when `a` fails, `b` is finished
/// but its cycle is not.
#[test]
fn a_cycle_that_fails_to_link_can_be_linked_again() {
    let context = &mut Context::default();
    let a = parse(context, "import 'b'; import { nope } from 'c';");
    let b = parse(context, "import 'a';");
    let c = parse(context, "export const x = 1;");
    connect(&a, &[("b", &b), ("c", &c)]);
    connect(&b, &[("a", &a)]);

    for _ in 0..2 {
        let error = a.link(context).expect_err("the export is missing");
        assert!(error.to_string().starts_with("SyntaxError"), "{error}");
    }
    let error = b.link(context).expect_err("b needs a");
    assert!(error.to_string().starts_with("SyntaxError"), "{error}");
}

/// The graph of three modules of `test_failed_link_in_import_cycle` in `module.rs`: `a` imports
/// `b` and a name that `c` lacks, `b` imports `c`, and `c` imports `a`. No module of the cycle can
/// be linked, whichever is asked for first and however often.
#[test]
fn a_cycle_of_three_that_fails_to_link_leaves_none_linked() {
    for first in 0..3 {
        let context = &mut Context::default();
        let a = parse(context, "import 'b'; import { missing } from 'c';");
        let b = parse(context, "import 'c';");
        let c = parse(context, "import 'a'; export let value = 1;");
        connect(&a, &[("b", &b), ("c", &c)]);
        connect(&b, &[("c", &c)]);
        connect(&c, &[("a", &a)]);

        for module in [&a, &b, &c].into_iter().cycle().skip(first).take(6) {
            let error = module.link(context).expect_err("the export is missing");
            assert!(error.to_string().starts_with("SyntaxError"), "{error}");
        }
    }
}

#[test]
fn a_dependency_that_waits_can_be_evaluated_itself() {
    let context = &mut Context::default();
    let top = parse(context, "import 'dep';");
    let dep = parse(context, "await new Promise(r => globalThis.go = r);");
    connect(&top, &[("dep", &dep)]);
    top.link(context).expect("the graph links");

    let first = top.evaluate(context).expect("the graph evaluates");
    let second = dep.evaluate(context).expect("the dependency evaluates");
    context.run_jobs().expect("no job fails");
    assert_eq!(second.state(), PromiseState::Pending);

    context
        .eval(Source::from_bytes("go()"))
        .expect("go resolves");
    context.run_jobs().expect("no job fails");

    let done = PromiseState::Fulfilled(JsValue::undefined());
    assert_eq!(first.state(), done);
    assert_eq!(second.state(), done);
}

/// Runs `f` on a thread with a stack of 2 `MiB`, which no recursion over a long chain fits.
fn on_a_small_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(f)
        .expect("a thread")
        .join()
        .expect("no panic");
}

/// Modules that each have the text `link`, which imports from `next`, and then one with `last`.
fn chain(context: &mut Context, n: usize, link: &str, last: &str) -> Vec<Module> {
    let modules: Vec<Module> = (0..n)
        .map(|i| parse(context, if i + 1 == n { last } else { link }))
        .collect();
    for pair in modules.windows(2) {
        connect(&pair[0], &[("next", &pair[1])]);
    }
    modules
}

#[test]
fn a_long_chain_links_and_evaluates() {
    on_a_small_stack(|| {
        let context = &mut Context::default();
        let modules = chain(
            context,
            20_000,
            "export * from 'next';",
            "export const x = 1;",
        );
        modules[0].link(context).expect("the chain links");
        let promise = modules[0].evaluate(context).expect("the chain evaluates");
        context.run_jobs().expect("no job fails");
        assert_eq!(
            promise.state(),
            PromiseState::Fulfilled(JsValue::undefined())
        );
        // The names of all `export *` in the chain.
        let namespace = modules[0].namespace(context);
        assert!(
            namespace
                .has_property(js_string!("x"), context)
                .expect("a namespace")
        );
    });
}

#[test]
fn a_long_chain_waits_and_fails() {
    on_a_small_stack(|| {
        for (last, fails) in [("await 1;", false), ("await 1; throw 1;", true)] {
            let context = &mut Context::default();
            let modules = chain(context, 20_000, "import 'next';", last);
            modules[0].link(context).expect("the chain links");
            let promise = modules[0].evaluate(context).expect("the chain evaluates");
            context.run_jobs().expect("no job fails");
            assert_eq!(
                matches!(promise.state(), PromiseState::Rejected(_)),
                fails,
                "{:?}",
                promise.state()
            );
            assert_ne!(promise.state(), PromiseState::Pending);
        }
    });
}

/// Beyond the limit of the engine, a `RangeError` and not the end of the process.
#[test]
fn a_chain_beyond_the_limit_is_a_range_error() {
    on_a_small_stack(|| {
        let context = &mut Context::default();
        let modules = chain(context, 60_000, "import 'next';", "export {};");
        let error = modules[0].link(context).expect_err("too deep");
        assert!(error.to_string().starts_with("RangeError"), "{error}");
    });
}

const WAIT: &str = "await new Promise(r => globalThis.go = r);";
const DONE: PromiseState = PromiseState::Fulfilled(JsValue::undefined());

fn run(context: &mut Context, text: &str) {
    context
        .eval(Source::from_bytes(text))
        .expect("the script runs");
    context.run_jobs().expect("no job fails");
}

fn ran(context: &mut Context) -> String {
    let order = context
        .eval(Source::from_bytes("order.join()"))
        .expect("the script runs");
    order.as_string().expect("a string").to_std_string_escaped()
}

#[test]
fn a_member_evaluated_while_its_cycle_root_waits_keeps_the_roots_promise() {
    let context = &mut Context::default();
    let a = parse(context, &format!("import 'b'; {WAIT}"));
    let b = parse(context, "import 'a';");
    connect(&a, &[("b", &b)]);
    connect(&b, &[("a", &a)]);
    a.link(context).expect("the graph links");

    let first = a.evaluate(context).expect("the graph evaluates");
    context.run_jobs().expect("no job fails");
    let second = b.evaluate(context).expect("the member evaluates");
    context.run_jobs().expect("no job fails");
    assert_eq!(second.state(), PromiseState::Pending);

    run(context, "go()");
    assert_eq!(first.state(), DONE);
    assert_eq!(second.state(), DONE);
}

/// `a` and `b` import each other; each module adds its name to `order` when its body ends.
fn waiting_cycle(context: &mut Context, a: &str, b: &str) -> [Module; 2] {
    run(context, "globalThis.order = [];");
    let a = parse(context, a);
    let b = parse(context, b);
    connect_cycle(context, &a, &b);
    [a, b]
}

fn connect_cycle(context: &mut Context, a: &Module, b: &Module) {
    let d = parse(context, "await 1; order.push('d');");
    let e = parse(context, &format!("{WAIT} order.push('e');"));
    for module in [a, b] {
        for request in module.requested_modules() {
            let imported = match request.specifier().to_std_string_escaped().as_str() {
                "a" => a,
                "b" => b,
                "d" => &d,
                _ => &e,
            };
            module.set_imported_module(request, imported);
        }
    }
}

#[test]
fn a_cycle_member_that_waits_for_more_than_its_root_runs_last() {
    let context = &mut Context::default();
    let [a, _b] = waiting_cycle(
        context,
        "import 'b'; order.push('a');",
        "import 'a'; import 'd'; import 'e'; order.push('b');",
    );
    a.link(context).expect("the graph links");
    let promise = a.evaluate(context).expect("the graph evaluates");
    context.run_jobs().expect("no job fails");
    assert_eq!(ran(context), "d");

    run(context, "go()");
    assert_eq!(ran(context), "d,e,b,a");
    assert_eq!(promise.state(), DONE);
}

#[test]
fn a_cycle_root_that_waits_for_more_than_its_member_runs_last() {
    let context = &mut Context::default();
    let [a, _b] = waiting_cycle(
        context,
        "import 'b'; import 'e'; order.push('a');",
        "import 'a'; import 'd'; order.push('b');",
    );
    a.link(context).expect("the graph links");
    let promise = a.evaluate(context).expect("the graph evaluates");
    context.run_jobs().expect("no job fails");
    assert_eq!(ran(context), "d,b");

    run(context, "go()");
    assert_eq!(ran(context), "d,b,e,a");
    assert_eq!(promise.state(), DONE);
}

#[test]
fn an_error_after_a_waiting_import_rejects_the_promise() {
    let context = &mut Context::default();
    let top = parse(context, "import 'dep'; throw 1;");
    let dep = parse(context, "await 1;");
    connect(&top, &[("dep", &dep)]);
    top.link(context).expect("the graph links");
    let promise = top.evaluate(context).expect("the graph evaluates");
    context.run_jobs().expect("no job fails");
    assert_eq!(promise.state(), PromiseState::Rejected(JsValue::from(1)));
}

#[test]
fn a_parent_of_a_module_that_fails_after_a_wait_does_not_run() {
    let context = &mut Context::default();
    run(context, "globalThis.order = []");
    let top = parse(context, "import 'mid'; order.push('top');");
    let mid = parse(context, "import 'dep'; order.push('mid'); throw 1;");
    let dep = parse(context, "await 0; order.push('dep');");
    connect(&top, &[("mid", &mid)]);
    connect(&mid, &[("dep", &dep)]);
    top.link(context).expect("the graph links");
    let promise = top.evaluate(context).expect("the graph evaluates");
    context.run_jobs().expect("no job fails");
    assert_eq!(ran(context), "dep,mid");
    assert_eq!(promise.state(), PromiseState::Rejected(JsValue::from(1)));
}

#[test]
fn a_link_error_names_the_module_that_was_asked() {
    let context = &mut Context::default();
    let leaf = parse(context, "export const a = 1;");
    let import = parse(context, "import { x } from './leaf.js';");
    connect(&import, &[("./leaf.js", &leaf)]);
    let reexport = parse(context, "export { y as z } from './other.js';");
    connect(&reexport, &[("./other.js", &leaf)]);
    let other_leaf = parse(context, "export const a = 2;");
    let both = parse(
        context,
        "export * from './first.js'; export * from './second.js';",
    );
    connect(
        &both,
        &[("./first.js", &leaf), ("./second.js", &other_leaf)],
    );
    let ambiguous_import = parse(context, "import { a } from './both.js';");
    connect(&ambiguous_import, &[("./both.js", &both)]);
    let ambiguous_reexport = parse(context, "export { a } from './twice.js';");
    connect(&ambiguous_reexport, &[("./twice.js", &both)]);

    for (module, expected) in [
        (&import, "could not find export `x` in module `./leaf.js`"),
        (
            &reexport,
            "could not find export `y` in module `./other.js`",
        ),
        (
            &ambiguous_import,
            "could not resolve ambiguous export `a` in module `./both.js`",
        ),
        (
            &ambiguous_reexport,
            "could not resolve ambiguous export `a` in module `./twice.js`",
        ),
    ] {
        let error = module.link(context).expect_err("the link fails");
        // An error that the engine made itself says so after its message.
        assert_eq!(
            error.to_string(),
            format!("SyntaxError: {expected} (native)")
        );
    }
}

#[test]
fn a_link_error_of_a_module_with_a_path_tells_the_place_of_the_import() {
    let context = &mut Context::default();
    let leaf = parse(context, "export const a = 1;");
    let source = Source::from_bytes("\n\nimport { a, x as y } from './leaf.js';")
        .with_path(std::path::Path::new("/dir/root.js"));
    let root = Module::parse(source, None, context).expect("the module parses");
    connect(&root, &[("./leaf.js", &leaf)]);
    // The error is the one of a module that the root imports: the place is that module's.
    let top = parse(context, "import './root.js';");
    connect(&top, &[("./root.js", &root)]);

    let error = top.link(context).expect_err("the link fails");
    assert_eq!(
        error.to_string(),
        "SyntaxError: could not find export `x` in module `./leaf.js` \
         at line 3, col 18 of `/dir/root.js` (native)"
    );
}

#[test]
fn a_link_error_of_a_re_export_tells_its_place() {
    let context = &mut Context::default();
    let leaf = parse(context, "export const a = 1;");
    let at = |context: &mut Context, source: &str| {
        let source = Source::from_bytes(source).with_path(std::path::Path::new("/dir/root.js"));
        let root = Module::parse(source, None, context).expect("the module parses");
        connect(&root, &[("./leaf.js", &leaf)]);
        root.link(context).expect_err("the link fails").to_string()
    };

    // The place is the one of the name that is asked for, not of its alias.
    for (source, place) in [
        ("\nexport { a, x as y } from './leaf.js';", "line 2, col 13"),
        // A re-export of an import is reported where the module imports it.
        (
            "\n\nimport { x } from './leaf.js';\nexport { x as y };",
            "line 3, col 10",
        ),
    ] {
        assert_eq!(
            at(context, source),
            format!(
                "SyntaxError: could not find export `x` in module `./leaf.js` \
                 at {place} of `/dir/root.js` (native)"
            )
        );
    }
}
