//! A host that loads the graph of an `import()` itself: `take_dynamic_import`, `DynamicImport::finish`, host data.

#![allow(unused_crate_dependencies)]

use std::cell::RefCell;
use std::future::{Future, ready};
use std::rc::Rc;

use boa_engine::builtins::promise::PromiseState;
use boa_engine::module::{DynamicImport, Module, ModuleLoader, ModuleRequest, Referrer};
use boa_engine::object::builtins::JsPromise;
use boa_engine::{Context, JsNativeError, JsResult, JsValue, Script, Source, js_string};

/// Keeps every `import()`, with the specifier and the referrer's host data; refuses what it declines.
#[derive(Default)]
struct Host {
    taken: RefCell<Vec<(String, Option<&'static str>, DynamicImport)>>,
}

impl ModuleLoader for Host {
    fn load_imported_module(
        self: Rc<Self>,
        _referrer: Referrer,
        _request: ModuleRequest,
        _context: &RefCell<&mut Context>,
    ) -> impl Future<Output = JsResult<Module>> {
        ready(Err(JsNativeError::typ().with_message("declined").into()))
    }

    fn take_dynamic_import(
        self: Rc<Self>,
        referrer: &Referrer,
        request: &ModuleRequest,
        import: DynamicImport,
        _context: &mut Context,
    ) -> Option<DynamicImport> {
        let specifier = request.specifier().to_std_string_escaped();
        if specifier == "declined" {
            return Some(import);
        }
        let data = match referrer {
            Referrer::Module(module) => module.host_data(),
            Referrer::Script(script) => script.host_data(),
            Referrer::Realm(_) => None,
        };
        let data = data.and_then(|data| data.downcast_ref::<&'static str>().copied());
        self.taken.borrow_mut().push((specifier, data, import));
        None
    }
}

fn context(host: &Rc<Host>) -> Context {
    Context::builder()
        .module_loader(host.clone())
        .build()
        .expect("a context")
}

fn module(context: &mut Context, text: &str) -> Module {
    Module::parse(Source::from_bytes(text), None, context).expect("the module parses")
}

/// Runs `text` as a script with `data`, whose last value is a promise.
fn run(context: &mut Context, text: &str, data: &'static str) -> JsPromise {
    let script = Script::parse(Source::from_bytes(text), None, context).expect("parses");
    script.set_host_data(Rc::new(data));
    // The first data stays.
    script.set_host_data(Rc::new("second"));
    let value = script.evaluate(context).expect("runs");
    JsPromise::from_object(value.as_object().expect("an object")).expect("a promise")
}

fn take(host: &Host) -> (String, Option<&'static str>, DynamicImport) {
    host.taken.borrow_mut().pop().expect("an import was taken")
}

#[test]
fn the_host_finishes_an_import_later() {
    let host = Rc::new(Host::default());
    let context = &mut context(&host);
    let promise = run(context, "import('a').then(ns => ns.x)", "the script");
    let (specifier, data, import) = take(&host);
    assert_eq!((specifier.as_str(), data), ("a", Some("the script")));
    context.run_jobs().expect("no job fails");
    assert_eq!(promise.state(), PromiseState::Pending);

    let a = module(context, "export const x = 7;");
    import.finish(Ok(a), context).expect("finishes");
    context.run_jobs().expect("no job fails");
    assert_eq!(promise.state(), PromiseState::Fulfilled(JsValue::from(7)));
}

#[test]
fn a_module_is_the_referrer_of_its_import() {
    let host = Rc::new(Host::default());
    let context = &mut context(&host);
    let top = module(context, "import('b');");
    top.set_host_data(Rc::new("the module"));
    top.link(context).expect("links");
    top.evaluate(context).expect("evaluates");
    context.run_jobs().expect("no job fails");
    let (specifier, data, _import) = take(&host);
    assert_eq!((specifier.as_str(), data), ("b", Some("the module")));
}

#[test]
fn an_error_of_the_host_rejects_the_promise() {
    let host = Rc::new(Host::default());
    let context = &mut context(&host);
    let promise = run(context, "import('a').catch(e => e.message)", "");
    let (.., import) = take(&host);
    let error = JsNativeError::typ().with_message("no such file").into();
    import.finish(Err(error), context).expect("finishes");
    context.run_jobs().expect("no job fails");
    assert_eq!(
        promise.state(),
        PromiseState::Fulfilled(js_string!("no such file").into())
    );
}

#[test]
fn a_module_that_throws_rejects_the_promise() {
    let host = Rc::new(Host::default());
    let context = &mut context(&host);
    let promise = run(context, "import('a').catch(e => e)", "");
    let (.., import) = take(&host);
    let a = module(context, "throw 3;");
    import.finish(Ok(a), context).expect("finishes");
    context.run_jobs().expect("no job fails");
    assert_eq!(promise.state(), PromiseState::Fulfilled(JsValue::from(3)));
}

#[test]
fn an_import_that_the_host_declines_is_loaded_as_before() {
    let host = Rc::new(Host::default());
    let context = &mut context(&host);
    let promise = run(context, "import('declined').catch(e => e.message)", "");
    context.run_jobs().expect("no job fails");
    assert!(host.taken.borrow().is_empty());
    assert_eq!(
        promise.state(),
        PromiseState::Fulfilled(js_string!("declined").into())
    );
}

/// Loading a graph that the host has loaded already takes no stack for each level: the promise is
/// rejected with the `RangeError` that `link` gives, and nothing aborts.
#[test]
fn a_very_deep_loaded_graph_rejects_the_promise() {
    let test = || {
        let host = Rc::new(Host::default());
        let context = &mut context(&host);
        let promise = run(context, "import('a').catch(e => e.name)", "");
        let (.., import) = take(&host);
        let modules: Vec<Module> = (0..100_000)
            .map(|i| {
                let text = if i == 99_999 {
                    "export {};"
                } else {
                    "import 'next';"
                };
                module(context, text)
            })
            .collect();
        for pair in modules.windows(2) {
            for request in pair[0].requested_modules() {
                pair[0].set_imported_module(request, &pair[1]);
            }
        }
        import
            .finish(Ok(modules[0].clone()), context)
            .expect("finishes");
        context.run_jobs().expect("no job fails");
        assert_eq!(
            promise.state(),
            PromiseState::Fulfilled(js_string!("RangeError").into())
        );
    };
    // The size of the main thread's stack of the browser's processes on Linux.
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(test)
        .expect("a thread")
        .join()
        .expect("no panic");
}
