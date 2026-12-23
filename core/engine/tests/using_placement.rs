//! `using` and `await using` directly in a script, a module or a body are a `SyntaxError`: nothing
//! disposes of what they hold, and the engine panicked on most of these places.

#![allow(unused_crate_dependencies)]

use boa_engine::{Context, Module, Source, builtins::promise::PromiseState};

/// What the script gives, as text.
fn eval(source: &str) -> Result<String, String> {
    let context = &mut Context::default();
    let value = context
        .eval(Source::from_bytes(source))
        .map_err(|e| e.to_string())?;
    context.run_jobs().map_err(|e| e.to_string())?;
    value
        .to_string(context)
        .map(|s| s.to_std_string_escaped())
        .map_err(|e| e.to_string())
}

#[test]
fn refused_before_anything_runs() {
    for source in [
        "using x = null",
        "(function () { using x = null })()",
        "(() => { using x = null })()",
        "({ m() { using x = null } }).m()",
        "({ get g() { using x = null } }).g",
        "(function* () { using x = null })().next()",
        "class C { static { using x = null } }",
        "(async function () { await using x = null })()",
        "(async () => { await using x = null })()",
        "({ async m() { await using x = null } }).m()",
        "(async function* () { await using x = null })().next()",
    ] {
        // The `throw` in front would run first if the script were taken.
        let error = eval(&format!("throw 'ran';\n{source}")).expect_err(source);
        assert!(error.starts_with("SyntaxError"), "{source}: {error}");
    }
}

#[test]
fn refused_in_text_that_runs_later() {
    let constructors = "var A = Object.getPrototypeOf(async function () {}).constructor;\n";
    for source in [
        "eval('using x = null')",
        "(0, eval)('using x = null')",
        "(function () { eval('using x = null') })()",
        "new Function('using x = null')",
        "new A('using x = null')",
        "new A('await using x = null')",
    ] {
        let script = format!(
            "{constructors}var r = 'taken'; try {{ {source} }} catch (e) {{ r = e.name }} r"
        );
        assert_eq!(eval(&script), Ok("SyntaxError".into()), "{source}");
    }
}

#[test]
fn refused_at_the_top_of_a_module() {
    for source in [
        "using x = null",
        "await using x = null",
        "export using x = null",
        "export await using x = null",
    ] {
        let context = &mut Context::default();
        let error = Module::parse(Source::from_bytes(source), None, context).expect_err(source);
        assert!(error.to_string().starts_with("SyntaxError"), "{source}");
    }
}

#[test]
fn taken_in_a_block() {
    for source in [
        "{ using x = null } 'ok'",
        "eval('{ using x = null } \"ok\"')",
        "(function () { { using x = null; return 'ok' } })()",
        "new Function('{ using x = null } return \"ok\"')()",
        "var r; class C { static { { using x = null; r = 'ok' } } } r",
        "var r; (async function () { { await using x = null; r = 'ok' } })(); r",
    ] {
        assert_eq!(eval(source), Ok("ok".into()), "{source}");
    }
    let context = &mut Context::default();
    let module = Module::parse(
        Source::from_bytes("{ using x = null } { await using y = null }"),
        None,
        context,
    )
    .expect("a module");
    let promise = module.load_link_evaluate(context);
    context.run_jobs().expect("no error");
    assert!(matches!(promise.state(), PromiseState::Fulfilled(_)));
}
