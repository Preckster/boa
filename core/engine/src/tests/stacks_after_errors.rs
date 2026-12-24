//! An error that leaves evaluated text, a function or a module takes everything with it that was
//! pushed for it. Each test repeats one kind and compares the sizes of the engine's stacks.
//!
//! `a_million_of_each_kind` runs every kind 1,000,000 times; run it in a release build with
//! `cargo test --release -p boa_engine --lib stacks_after_errors -- --ignored`.

use crate::{
    Context, JsResult, JsValue, Module, NativeFunction, Source, builtins::eval::Eval,
    builtins::promise::PromiseState, js_string,
};

/// The repeats of the ordinary tests: more than the value stack holds values (10,240), so that a
/// kind that leaves a single value behind also ends with a `RangeError`.
const ROUNDS: u32 = 11_000;

/// The sizes of the stacks of the engine.
fn stacks(context: &Context) -> String {
    format!(
        "values {}, frames {}, environments {}, backtrace {}, host calls {}",
        context.vm.stack.height(),
        context.vm.frames.len(),
        context.vm.frame().environments.len(),
        context.vm.shadow_stack.len(),
        context.vm.host_call_depth,
    )
}

fn eval(context: &mut Context, source: &str) -> JsResult<JsValue> {
    context.eval(Source::from_bytes(source))
}

/// A context in which script can read the sizes of the stacks with `stacks()`.
fn context() -> Context {
    let mut context = Context::default();
    context
        .register_global_builtin_callable(
            js_string!("stacks"),
            0,
            NativeFunction::from_fn_ptr(|_, _, context| Ok(js_string!(stacks(context)).into())),
        )
        .unwrap();
    context
}

/// Runs `body` `rounds` times in one loop of a function, after `setup`. The body counts in `n` the
/// errors that it expects, `expected` of them in each round, and the stacks must be the same after
/// every round.
fn repeat_in_script(rounds: u32, setup: &str, body: &str, expected: u32) {
    let mut context = context();
    eval(&mut context, setup).unwrap();
    let script = format!(
        "(function () {{
            let n = 0, first;
            for (let i = 0; i < {rounds}; i++) {{
                {body}
                if (i === 0) first = stacks();
                else if (stacks() !== first) return 'round ' + i + ': ' + stacks() + '; first: ' + first;
            }}
            return n === {rounds} * {expected} ? 'same' : 'errors: ' + n;
        }})()"
    );
    let result = eval(&mut context, &script).unwrap();
    assert_eq!(
        result,
        JsValue::from(js_string!("same")),
        "{body}: {}",
        result.display()
    );
}

/// Runs `round` `rounds` times from the host, where the stacks are empty between two rounds.
fn repeat_from_host(context: &mut Context, rounds: u32, mut round: impl FnMut(&mut Context)) {
    round(context);
    let first = stacks(context);
    for i in 1..rounds {
        round(context);
        assert_eq!(stacks(context), first, "round {i}");
    }
}

/// The functions that the kinds below call. Each throws after a `for-in` or a `catch`.
const THROWERS: &str = "
    function afterForIn() { for (var a in {}) {} throw 1; }
    function afterCatch() { try { throw 0; } catch (e) {} throw 1; }
    function refused() { let a; eval('var a'); }
    var texts = [
        '(function () { for (var a in {}) {} throw 1; })()',
        '(function () { try { throw 0; } catch (e) {} throw 1; })()',
        'afterForIn()',
        'afterCatch()',
    ];
";

/// Indirect and direct `eval` of a text in which a function throws, caught by the script.
fn evaluated_function_throws(rounds: u32) {
    repeat_in_script(
        rounds,
        THROWERS,
        "for (const text of texts) {
            try { (0, eval)(text); } catch { n++; }
            try { eval(text); } catch { n++; }
        }",
        8,
    );
}

/// The same where no handler of a script stands between two repeats: the built-in function handles
/// the error.
fn evaluated_function_throws_to_a_built_in(rounds: u32) {
    repeat_in_script(
        rounds,
        THROWERS,
        "for (const text of texts) {
            new Promise(() => (0, eval)(text));
            new Promise(() => eval(text));
            n++;
        }",
        4,
    );
}

fn refused_declaration(rounds: u32) {
    repeat_in_script(
        rounds,
        THROWERS,
        "try { (0, eval)('refused()'); } catch (e) { if (e instanceof SyntaxError) n++; }
         new Promise(() => (0, eval)('refused()'));
         try { refused(); } catch (e) { if (e instanceof SyntaxError) n++; }",
        2,
    );
}

/// The declarations of an indirect `eval` fail after its frame is made.
fn eval_declarations_fail(rounds: u32) {
    repeat_in_script(
        rounds,
        "Object.preventExtensions(globalThis);",
        "try { (0, eval)('var added;'); } catch (e) { if (e instanceof TypeError) n++; }
         new Promise(() => (0, eval)('function added() {}'));",
        1,
    );

    // `eval` itself, without a handler of a script or a `JsObject::call` around it: both cut the
    // stack afterwards, and would hide what the failed `eval` leaves.
    let mut context = context();
    eval(&mut context, "Object.preventExtensions(globalThis);").unwrap();
    repeat_from_host(&mut context, rounds, |context| {
        let source = js_string!("var added;").into();
        let result = Eval::perform_eval(&source, false, None, false, context);
        assert!(result.is_err());
    });
}

fn new_function(rounds: u32) {
    repeat_in_script(
        rounds,
        THROWERS,
        "try { new Function(texts[0])(); } catch { n++; }
         try { Function('afterCatch()')(); } catch { n++; }
         new Promise(new Function('afterForIn()'));",
        2,
    );
}

/// Functions that a built-in function calls, which pass an error on through their callers.
fn native_callback(rounds: u32) {
    repeat_in_script(
        rounds,
        &format!(
            "{THROWERS}
            class Base {{ constructor() {{ afterForIn(); }} }}
            const object = {{ get key() {{ afterCatch(); }}, toString() {{ afterForIn(); }} }};"
        ),
        "try { [1].forEach(() => afterForIn()); } catch { n++; }
         try { [2, 1].sort(() => afterCatch()); } catch { n++; }
         try { Reflect.apply(() => afterForIn(), null, []); } catch { n++; }
         try { Reflect.construct(function () { afterCatch(); }, []); } catch { n++; }
         try { Reflect.construct(Base, []); } catch { n++; }
         try { Reflect.get(object, 'key'); } catch { n++; }
         try { String(object); } catch { n++; }
         new Promise(() => afterForIn());",
        7,
    );
}

fn generator_closed_early(rounds: u32) {
    repeat_in_script(
        rounds,
        &format!(
            "{THROWERS}
            function* plain() {{ for (var a in {{}}) {{}} yield 1; yield 2; }}
            function* failing() {{ try {{ yield 1; }} finally {{ afterForIn(); }} }}"
        ),
        "for (const x of plain()) { n++; break; }
         const returned = plain(); returned.next(); returned.return();
         const thrown = plain(); thrown.next(); try { thrown.throw(1); } catch { n++; }
         try { for (const x of failing()) break; } catch { n++; }
         new Promise(() => { for (const x of failing()) break; });
         new Promise(() => { const g = plain(); g.next(); g.throw(1); });",
        3,
    );
}

/// The host runs a script that fails: at its top, in a function, or in its declarations.
fn script_throws(rounds: u32) {
    for source in [
        "throw 1;",
        "for (var a in {}) {} throw 1;",
        "try { throw 0; } catch (e) {} throw 1;",
        "(function () { (function () { throw 1; })(); })();",
        "let undefined;",
        "(0, eval)('(function () { throw 1; })()');",
    ] {
        repeat_from_host(&mut context(), rounds, |context| {
            assert!(eval(context, source).is_err(), "{source}");
        });
    }

    // These fail after the frame of the script is made.
    let mut context = context();
    eval(&mut context, "Object.preventExtensions(globalThis);").unwrap();
    repeat_from_host(&mut context, rounds, |context| {
        assert!(eval(context, "var added;").is_err());
        assert!(eval(context, "function added() {}").is_err());
    });
}

/// The host runs a script that hits a limit, which no handler can catch.
fn limit(rounds: u32) {
    let mut context = context();
    context.runtime_limits_mut().set_loop_iteration_limit(3);
    repeat_from_host(&mut context, rounds, |context| {
        let source = "(function () { (function () { for (;;) {} })(); })();";
        assert!(eval(context, source).is_err());
    });
}

/// The host calls and constructs a function whose callee throws.
fn host_call(rounds: u32) {
    let mut context = context();
    let function = eval(
        &mut context,
        "(function () { (function () { throw 1; })(); })",
    )
    .unwrap();
    let function = function.as_object().unwrap();
    repeat_from_host(&mut context, rounds, |context| {
        assert!(function.call(&JsValue::undefined(), &[], context).is_err());
        assert!(function.construct(&[], None, context).is_err());
    });
}

/// The host runs modules, one that throws and one that does not.
fn module(rounds: u32) {
    for (source, fails) in [
        ("for (var a in {}) {} throw 1;", true),
        ("(function () { (function () { throw 1; })(); })();", true),
        ("export function f() {} let a = 1;", false),
    ] {
        repeat_from_host(&mut context(), rounds, |context| {
            let module = Module::parse(Source::from_bytes(source), None, context).unwrap();
            let promise = module.load_link_evaluate(context);
            context.run_jobs().unwrap();
            assert_eq!(
                matches!(promise.state(), PromiseState::Rejected(_)),
                fails,
                "{source}"
            );
        });
    }
}

const KINDS: [fn(u32); 11] = [
    evaluated_function_throws,
    evaluated_function_throws_to_a_built_in,
    refused_declaration,
    eval_declarations_fail,
    new_function,
    native_callback,
    generator_closed_early,
    script_throws,
    limit,
    host_call,
    module,
];

macro_rules! tests {
    ($($test:ident => $kind:ident,)*) => {$(
        #[test]
        fn $test() {
            $kind(ROUNDS);
        }
    )*};
}

tests! {
    an_evaluated_function_that_throws => evaluated_function_throws,
    an_evaluated_function_that_throws_to_a_built_in => evaluated_function_throws_to_a_built_in,
    a_refused_declaration => refused_declaration,
    declarations_of_eval_that_fail => eval_declarations_fail,
    a_new_function_that_throws => new_function,
    a_native_callback_that_throws => native_callback,
    a_generator_closed_early => generator_closed_early,
    a_script_that_throws => script_throws,
    a_script_that_hits_a_limit => limit,
    a_call_of_the_host_that_throws => host_call,
    a_module => module,
}

#[test]
#[ignore = "runs for a long time; for a release build"]
fn a_million_of_each_kind() {
    for (i, kind) in KINDS.iter().enumerate() {
        kind(1_000_000);
        eprintln!("kind {i}: 1,000,000 rounds");
    }
}
