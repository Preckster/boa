use crate::error::RuntimeLimitError;
use crate::vm::CallFrame;
use crate::vm::call_frame::CallFrameLocation;
use crate::vm::source_info::SourcePath;
use crate::{
    Context, JsNativeErrorKind, JsValue, NativeFunction, TestAction, js_string,
    property::Attribute, run_test_actions, run_test_actions_with,
};
use boa_ast::Position;
use boa_macros::js_str;
use boa_parser::Source;
use indoc::indoc;

#[test]
fn typeof_string() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            const a = "hello";
            typeof a;
        "#},
        js_str!("string"),
    )]);
}

#[test]
fn typeof_number() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            let a = 1234;
            typeof a;
        "#},
        js_str!("number"),
    )]);
}

#[test]
fn basic_op() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            const a = 1;
            const b = 2;
            a + b
        "#},
        3,
    )]);
}

#[test]
fn position() {
    let context = &mut Context::default();
    context
        .register_global_callable(
            js_string!("check_stack"),
            2,
            NativeFunction::from_copy_closure(|_, _, context| {
                let frame = context.stack_trace().collect::<Vec<&CallFrame>>();

                assert_eq!(frame.len(), 4);
                assert_eq!(
                    frame[0].position(),
                    CallFrameLocation {
                        function_name: js_string!("myOtherFunction"),
                        path: SourcePath::None,
                        position: Some(Position::new(2, 16))
                    }
                );
                assert_eq!(
                    frame[1].position(),
                    CallFrameLocation {
                        function_name: js_string!("<eval>"),
                        path: SourcePath::Eval,
                        position: Some(Position::new(1, 16))
                    }
                );
                assert_eq!(
                    frame[2].position(),
                    CallFrameLocation {
                        function_name: js_string!("myFunction"),
                        path: SourcePath::None,
                        position: Some(Position::new(5, 5))
                    }
                );
                assert_eq!(
                    frame[3].position(),
                    CallFrameLocation {
                        function_name: js_string!("<main>"),
                        path: SourcePath::None,
                        position: Some(Position::new(8, 11))
                    }
                );
                Ok(JsValue::undefined())
            }),
        )
        .expect("Could not register function");
    run_test_actions_with(
        [TestAction::run(indoc! {r#"
            const myOtherFunction = () => {
                check_stack();
            };
            function myFunction() {
                eval("myOtherFunction()");
            }

            myFunction();
        "#})],
        context,
    );
}

#[test]
fn try_catch_finally_from_init() {
    // the initialisation of the array here emits a PopOnReturnAdd op
    //
    // here we test that the stack is not popped more than intended due to multiple catches in the
    // same function, which could lead to VM stack corruption
    run_test_actions([TestAction::assert_opaque_error(
        indoc! {r#"
            try {
                [(() => {throw "h";})()];
            } catch (x) {
                throw "h";
            } finally {
            }
        "#},
        js_str!("h"),
    )]);
}

#[test]
fn multiple_catches() {
    // see explanation on `try_catch_finally_from_init`
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            try {
                try {
                    [(() => {throw "h";})()];
                } catch (x) {
                    throw "h";
                }
            } catch (y) {
            }
        "#},
        JsValue::undefined(),
    )]);
}

#[test]
fn use_last_expr_try_block() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            try {
                19;
                7.5;
                "Hello!";
            } catch (y) {
                14;
                "Bye!"
            }
        "#},
        js_str!("Hello!"),
    )]);
}

#[test]
fn use_last_expr_catch_block() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            try {
                throw Error("generic error");
                19;
                7.5;
            } catch (y) {
                14;
                "Hello!";
            }
        "#},
        js_str!("Hello!"),
    )]);
}

#[test]
fn no_use_last_expr_finally_block() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            try {
            } catch (y) {
            } finally {
                "Unused";
            }
        "#},
        JsValue::undefined(),
    )]);
}

#[test]
fn finally_block_binding_env() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            let buf = "Hey hey";
            try {
            } catch (y) {
            } finally {
                let x = " people";
                buf += x;
            }
            buf
        "#},
        js_str!("Hey hey people"),
    )]);
}

#[test]
fn run_super_method_in_object() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            let proto = {
                m() { return "super"; }
            };
            let obj = {
                v() { return super.m(); }
            };
            Object.setPrototypeOf(obj, proto);
            obj.v();
        "#},
        js_str!("super"),
    )]);
}

#[test]
fn get_reference_by_super() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            var fromA, fromB;
            var A = { fromA: 'a', fromB: 'a' };
            var B = { fromB: 'b' };
            Object.setPrototypeOf(B, A);
            var obj = {
                fromA: 'c',
                fromB: 'c',
                method() {
                    fromA = (() => { return super.fromA; })();
                    fromB = (() => { return super.fromB; })();
                }
            };
            Object.setPrototypeOf(obj, B);
            obj.method();
            fromA + fromB
        "#},
        js_str!("ab"),
    )]);
}

#[test]
fn super_call_constructor_null() {
    run_test_actions([TestAction::assert_native_error(
        indoc! {r#"
            class A extends Object {
                constructor() {
                    Object.setPrototypeOf(A, null);
                    super(A);
                }
            }
            new A();
        "#},
        JsNativeErrorKind::Type,
        "super constructor object must be constructor",
    )]);
}

#[test]
fn super_call_get_constructor_before_arguments_execution() {
    run_test_actions([TestAction::assert(indoc! {r#"
        class A extends Object {
            constructor() {
                super(Object.setPrototypeOf(A, null));
            }
        }
        new A() instanceof A;
    "#})]);
}

#[test]
fn order_of_execution_in_assignment() {
    run_test_actions([
        TestAction::run(indoc! {r#"
                let i = 0;
                let array = [[]];

                array[i++][i++] = i++;
            "#}),
        TestAction::assert_eq("i", 3),
        TestAction::assert_eq("array.length", 1),
        TestAction::assert_eq("array[0].length", 2),
    ]);
}

#[test]
fn order_of_execution_in_assignment_with_comma_expressions() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            let result = "";
            function f(i) {
                result += i;
            }
            let a = [[]];
            (f(1), a)[(f(2), 0)][(f(3), 0)] = (f(4), 123);
            result
        "#},
        js_str!("1234"),
    )]);
}

#[test]
fn loop_runtime_limit() {
    run_test_actions([
        TestAction::assert_eq(
            indoc! {r#"
                for (let i = 0; i < 20; ++i) { }
            "#},
            JsValue::undefined(),
        ),
        TestAction::inspect_context(|context| {
            context.runtime_limits_mut().set_loop_iteration_limit(10);
        }),
        TestAction::assert_runtime_limit_error(
            indoc! {r#"
                for (let i = 0; i < 20; ++i) { }
            "#},
            RuntimeLimitError::LoopIteration,
        ),
        TestAction::assert_eq(
            indoc! {r#"
                for (let i = 0; i < 10; ++i) { }
            "#},
            JsValue::undefined(),
        ),
        TestAction::assert_runtime_limit_error(
            indoc! {r#"
                while (1) { }
            "#},
            RuntimeLimitError::LoopIteration,
        ),
    ]);
}

#[test]
fn recursion_runtime_limit() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function factorial(n) {
                if (n == 0) {
                    return 1;
                }

                return n * factorial(n - 1);
            }
        "#}),
        TestAction::assert_eq("factorial(8)", JsValue::new(40_320)),
        TestAction::assert_eq("factorial(11)", JsValue::new(39_916_800)),
        TestAction::inspect_context(|context| {
            context.runtime_limits_mut().set_recursion_limit(10);
        }),
        TestAction::assert_native_error(
            "factorial(11)",
            JsNativeErrorKind::Range,
            "Maximum call stack size exceeded",
        ),
        TestAction::assert_eq("factorial(8)", JsValue::new(40_320)),
        TestAction::assert_native_error(
            indoc! {r#"
                function x() {
                    x()
                }

                x()
            "#},
            JsNativeErrorKind::Range,
            "Maximum call stack size exceeded",
        ),
    ]);
}

/// Running out of calls ends in a `RangeError` that script can catch, as on other engines, so that
/// a script that catches it (a polyfill that probes for deep recursion, a promise library whose
/// microtask goes through itself) goes on, and one that does not ends with the error.
#[test]
fn recursion_limit_is_a_catchable_range_error() {
    run_test_actions([
        TestAction::inspect_context(|context| {
            context.runtime_limits_mut().set_recursion_limit(64);
        }),
        TestAction::assert(indoc! {r#"
            function f() { return f() + 1; }
            let caught;
            try { f(); } catch (e) { caught = e; }
            caught instanceof RangeError
                && caught.message === "Maximum call stack size exceeded"
        "#}),
        // The script goes on after it caught the error, and it can call again at once.
        TestAction::assert_eq(
            indoc! {r#"
                let depth = 0;
                function g() { depth++; g(); }
                try { g(); } catch (e) {}
                let again = 0;
                function h() { again++; h(); }
                try { h(); } catch (e) {}
                depth === again && depth > 10
            "#},
            JsValue::new(true),
        ),
        // A catch at every level of the recursion ends: each level catches the error of the next.
        TestAction::assert_eq(
            indoc! {r#"
                let caughtAt = 0;
                function k() { try { k(); } catch (e) { caughtAt++; } }
                k();
                caughtAt
            "#},
            JsValue::new(1),
        ),
    ]);
}

/// Every way that script can recurse ends in the same `RangeError`, whether the calls go through
/// script only or through native functions of the engine (those use the native stack, which is
/// what the limit protects).
#[test]
fn recursion_through_native_functions_is_a_catchable_range_error() {
    run_test_actions([
        TestAction::inspect_context(|context| {
            context.runtime_limits_mut().set_recursion_limit(128);
        }),
        TestAction::run(indoc! {r#"
            function thrown(run) {
                try { run(); } catch (e) { return e instanceof RangeError; }
                return "no error";
            }
        "#}),
        TestAction::assert_eq(
            "thrown(function g() { return [1].map(g); })",
            JsValue::new(true),
        ),
        TestAction::assert_eq(
            "thrown(function g() { return [3, 1, 2].sort(g); })",
            JsValue::new(true),
        ),
        TestAction::assert_eq(
            "thrown(() => { const o = { get x() { return this.x; } }; o.x; })",
            JsValue::new(true),
        ),
        TestAction::assert_eq(
            "thrown(() => { const o = { set x(v) { this.x = v; } }; o.x = 1; })",
            JsValue::new(true),
        ),
        TestAction::assert_eq(
            indoc! {r#"
                thrown(() => {
                    const p = new Proxy({}, { get(target, key, receiver) { return receiver[key]; } });
                    p.x;
                })
            "#},
            JsValue::new(true),
        ),
        TestAction::assert_eq(
            "thrown(function g() { return Reflect.apply(g, null, []); })",
            JsValue::new(true),
        ),
        TestAction::assert_eq(
            "thrown(function g() { return g.call(null); })",
            JsValue::new(true),
        ),
        TestAction::assert_eq(
            "thrown(function g() { return g.apply(null, []); })",
            JsValue::new(true),
        ),
        TestAction::assert_eq(
            "thrown(function g() { return g.bind(null)(); })",
            JsValue::new(true),
        ),
        TestAction::assert_eq(
            "thrown(function G() { return new G(); })",
            JsValue::new(true),
        ),
        TestAction::assert_eq(
            "thrown(() => { class A { constructor() { new A(); } } new A(); })",
            JsValue::new(true),
        ),
        TestAction::assert_eq(
            "thrown(() => { function* g() { yield* g(); } g().next(); })",
            JsValue::new(true),
        ),
        TestAction::assert_eq(
            "thrown(() => { const o = { toJSON() { return JSON.stringify(o); } }; JSON.stringify(o); })",
            JsValue::new(true),
        ),
        TestAction::assert_eq(
            "thrown(function g() { return 'a'.replace(/a/, g); })",
            JsValue::new(true),
        ),
        // A promise polyfill whose `then` goes through the global `queueMicrotask`, which itself
        // uses the polyfill (core-js does this when the page defines `queueMicrotask` on top of
        // `Promise`): the loop ends with an error that the polyfill's own `try` catches.
        TestAction::assert_eq(
            indoc! {r#"
                function Poly() {}
                Poly.resolve = function () { return new Poly(); };
                Poly.prototype.then = function (f) { queueMicrotask(f); };
                globalThis.queueMicrotask = function (f) { Poly.resolve().then(f); };
                let rejected = false;
                try { new Poly().then(function () {}); } catch (e) { rejected = e instanceof RangeError; }
                rejected
            "#},
            JsValue::new(true),
        ),
        // The context is usable afterwards.
        TestAction::assert_eq("[1, 2, 3].map((x) => x * 2).join()", js_str!("2,4,6")),
    ]);
}

/// The limit on the size of the value stack ends in the same `RangeError`.
#[test]
fn stack_size_limit_is_a_catchable_range_error() {
    run_test_actions([
        TestAction::inspect_context(|context| {
            context.runtime_limits_mut().set_stack_size_limit(1024);
        }),
        TestAction::assert(indoc! {r#"
            function f(a, b, c, d, e) { return f(a, b, c, d, e) + 1; }
            let caught;
            try { f(1, 2, 3, 4, 5); } catch (e) { caught = e; }
            caught instanceof RangeError
        "#}),
    ]);
}

/// An exception that a function catches, when it was thrown by a function that it called, frees
/// the values of the frames that it passed through; without that the value stack only grows, and
/// a loop that catches errors would reach the limit on its size.
#[test]
fn caught_exception_frees_the_values_of_the_frames_it_passed() {
    run_test_actions([
        TestAction::inspect_context(|context| {
            context.runtime_limits_mut().set_stack_size_limit(2048);
        }),
        TestAction::assert(indoc! {r#"
            function thrower(a, b, c) { throw new Error("x"); }
            function middle(a, b, c) { return thrower(a, b, c) + 1; }
            let caught = 0;
            for (let i = 0; i < 20000; i++) {
                try { middle(1, 2, 3); } catch (e) { caught++; }
            }
            caught === 20000
        "#}),
    ]);
}

/// An async function that calls itself ends in a `RangeError` too: the call at the limit throws
/// (the promise of the function is made by a call as well), and the promises of the functions that
/// wait for it are rejected with it.
#[test]
fn recursion_in_async_function_rejects_with_a_range_error() {
    run_test_actions([
        TestAction::inspect_context(|context| {
            context.runtime_limits_mut().set_recursion_limit(64);
        }),
        TestAction::run(indoc! {r#"
            let reason;
            async function f() { await f(); }
            f().catch((e) => { reason = e; });
        "#}),
        TestAction::inspect_context(|context| {
            context.run_jobs().expect("no job fails");
        }),
        TestAction::assert(indoc! {r#"
            reason instanceof RangeError
                && reason.message === "Maximum call stack size exceeded"
        "#}),
    ]);
}

#[test]
fn arguments_object_constructor_valid_index() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            let args;
            function F(a = 1) {
                args = arguments;
            }
            new F();
            typeof args
        "#},
        js_str!("object"),
    )]);
}

#[test]
fn empty_return_values() {
    run_test_actions([
        TestAction::run(indoc! {r#"do {{}} while (false);"#}),
        TestAction::run(indoc! {r#"do try {{}} catch {} while (false);"#}),
        TestAction::run(indoc! {r#"do {} while (false);"#}),
        TestAction::run(indoc! {r#"do try {{}{}} catch {} while (false);"#}),
        TestAction::run(indoc! {r#"do {{}{}} while (false);"#}),
        TestAction::run(indoc! {r#"do {;{}} while (false);"#}),
        TestAction::run(indoc! {r#"do {e: {}} while (false);"#}),
        TestAction::run(indoc! {r#"do {e: ;} while (false);"#}),
        TestAction::run(indoc! {r#"do { break } while (false);"#}),
        TestAction::run(indoc! {r#"while (true) a: break"#}),
        TestAction::run(indoc! {r#"while (true) a: {"a"; break};"#}),
        TestAction::run(indoc! {r#"do {"a";{}} while (false);"#}),
        TestAction::run(indoc! {r#"
            switch (false) {
                default: {}
            }
        "#}),
        TestAction::run(indoc! {r#"
            switch (false) {
                default: {}{}
            }
        "#}),
        TestAction::run(indoc! {r#"
            switch (false) {
                default: ;{}{}
            }
        "#}),
    ]);
}

#[test]
fn truncate_environments_on_non_caught_native_error() {
    let source = "with (new Proxy({}, {has: p => false})) {a}";
    run_test_actions([
        TestAction::assert_native_error(source, JsNativeErrorKind::Reference, "a is not defined"),
        TestAction::assert_native_error(source, JsNativeErrorKind::Reference, "a is not defined"),
    ]);
}

#[test]
fn super_construction_with_parameter_expression() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class Person {
                constructor(name) {
                    this.name = name;
                }
            }

            class Student extends Person {
                constructor(name = 'unknown') {
                    super(name);
                }
            }
        "#}),
        TestAction::assert_eq("new Student().name", js_str!("unknown")),
        TestAction::assert_eq("new Student('Jack').name", js_str!("Jack")),
    ]);
}

#[test]
fn cross_context_function_call() {
    let context1 = &mut Context::default();
    let result = context1.eval(Source::from_bytes(indoc! {r"
        var global = 100;

        (function x() {
            return global;
        })
    "}));

    assert!(result.is_ok());
    let result = result.unwrap();
    assert!(result.is_callable());

    let context2 = &mut Context::default();

    context2
        .register_global_property(js_string!("func"), result, Attribute::all())
        .unwrap();

    let result = context2.eval(Source::from_bytes("func()"));

    assert_eq!(result, Ok(JsValue::new(100)));
}

// See: https://github.com/boa-dev/boa/issues/1848
#[test]
fn long_object_chain_gc_trace_stack_overflow() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            let old = {};
            for (let i = 0; i < 100000; i++) {
                old = { old };
            }
        "#}),
        TestAction::inspect_context(|_| boa_gc::force_collect()),
    ]);
}

// See: https://github.com/boa-dev/boa/issues/4515
#[test]
fn recursion_in_async_gen_ends_with_a_range_error() {
    run_test_actions([
        TestAction::inspect_context(|context| {
            context.runtime_limits_mut().set_recursion_limit(128);
        }),
        TestAction::run(indoc! {r#"
            let reason;
            async function* f() {}
            f().return({
              get then() {
                this.then;
              },
            }).then(() => {}, (e) => { reason = e; });
        "#}),
        TestAction::inspect_context(|context| {
            context.run_jobs().expect("no job fails");
        }),
        TestAction::assert(indoc! {r#"
            reason instanceof RangeError
                && reason.message === "Maximum call stack size exceeded"
        "#}),
    ]);
}

#[test]
fn recursion_in_setter_throws_range_error() {
    run_test_actions([
        TestAction::inspect_context(|context| {
            context.runtime_limits_mut().set_recursion_limit(128);
        }),
        TestAction::assert_native_error(
            indoc! {r#"
                const obj = {
                  set x(value) {
                    this.x = value;
                  },
                };
                obj.x = 1;
            "#},
            JsNativeErrorKind::Range,
            "Maximum call stack size exceeded",
        ),
    ]);
}

#[test]
fn async_generators_that_delegate_past_the_recursion_limit_reject() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var reason;
            async function* g(n) { if (n) yield* g(n - 1); else yield 1; }
            g(1500).next().catch(e => { reason = e; });
        "#}),
        TestAction::inspect_context(|context| {
            context.run_jobs().expect("no job fails");
        }),
        TestAction::assert(indoc! {r#"
            reason instanceof RangeError
                && reason.message === "Maximum call stack size exceeded"
        "#}),
    ]);
}

#[test]
fn an_async_generator_at_the_recursion_limit_settles_its_promise() {
    // Where the limit of calls accepts a native function such as `Math.abs`, it accepts `next`
    // too, and the promise of that request settles, though the settling is one call deeper. A body
    // that calls something on the way to its result may still be refused, which rejects the promise.
    run_test_actions([
        TestAction::inspect_context(|context| {
            context.runtime_limits_mut().set_recursion_limit(32);
        }),
        TestAction::run(indoc! {r#"
            var expected = [], seen = [], wrong = [], refused = 0;
            function deep(n, f) { return n ? deep(n - 1, f) : f(); }
            function deepest() {
                for (let depth = 0; ; depth++) {
                    try {
                        deep(depth, () => Math.abs(1));
                    } catch (e) {
                        return depth - 1;
                    }
                }
            }
            const limit = deepest();
            const kinds = [
                // Nothing is called between `next` and the settling.
                [async function* () {}, "value undefined", false],
                [async function* () { throw 3; }, "thrown 3", false],
                // These await their value in the body.
                [async function* () { yield 1; }, "value 1", true],
                [async function* () { return 2; }, "value 2", true],
            ];
            for (let depth = 0; depth < 40; depth++) {
                for (const [make, outcome, calls] of kinds) {
                    const generator = make();
                    const at = depth + " " + outcome + ": ";
                    const check = got => {
                        const cut = calls
                            && got === "thrown RangeError: Maximum call stack size exceeded";
                        seen.push(at);
                        if (got !== outcome && !cut) wrong.push(at + got);
                    };
                    // Not through a helper: it must be at the same depth as `next` below.
                    let fits = true;
                    try {
                        deep(depth, () => Math.abs(1));
                    } catch (e) {
                        fits = false;
                    }
                    try {
                        deep(depth, () => generator.next())
                            .then(r => check("value " + r.value), e => check("thrown " + e));
                        expected.push(at);
                    } catch (e) {
                        if (fits || !(e instanceof RangeError)) wrong.push(at + "next() threw " + e);
                        refused++;
                    }
                }
            }
            // Only the settling was let past the limit.
            if (deepest() !== limit) wrong.push("the limit moved from " + limit);
        "#}),
        TestAction::inspect_context(|context| {
            context.run_jobs().expect("no job fails");
        }),
        TestAction::assert("refused > 0 && expected.length > 0"),
        TestAction::assert_eq("wrong.join('; ')", js_str!("")),
        TestAction::assert("seen.sort().join() === expected.sort().join()"),
    ]);
}

#[test]
fn the_loop_limit_in_an_async_generator_reaches_the_caller() {
    run_test_actions([
        TestAction::inspect_context(|context| {
            context.runtime_limits_mut().set_loop_iteration_limit(10);
        }),
        TestAction::run("var done; async function* g() { for (;;) {} } var a = g();"),
        TestAction::assert_runtime_limit_error("a.next()", RuntimeLimitError::LoopIteration),
        // The generator has ended.
        TestAction::run("a.next().then(r => { done = r.done; });"),
        TestAction::inspect_context(|context| {
            context.run_jobs().expect("no job fails");
        }),
        TestAction::assert("done === true"),
        // The request that the limit cut off is gone: a later `return` gets its own answer.
        // With the old request still queued, the value would be awaited once more for it.
        TestAction::run(indoc! {r#"
            var returned, calls = 0;
            a.return({ then(resolve) { calls++; resolve(5); } }).then(r => { returned = r.value; });
        "#}),
        TestAction::inspect_context(|context| {
            context.run_jobs().expect("no job fails");
        }),
        TestAction::assert("returned === 5 && calls === 1"),
    ]);
}

#[test]
fn with_object_environment_call_single_lookup_and_this() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            let emptyHasCount = 0;
            const emptyProxy = new Proxy({}, {
                has(t, p) {
                    if (p === "Object") {
                        emptyHasCount++;
                    }
                    return Reflect.has(t, p);
                }
            });
            with (emptyProxy) {
                Object();
            }

            let hasCount = 0;
            let callThis = null;
            const target = {
                fn() {
                    callThis = this;
                }
            };
            const proxy = new Proxy(target, {
                has(t, p) {
                    if (p === "fn") {
                        hasCount++;
                    }
                    return Reflect.has(t, p);
                }
            });
            with (proxy) {
                fn();
            }
        "#}),
        TestAction::assert_eq("emptyHasCount", 1),
        TestAction::assert_eq("hasCount", 2),
        TestAction::assert("callThis === proxy"),
    ]);
}

#[test]
fn with_object_environment_binding_deleted_in_unscopables() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            let unscopablesCalled = 0;
            const env = {
                binding: 42,
                get [Symbol.unscopables]() {
                    unscopablesCalled++;
                    delete env.binding;
                    return null;
                }
            };
            let sloppyResult = null;
            with (env) {
                sloppyResult = binding;
            }

            let strictThrew = false;
            const envStrict = {
                binding: 42,
                get [Symbol.unscopables]() {
                    delete envStrict.binding;
                    return null;
                }
            };
            with (envStrict) {
                try {
                    (function() {
                        "use strict";
                        return binding;
                    })();
                } catch (e) {
                    if (e instanceof ReferenceError) {
                        strictThrew = true;
                    }
                }
            }
        "#}),
        TestAction::assert_eq("unscopablesCalled", 1),
        TestAction::assert("sloppyResult === undefined"),
        TestAction::assert("strictThrew === true"),
    ]);
}
