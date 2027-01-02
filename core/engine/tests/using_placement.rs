//! Where `using` and `await using` may stand. In a function body, a module and a class static
//! block the resources are disposed of at the end of the body. Directly in a script, in a clause of
//! a `switch` and after `export` the declaration is a `SyntaxError`.

#![allow(unused_crate_dependencies)]

use boa_engine::{Context, JsValue, Module, Source, builtins::promise::PromiseState};

/// `res(name)` is a resource that logs its disposal, `ares(name)` one that logs it before and
/// after an `await`, and `bad(name)` one whose disposal throws.
const PRELUDE: &str = "
var log = [];
var res = name => ({ [Symbol.dispose]() { log.push(name) } });
var ares = name => ({
    async [Symbol.asyncDispose]() { log.push(name); await 0; log.push(name + ' done') },
});
var bad = name => ({ [Symbol.dispose]() { log.push(name); throw name } });
";

fn text(value: &JsValue, context: &mut Context) -> String {
    value
        .to_string(context)
        .expect("text")
        .to_std_string_escaped()
}

/// Runs `source` and its jobs, and gives the log.
fn log_of(source: &str) -> String {
    let context = &mut Context::default();
    context
        .eval(Source::from_bytes(PRELUDE))
        .expect("the prelude");
    context
        .eval(Source::from_bytes(source))
        .unwrap_or_else(|e| panic!("{source}: {e}"));
    context.run_jobs().expect("the jobs");
    let log = context
        .eval(Source::from_bytes("log.join()"))
        .expect("the log");
    text(&log, context)
}

#[track_caller]
fn check(source: &str, log: &str) {
    assert_eq!(log_of(source), log, "{source}");
}

/// Runs `source` as a module, and gives how its promise ended and the log.
fn module(source: &str) -> (String, String) {
    let context = &mut Context::default();
    context
        .eval(Source::from_bytes(PRELUDE))
        .expect("the prelude");
    let module = Module::parse(Source::from_bytes(source), None, context)
        .unwrap_or_else(|e| panic!("{source}: {e}"));
    let promise = module.load_link_evaluate(context);
    context.run_jobs().expect("the jobs");
    let end = match promise.state() {
        PromiseState::Pending => "pending".into(),
        PromiseState::Fulfilled(_) => "fulfilled".into(),
        PromiseState::Rejected(error) => format!("rejected {}", text(&error, context)),
    };
    let log = context
        .eval(Source::from_bytes("log.join()"))
        .expect("the log");
    (end, text(&log, context))
}

#[test]
fn disposed_at_the_end_of_a_function_body_last_first() {
    for source in [
        "(function () { using a = res('a'), b = res('b'); using c = res('c'); log.push('body') })()",
        "(() => { using a = res('a'), b = res('b'); using c = res('c'); log.push('body') })()",
        "({ m() { using a = res('a'), b = res('b'); using c = res('c'); log.push('body') } }).m()",
        "new (class { constructor() { using a = res('a'), b = res('b'); using c = res('c'); log.push('body') } })",
        "class C { static { using a = res('a'), b = res('b'); using c = res('c'); log.push('body') } }",
        "new Function('using a = res(\"a\"), b = res(\"b\"); using c = res(\"c\"); log.push(\"body\")')()",
    ] {
        check(source, "body,c,b,a");
    }
}

#[test]
fn disposed_after_the_value_of_a_return_is_made() {
    check(
        "log.push((function () { using a = res('a'); return log.push('value') && 'returned' })())",
        "value,a,returned",
    );
    check(
        "var o = new (class { constructor() { using a = res('a'); return { n: 'object' } } }); \
         log.push(o.n)",
        "a,object",
    );
    // A block in the body disposes of its own resources first.
    check(
        "(function () { using a = res('a'); { using b = res('b'); return } })()",
        "b,a",
    );
    // A closure sees the binding.
    check(
        "var f = (function () { using a = res('a'); return () => typeof a })(); log.push(f())",
        "a,object",
    );
}

#[test]
fn disposed_when_an_error_ends_the_body() {
    check(
        "try { (function () { using a = res('a'); throw 'x' })() } catch (e) { log.push(e) }",
        "a,x",
    );
    check(
        "try { (function () { using a = res('a'); using b = bad('b') })() } \
         catch (e) { log.push(e) }",
        "b,a,b",
    );
    check(
        "try { (function () { using a = bad('a'); using b = bad('b'); throw 'x' })() } \
         catch (e) { log.push(e.name, e.error, e.suppressed.error, e.suppressed.suppressed) }",
        "b,a,SuppressedError,a,b,x",
    );
    // Only what was declared before the error is disposed of.
    check(
        "try { (function () { using a = res('a'); missing(); using b = res('b') })() } \
         catch (e) { log.push(e.name) }",
        "a,ReferenceError",
    );
}

#[test]
fn the_binding_is_immutable_and_has_a_dead_zone() {
    for source in [
        "(function () { using x = null; x = 1 })()",
        "(function () { using x = null; (() => { x = 1 })() })()",
        "class C { static { using x = null; x = 1 } }",
    ] {
        check(
            &format!("try {{ {source} }} catch (e) {{ log.push(e.name) }}"),
            "TypeError",
        );
    }
    check(
        "try { (function () { x; using x = null })() } catch (e) { log.push(e.name) }",
        "ReferenceError",
    );
    assert_eq!(
        module("using x = null; x = 1").0.split(':').next(),
        Some("rejected TypeError")
    );
}

#[test]
fn await_using_in_an_async_body() {
    for head in [
        "(async function () {",
        "(async () => {",
        "({ async m() {",
        "(async function* () {",
    ] {
        let tail = match head {
            "({ async m() {" => "} }).m()",
            "(async function* () {" => "})().next()",
            _ => "})()",
        };
        check(
            &format!(
                "{head} await using a = ares('a'); using b = res('b'); \
                 await using c = ares('c'); log.push('body') {tail}.then(() => log.push('after'))"
            ),
            "body,c,c done,b,a,a done,after",
        );
    }
    check(
        "(async function () { await using a = ares('a'); throw 'x' })().catch(e => log.push(e))",
        "a,a done,x",
    );
}

#[test]
fn a_generator_disposes_when_it_ends() {
    let generator = "function* g() { using a = res('a'); yield 1; yield 2 }\nvar it = g();\n";
    for (use_it, log) in [
        // Not ended: nothing is disposed of.
        ("it.next(); log.push('open')", "open"),
        // Not started: nothing was declared.
        ("it.return()", ""),
        (
            "it.next(); it.next(); log.push('open'); it.next()",
            "open,a",
        ),
        ("it.next(); it.return(); log.push('after')", "a,after"),
        (
            "it.next(); try { it.throw('x') } catch (e) { log.push(e) }",
            "a,x",
        ),
    ] {
        check(&format!("{generator}{use_it}"), log);
    }
    check(
        "async function* g() { await using a = ares('a'); yield 1 }\nvar it = g();\n\
         it.next().then(() => it.return()).then(() => log.push('after'))",
        "a,a done,after",
    );
}

#[test]
fn a_generator_that_is_never_finished_is_collected_without_disposal() {
    let context = &mut Context::default();
    context
        .eval(Source::from_bytes(PRELUDE))
        .expect("the prelude");
    context
        .eval(Source::from_bytes(
            "var ref = (function () {
                function* g() { using a = res('a'); yield 1 }
                const it = g(); it.next(); return new WeakRef(it);
            })()",
        ))
        .expect("the script");
    context.clear_kept_objects();
    boa_gc::force_collect();
    let seen = context
        .eval(Source::from_bytes(
            "[ref.deref() === undefined, log.length].join()",
        ))
        .expect("what is left");
    assert_eq!(text(&seen, context), "true,0");
}

#[test]
fn disposed_at_the_end_of_a_module() {
    assert_eq!(
        module("using a = res('a'); using b = res('b'); log.push('body')"),
        ("fulfilled".into(), "body,b,a".into())
    );
    assert_eq!(
        module("using a = res('a'); throw 'x'"),
        ("rejected x".into(), "a".into())
    );
    assert_eq!(
        module("await using a = ares('a'); using b = res('b'); log.push('body')"),
        ("fulfilled".into(), "body,b,a,a done".into())
    );
    assert_eq!(
        module("await using a = ares('a'); throw 'x'"),
        ("rejected x".into(), "a,a done".into())
    );
    // Hoisted and exported declarations beside the resources.
    assert_eq!(
        module(
            "using a = res(name()); export function name() { return 'a' } \
             export const b = 1; export default class {}; log.push('body')"
        ),
        ("fulfilled".into(), "body,a".into())
    );
}

#[test]
fn refused_before_anything_runs() {
    for source in [
        "using x = null",
        "await using x = null",
        "switch (0) { case 0: using x = null }",
        "(function () { switch (0) { default: using x = null } })()",
        "(function () { await using x = null })()",
        "class C { static { await using x = null } }",
    ] {
        let context = &mut Context::default();
        // The `throw` in front would run first if the script were taken.
        let error = context
            .eval(Source::from_bytes(&format!("throw 'ran';\n{source}")))
            .expect_err(source)
            .to_string();
        assert!(error.starts_with("SyntaxError"), "{source}: {error}");
    }
}

#[test]
fn refused_in_the_text_of_an_eval() {
    for source in [
        "eval('using x = null')",
        "(0, eval)('using x = null')",
        "(function () { eval('using x = null') })()",
    ] {
        check(
            &format!("try {{ {source} }} catch (e) {{ log.push(e.name) }}"),
            "SyntaxError",
        );
    }
}

#[test]
fn refused_after_export() {
    for source in ["export using x = null", "export await using x = null"] {
        let context = &mut Context::default();
        let error = Module::parse(Source::from_bytes(source), None, context).expect_err(source);
        assert!(error.to_string().starts_with("SyntaxError"), "{source}");
    }
}
