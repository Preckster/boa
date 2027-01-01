use crate::{JsNativeErrorKind, JsValue, TestAction, run_test_actions};
use boa_macros::js_str;
use indoc::indoc;

#[test]
fn generator_function_constructors_inherit_from_function() {
    run_test_actions([
        TestAction::assert(indoc! {r#"
            const GeneratorConstructor = Object.getPrototypeOf(function* () {}).constructor;
            Object.getPrototypeOf(GeneratorConstructor) === Function
        "#}),
        TestAction::assert(indoc! {r#"
            const AsyncGeneratorConstructor = Object.getPrototypeOf(async function* () {}).constructor;
            Object.getPrototypeOf(AsyncGeneratorConstructor) === Function
        "#}),
    ]);
}

#[test]
fn function_declaration_returns_undefined() {
    run_test_actions([TestAction::assert_eq(
        "function abc() {}",
        JsValue::undefined(),
    )]);
}

#[test]
fn empty_function_returns_undefined() {
    run_test_actions([TestAction::assert_eq(
        "(function () {}) ()",
        JsValue::undefined(),
    )]);
}

#[test]
fn implicit_return_does_not_leak_last_evaluated_expression() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            let seen;

            function g(inner) {
                seen = inner;
            }

            function f() {}

            5;
            let outer = g(f());
            seen;
        "#},
        JsValue::undefined(),
    )]);
}

#[test]
fn implicit_constructor_return_uses_constructed_object() {
    run_test_actions([TestAction::assert(indoc! {r#"
        let seen;

        function g(inner) {
            seen = inner;
        }

        function f() {}

        ({});
        let outer = g(new f());
        Object.getPrototypeOf(seen) === f.prototype;
    "#})]);
}

#[test]
fn implicit_return_does_not_leak_from_previous_eval() {
    run_test_actions([
        TestAction::run("function f() {}"),
        TestAction::run("let seen; function g(inner) { seen = inner; }"),
        TestAction::run("5;"),
        TestAction::run("let outer = g(f());"),
        TestAction::assert_eq("seen", JsValue::undefined()),
    ]);
}

#[test]
fn implicit_return_does_not_leak_completion_value_from_same_eval() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            eval(`
                function f() {}
                globalThis.seen = "initial";
                function g(inner) { globalThis.seen = inner; }
                5;
                let outer = g(f());
            `);
        "#}),
        TestAction::assert_eq("globalThis.seen", JsValue::undefined()),
    ]);
}

#[test]
fn implicit_constructor_return_does_not_leak_completion_value_from_same_eval() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            eval(`
                function f() {}
                globalThis.prototype_matches = false;
                function g(inner) {
                    globalThis.prototype_matches = Object.getPrototypeOf(inner) === f.prototype;
                }
                ({});
                let outer = g(new f());
            `);
        "#}),
        TestAction::assert("globalThis.prototype_matches"),
    ]);
}

/// Regression test for issue #4485.
/// Checks that generator resumption via `g.next(f())` is not affected
/// by resetting the accumulator in `push_frame`.
#[test]
fn generator_resumption_not_affected_by_return_value_reset() {
    run_test_actions([TestAction::assert(indoc! {r#"
        let seen;

        function* gen() {
            seen = yield 1;
        }

        function f() {}

        5;
        var g = gen();
        g.next();
        g.next(f());
        seen === undefined;
    "#})]);
}

/// Regression test for issue #4485.
/// Checks that generator resumption via `g.next(new f())` receives
/// the constructed object, not a stale caller expression.
#[test]
fn generator_resumption_with_constructor_not_affected_by_return_value_reset() {
    run_test_actions([TestAction::assert(indoc! {r#"
        let seen;

        function* gen() {
            seen = yield 1;
        }

        function f() {}

        ({});
        var g = gen();
        g.next();
        g.next(new f());
        Object.getPrototypeOf(seen) === f.prototype;
    "#})]);
}

#[test]
fn property_accessor_member_expression_dot_notation_on_function() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            function asd () {};
            asd.name;
        "#},
        js_str!("asd"),
    )]);
}

#[test]
fn property_accessor_member_expression_bracket_notation_on_function() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            function asd () {};
            asd['name'];
        "#},
        js_str!("asd"),
    )]);
}

#[test]
fn early_return() {
    run_test_actions([
        TestAction::assert(indoc! {r#"
                function early_return() {
                    if (true) {
                        return true;
                    }
                    return false;
                }
                early_return()
            "#}),
        TestAction::assert_eq(
            indoc! {r#"
                function nested_fnct() {
                    return "nested";
                }
                function outer_fnct() {
                    nested_fnct();
                    return "outer";
                }
                outer_fnct()
            "#},
            js_str!("outer"),
        ),
    ]);
}

#[test]
fn should_set_this_value() {
    run_test_actions([
        TestAction::run(indoc! {r#"
                function Foo() {
                    this.a = "a";
                    this.b = "b";
                }

                var bar = new Foo();
            "#}),
        TestAction::assert_eq("bar.a", js_str!("a")),
        TestAction::assert_eq("bar.b", js_str!("b")),
    ]);
}

#[test]
fn should_type_error_when_new_is_not_constructor() {
    run_test_actions([TestAction::assert_native_error(
        "new ''()",
        JsNativeErrorKind::Type,
        "not a constructor",
    )]);
}

#[test]
fn new_instance_should_point_to_prototype() {
    // A new instance should point to a prototype object created with the constructor function
    run_test_actions([
        TestAction::run(indoc! {r#"
                function Foo() {}
                var bar = new Foo();
            "#}),
        TestAction::assert("Object.getPrototypeOf(bar) == Foo.prototype "),
    ]);
}

#[test]
fn calling_function_with_unspecified_arguments() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            function test(a, b) {
                return b;
            }

            test(10)
        "#},
        JsValue::undefined(),
    )]);
}

#[test]
fn not_a_function() {
    run_test_actions([
        TestAction::run(indoc! {r#"
                let a = {};
                let b = true;
            "#}),
        TestAction::assert_native_error("a()", JsNativeErrorKind::Type, "not a callable function"),
        TestAction::assert_native_error(
            "a.a()",
            JsNativeErrorKind::Type,
            "not a callable function",
        ),
        TestAction::assert_native_error("b()", JsNativeErrorKind::Type, "not a callable function"),
    ]);
}

#[test]
fn strict_mode_dup_func_parameters() {
    // Checks that a function cannot contain duplicate parameter
    // names in strict mode code as per https://tc39.es/ecma262/#sec-function-definitions-static-semantics-early-errors.
    run_test_actions([TestAction::assert_native_error(
        indoc! {r#"
            'use strict';
            function f(a, b, b) {}
        "#},
        JsNativeErrorKind::Syntax,
        "Duplicate parameter name not allowed in this context at line 2, col 12",
    )]);
}

#[test]
fn duplicate_function_name() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            function f () {}
            function f () {return 12;}
            f()
        "#},
        12,
    )]);
}

#[test]
fn eval_out_of_scope() {
    run_test_actions([
        TestAction::run(indoc! {
        r#"
            function f() {
                var x = null;
                return (function() {
                    return eval("x");
                })();
            }
        "#
        }),
        TestAction::assert_eq("f()", JsValue::null()),
    ]);
}

/// Regression test for issue #4531.
/// `Function` constructor with nested function containing lexical bindings
/// captured by a closure should not panic with "must be declarative environment".
#[test]
fn function_constructor_nested_lexical_binding() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            var code = "\
                function f() {\
                    const a = 42;\
                    return () => { return a; };\
                }\
                return f()();\
            ";
            Function(code)();
        "#},
        42,
    )]);
}

/// `this` of an arrow function inside an arrow function is the `this` of the function around
/// both: the inner arrow function reads it through the outer one, which does not use `this`
/// itself, so the function around them has to keep it (as the enclosing function's environment).
#[test]
fn this_in_arrow_functions_nested_in_arrow_functions() {
    run_test_actions([
        TestAction::assert(indoc! {r#"
            const o = {
                h: 1,
                one() { return () => this.h; },
                two() { return () => () => this.h; },
                three() { return () => () => () => this; },
                viaNative() { return [1].map(() => [2].map(() => this.h))[0][0]; },
                viaFind() { return [1].find(() => [2].some(() => this.h === 1)); },
                optional() { return [{ d: [1] }].find((r) => r.d?.some(() => this.h === 1)); },
            };
            o.one()() === 1
                && o.two()()() === 1
                && o.three()()()() === o
                && o.viaNative() === 1
                && o.viaFind() === 1
                && o.optional().d[0] === 1
        "#}),
        // The function that holds `this` is not the nearest one that is not an arrow function.
        TestAction::assert(indoc! {r#"
            const outer = {
                h: 2,
                f() {
                    const inner = { h: 3, g() { return () => () => this.h; } };
                    return [this.h, inner.g()()(), (() => () => this.h)()()];
                },
            };
            const r = outer.f();
            r[0] === 2 && r[1] === 3 && r[2] === 2
        "#}),
        // In a class: a field initialiser, a method, a constructor that calls `super()` after the arrows.
        TestAction::assert(indoc! {r#"
            class A { constructor() { this.v = 7; } }
            class B extends A {
                field = () => () => this.v;
                constructor() {
                    const early = () => () => this;
                    super();
                    this.late = early()();
                }
                method() { return async () => () => this.v; }
            }
            const b = new B();
            b.late === b && b.field()() === 7
        "#}),
        // Arrow functions with parameters, defaults and a body of statements.
        TestAction::assert(indoc! {r#"
            const p = {
                h: 5,
                f() {
                    return (a = 1) => { const x = a; return (b = this.h) => { return x + b + this.h; }; };
                },
            };
            p.f()()() === 11 && p.f()(2)(3) === 10
        "#}),
    ]);
}

/// `caller` and `arguments` of a function that is not strict (and is not an arrow function, a method,
/// a class, a generator or an async function) read as `null` and do not throw, as on SpiderMonkey
/// when nothing calls it. What a running function gives: `core/engine/tests/running_caller.rs`.
#[test]
fn caller_and_arguments_of_a_function_that_is_not_strict() {
    run_test_actions([
        TestAction::run_harness(),
        TestAction::run(indoc! {r#"
            function declared() {}
            const expressed = function () {};
            const made = new Function("");
            const Constructed = function () { this.c = arguments.callee.caller; };
            function outer() { function inner() { return arguments.callee.caller; } return inner(); }
        "#}),
        TestAction::assert("declared.caller === null && declared.arguments === null"),
        TestAction::assert("expressed.caller === null && expressed.arguments === null"),
        TestAction::assert("made.caller === null && made.arguments === null"),
        TestAction::assert("new Constructed().c === null"),
        TestAction::assert("outer().name === 'outer'"),
        // Writing does nothing and does not throw, also from strict code.
        TestAction::assert(indoc! {r#"
            (function () {
                "use strict";
                declared.caller = 1;
                declared.arguments = 2;
                return declared.caller === null && declared.arguments === null;
            })()
        "#}),
        // No own property: the accessors of `Function.prototype` answer.
        TestAction::assert(
            "!Object.hasOwn(declared, 'caller') && !Object.hasOwn(declared, 'arguments')",
        ),
    ]);
}

/// Every other kind of function throws a `TypeError`, to a read and to a write.
#[test]
fn caller_and_arguments_of_other_functions_throw() {
    let functions = [
        "(function () { 'use strict'; })",
        "new Function(\"'use strict'\")",
        "(class {})",
        "(class { constructor() {} })",
        "(class extends Object {})",
        "(function* () {})",
        "(async function () {})",
        "(async function* () {})",
        "(() => {})",
        "(async () => {})",
        "({ m() {} }).m",
        "Object.getOwnPropertyDescriptor({ get g() { return 1; } }, 'g').get",
        "(function () {}).bind()",
        "Math.max",
        "Function.prototype",
        "new Proxy(function () {}, {})",
    ];
    for function in functions {
        for access in ["f.caller", "f.arguments", "f.caller = 1", "f.arguments = 1"] {
            run_test_actions([TestAction::assert_native_error(
                format!("const f = {function}; {access}"),
                JsNativeErrorKind::Type,
                "'caller', 'callee', and 'arguments' properties may not be accessed on strict mode \
                 functions or the arguments objects for calls to them",
            )]);
        }
    }
    // The `callee` of a strict arguments object, and the intrinsic called on nothing.
    run_test_actions([
        TestAction::assert_native_error(
            "(function () { 'use strict'; return arguments.callee; })()",
            JsNativeErrorKind::Type,
            "'caller', 'callee', and 'arguments' properties may not be accessed on strict mode \
             functions or the arguments objects for calls to them",
        ),
        TestAction::assert_native_error(
            "Object.getOwnPropertyDescriptor(Function.prototype, 'caller').get()",
            JsNativeErrorKind::Type,
            "'caller', 'callee', and 'arguments' properties may not be accessed on strict mode \
             functions or the arguments objects for calls to them",
        ),
    ]);
}

#[test]
fn native_function_in_callers_realm_sees_the_realm_that_called_it() {
    use crate::object::FunctionObjectBuilder;
    use crate::{Context, JsValue, NativeFunction, Source, js_string};

    // Whether the realm that is current inside the function is the one whose global has `marker`.
    let probe = NativeFunction::from_fn_ptr(|_, _, context| {
        context.global_object().get(js_string!("marker"), context)
    });
    let context = &mut Context::default();
    let own = context.realm().clone();
    let other = context.create_realm().unwrap();
    for (realm, marker) in [(&own, "own"), (&other, "other")] {
        realm
            .global_object()
            .set(js_string!("marker"), js_string!(marker), true, context)
            .unwrap();
    }
    let fixed = FunctionObjectBuilder::new(&own, probe.clone()).build();
    let callers = FunctionObjectBuilder::new(&own, probe)
        .in_callers_realm()
        .build();
    for (name, function) in [("fixed", fixed), ("callers", callers)] {
        other
            .global_object()
            .set(js_string!(name), function, true, context)
            .unwrap();
    }
    context.enter_realm(other);
    for (source, expected) in [
        ("fixed()", "own"),
        ("callers()", "other"),
        // Through a proxy trap, which is what it is for.
        ("new Proxy({}, { get: callers }).x", "other"),
        ("new Proxy({}, { get: fixed }).x", "own"),
    ] {
        let value = context
            .eval(Source::from_bytes(source))
            .unwrap_or_else(|error| panic!("{source}: {error}"));
        assert_eq!(value, JsValue::from(js_string!(expected)), "{source}");
    }
}
