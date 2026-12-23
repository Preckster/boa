//! `CallFrame::script_or_module`: the code of `eval` and `new Function` belongs to the script that made it.
#![allow(unused_crate_dependencies)]

use std::{cell::RefCell, path::Path, rc::Rc};

use boa_engine::{Context, JsValue, NativeFunction, Script, Source, js_string, vm::ActiveRunnable};

/// What `probe()` saw, one entry for each call: the path of the script of the innermost frame.
type Seen = Rc<RefCell<Vec<Option<String>>>>;

fn context_with_probe() -> (Context, Seen) {
    let seen = Seen::default();
    let log = Rc::clone(&seen);
    let mut context = Context::default();
    // SAFETY: the closure captures only an `Rc` of strings, which the collector need not trace.
    let probe = unsafe {
        NativeFunction::from_closure(move |_, _, context| {
            let path = context
                .stack_trace()
                .next()
                .and_then(|frame| frame.script_or_module())
                .and_then(ActiveRunnable::path)
                .map(|path| path.display().to_string());
            log.borrow_mut().push(path);
            Ok(JsValue::undefined())
        })
    };
    context
        .register_global_callable(js_string!("probe"), 0, probe)
        .expect("`probe` is free");
    (context, seen)
}

/// Runs `code` as the script of the file `path`, then the jobs.
fn run(context: &mut Context, path: &str, code: &str) {
    Script::parse(
        Source::from_bytes(code).with_path(Path::new(path)),
        None,
        context,
    )
    .expect("the script parses")
    .evaluate(context)
    .expect("the script runs");
    context.run_jobs().expect("the jobs run");
}

/// Runs `make` as `maker.js`, then `call` as `page.js`, and gives what `probe()` saw.
fn seen(make: &str, call: &str) -> Vec<Option<String>> {
    let (mut context, seen) = context_with_probe();
    run(&mut context, "maker.js", make);
    run(&mut context, "page.js", call);
    seen.take()
}

fn all(path: &str, times: usize) -> Vec<Option<String>> {
    vec![Some(path.to_owned()); times]
}

#[test]
fn code_made_from_a_string_belongs_to_the_script_that_made_it() {
    for make in [
        "eval('probe()');",
        "(0, eval)('probe()');",
        "function f() { eval('probe()'); } f();",
        r#"eval("eval('(0, eval)(\"probe()\")')");"#,
        "new Function('probe()')();",
        r#"eval("new Function('eval(\"probe()\")')")();"#,
        "['probe()'].forEach(eval);",
        "Reflect.apply(Function, null, ['probe()'])();",
        "Reflect.construct(Function, ['probe()'])();",
        "JSON.parse('1', eval.bind(null, 'probe()'));",
    ] {
        assert_eq!(seen(make, ""), all("maker.js", 1), "{make}");
    }
}

#[test]
fn a_function_keeps_its_maker_when_another_script_calls_it() {
    for make in [
        "eval('globalThis.f = function () { probe(); }');",
        "eval('globalThis.f = () => eval(\"probe()\")');",
        "globalThis.f = new Function('probe()');",
        "globalThis.f = new Function('eval(\"probe()\")');",
        "eval('globalThis.f = new Function(\"probe()\")');",
        "eval('class C { static m() { probe(); } } globalThis.f = C.m');",
        "eval('function g() { probe(); } globalThis.f = g.bind()');",
        "const G = function* () {}.constructor; const g = new G('probe()')(); \
         globalThis.f = () => g.next();",
        "const A = async function () {}.constructor; globalThis.f = new A('await 0; probe()');",
        "const G = async function* () {}.constructor; const g = new G('await 0; probe()')(); \
         globalThis.f = () => g.next();",
    ] {
        assert_eq!(seen(make, "f();"), all("maker.js", 1), "{make}");
    }
}

#[test]
fn a_function_that_is_compiled_at_its_first_call_keeps_its_script() {
    let (mut context, seen) = context_with_probe();
    context.set_late_functions(true);
    run(
        &mut context,
        "maker.js",
        "function f() { probe(); eval('probe()'); new Function('probe()')(); }",
    );
    run(&mut context, "page.js", "f();");
    assert_eq!(seen.take(), all("maker.js", 3));
}

#[test]
fn a_function_that_is_the_job_keeps_its_maker() {
    for make in [
        "Promise.resolve().then(new Function('probe()'));",
        "eval('Promise.resolve().then(() => probe())');",
    ] {
        assert_eq!(seen(make, ""), all("maker.js", 1), "{make}");
    }
}

#[test]
fn the_page_keeps_its_own_eval() {
    assert_eq!(
        seen(
            "eval('globalThis.f = () => {}');",
            "eval('probe()'); new Function('probe()')();"
        ),
        all("page.js", 2)
    );
    // Code that a function of the other script makes belongs to that script, not to the caller.
    assert_eq!(
        seen(
            "function f() { eval('probe()'); new Function('probe()')(); }",
            "f();"
        ),
        all("maker.js", 2)
    );
}

#[test]
fn what_a_job_makes_belongs_to_the_script_that_added_the_job() {
    for make in [
        "Promise.resolve('globalThis.f = () => probe()').then(eval);",
        "Promise.reject('globalThis.f = () => probe()').catch(eval);",
        "Promise.resolve('globalThis.f = () => eval(\"probe()\")').then(eval);",
        "Promise.resolve('globalThis.o = { get x() { probe(); } }; globalThis.f = () => o.x').then(eval);",
        "Promise.resolve('probe()').then(Function).then(g => { globalThis.f = g; });",
        // A job that a job adds, with no function of a script between them.
        "Promise.resolve().then(Promise.prototype.then.bind( \
             Promise.resolve('globalThis.f = () => probe()'), eval));",
        // The `then` of a thenable is a job too.
        "new Promise(resolve => resolve({ then: eval.bind(null, 'globalThis.f = () => probe()') }));",
    ] {
        assert_eq!(seen(make, "f();"), all("maker.js", 1), "{make}");
    }
}

#[test]
fn the_page_keeps_its_own_eval_in_a_job() {
    let (mut context, seen) = context_with_probe();
    run(&mut context, "maker.js", "Promise.resolve('0').then(eval);");
    run(
        &mut context,
        "page.js",
        "Promise.resolve('globalThis.f = () => probe()').then(eval);",
    );
    run(&mut context, "other.js", "f();");
    assert_eq!(seen.take(), all("page.js", 1));
}

#[test]
fn code_that_no_script_made_has_none() {
    let (mut context, seen) = context_with_probe();
    // A job of a script has run before, and must have left nothing behind.
    run(&mut context, "maker.js", "Promise.resolve('0').then(eval);");
    // The host calls `eval` itself, so no script is running when it makes the code.
    let eval = context
        .global_object()
        .get(js_string!("eval"), &mut context)
        .expect("`eval` is there");
    eval.as_callable()
        .expect("`eval` is a function")
        .call(
            &JsValue::undefined(),
            &[js_string!("probe()").into()],
            &mut context,
        )
        .expect("the code runs");
    assert_eq!(seen.take(), vec![None]);
}

/// Calls the global `callee` as a host does, with no script running, and keeps what it gives as `made`.
fn call_from_the_host(context: &mut Context, args: &[JsValue]) {
    let callee = context
        .global_object()
        .get(js_string!("callee"), context)
        .expect("`callee` is there");
    let made = callee
        .as_callable()
        .expect("`callee` is a function")
        .call(&JsValue::undefined(), args, context)
        .expect("the code runs");
    context
        .global_object()
        .set(js_string!("made"), made, false, context)
        .expect("`made` can be set");
}

/// Names `fallback.js` as the script of strings that nobody made.
fn name_a_fallback(context: &mut Context) {
    let script = Script::parse(
        Source::from_bytes("").with_path(Path::new("fallback.js")),
        None,
        context,
    )
    .expect("the script parses");
    context.set_fallback_script_or_module(Some(ActiveRunnable::Script(script)));
}

#[test]
fn a_string_that_the_host_runs_belongs_to_the_fallback() {
    let define = "globalThis.f = () => probe()";
    let nested = "eval('globalThis.f = () => eval(\"probe()\")')";
    let getter = "globalThis.o = { get x() { probe(); } }; globalThis.f = () => o.x";
    for (callee, args, call) in [
        ("eval", vec![define], "f();"),
        ("eval", vec![nested], "f();"),
        ("eval", vec![getter], "f();"),
        ("eval", vec!["probe()"], ""),
        ("Function", vec!["probe()"], "made();"),
        ("Function", vec!["return eval('probe()')"], "made();"),
        ("(async () => {}).constructor", vec!["probe()"], "made();"),
        (
            "(function* () {}).constructor",
            vec!["probe()"],
            "made().next();",
        ),
        (
            "(async function* () {}).constructor",
            vec!["probe()"],
            "made().next();",
        ),
        (
            "eval.bind(null, 'globalThis.f = () => probe()')",
            vec![],
            "f();",
        ),
        (
            "Reflect.apply.bind(null, eval, null, ['globalThis.f = () => probe()'])",
            vec![],
            "f();",
        ),
    ] {
        let (mut context, seen) = context_with_probe();
        name_a_fallback(&mut context);
        run(&mut context, "maker.js", &format!("var callee = {callee};"));
        let args: Vec<JsValue> = args.iter().map(|arg| js_string!(*arg).into()).collect();
        call_from_the_host(&mut context, &args);
        run(&mut context, "page.js", call);
        assert_eq!(seen.take(), all("fallback.js", 1), "{callee} {args:?}");
    }
}

#[test]
fn a_script_that_runs_needs_no_fallback() {
    let (mut context, seen) = context_with_probe();
    name_a_fallback(&mut context);
    run(
        &mut context,
        "page.js",
        "eval('probe()'); new Function('probe()')(); (0, eval)('probe()');
         Promise.resolve('probe()').then(eval);",
    );
    assert_eq!(seen.take(), all("page.js", 4));
}
