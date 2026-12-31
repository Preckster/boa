use boa_macros::js_str;
use indoc::indoc;

use crate::{TestAction, run_test_actions};

#[test]
fn class_field_initializer_name_static() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class C {
                static a = function() {};
                static ["b"] = function() {};
                static #c = function() {};
                static c = this.#c
            }
        "#}),
        TestAction::assert_eq("C.a.name", js_str!("a")),
        TestAction::assert_eq("C.b.name", js_str!("b")),
        TestAction::assert_eq("C.c.name", js_str!("#c")),
    ]);
}

#[test]
fn class_field_initializer_name() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class C {
                a = function() {};
                ["b"] = function() {};
                #c = function() {};
                c = this.#c
            }
            let c = new C();
        "#}),
        TestAction::assert_eq("c.a.name", js_str!("a")),
        TestAction::assert_eq("c.b.name", js_str!("b")),
        TestAction::assert_eq("c.c.name", js_str!("#c")),
    ]);
}

#[test]
fn class_superclass_from_regex_error() {
    run_test_actions([TestAction::assert_native_error(
        "class A extends /=/ {}",
        crate::JsNativeErrorKind::Type,
        "superclass must be a constructor",
    )]);
}

// https://github.com/boa-dev/boa/issues/3055
#[test]
fn class_can_access_super_from_static_initializer() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class a {
                static field = "super field";
            }

            class b extends a {
                static #field = super.field;
                static get field() {
                    return this.#field;
                }
            }

            class c extends a {
                static field = super.field;
            }

        "#}),
        TestAction::assert_eq("a.field", js_str!("super field")),
        TestAction::assert_eq("b.field", js_str!("super field")),
        TestAction::assert_eq("c.field", js_str!("super field")),
    ]);
}

#[test]
fn class_instance_field_initializer_reads_super_from_the_parent_prototype() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class A {
                m() { return "method of " + this.constructor.name; }
                get g() { return "getter"; }
                static m() { return "static"; }
            }

            class B extends A {
                plain = super.m();
                arrow = (() => super.m())();
                bound = (() => super.m.bind(this))();
                later = () => super.m();
                getter = super.g;
                evaluated = eval("super.m()");
                #private = super.m();
                get private() { return this.#private; }
                static stat = (() => super.m())();
            }

            let b = new B();
        "#}),
        TestAction::assert_eq("b.plain", js_str!("method of B")),
        TestAction::assert_eq("b.arrow", js_str!("method of B")),
        TestAction::assert_eq("b.bound()", js_str!("method of B")),
        TestAction::assert_eq("b.later()", js_str!("method of B")),
        TestAction::assert_eq("b.getter", js_str!("getter")),
        TestAction::assert_eq("b.evaluated", js_str!("method of B")),
        TestAction::assert_eq("b.private", js_str!("method of B")),
        TestAction::assert_eq("B.stat", js_str!("static")),
    ]);
}

// https://github.com/boa-dev/boa/issues/4400
#[test]
fn class_in_constructor() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class C {
                constructor() {
                    class D {}
                    this.v = D.name.toString()
                }
            }
            let c = new C()

        "#}),
        TestAction::assert_eq("c.v", js_str!("D")),
    ]);
}

// https://github.com/boa-dev/boa/issues/4555
#[test]
fn nested_class_in_class_expression_constructor() {
    run_test_actions([TestAction::run(
        "new (class { constructor() { class D {} } })();",
    )]);
}

// https://github.com/boa-dev/boa/issues/4555
#[test]
fn nested_class_in_static_block() {
    run_test_actions([TestAction::run("(class { static { class D {} } });")]);
}

#[test]
fn property_initializer_reference_escaped_variable() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function run() {
                const x = "D";
                class C {
                    a = x;
                    static b = x;
                    #c = x;
                    static #d = x;

                    getC() { return this.#c }
                    static getD() { return C.#d }
                }
                return C
            }
            var Z = run();
            var z = new Z();
        "#}),
        TestAction::assert_eq("z.a", js_str!("D")),
        TestAction::assert_eq("Z.b", js_str!("D")),
        TestAction::assert_eq("z.getC()", js_str!("D")),
        TestAction::assert_eq("Z.getD()", js_str!("D")),
    ]);
}

#[test]
fn private_field_initializer_reference_non_escaped_variable() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function outer() {
                let x = 1;
                class C {
                    #p = x;
                    m() { return this.#p; }
                }
                return new C().m();
            }
        "#}),
        TestAction::assert_eq("outer()", 1),
    ]);
}

// https://github.com/boa-dev/boa/issues/4605
#[test]
fn class_boolean_literal_method_names() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class A {
                true() { return 1; }
                false() { return 2; }
                null() { return 3; }
            }
            var a = new A();
        "#}),
        TestAction::assert_eq("a.true()", 1),
        TestAction::assert_eq("a.false()", 2),
        TestAction::assert_eq("a.null()", 3),
    ]);
}

// https://github.com/boa-dev/boa/issues/4605
#[test]
fn class_boolean_literal_static_method_names() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class B {
                static true() { return 10; }
                static false() { return 20; }
            }
        "#}),
        TestAction::assert_eq("B.true()", 10),
        TestAction::assert_eq("B.false()", 20),
    ]);
}

// https://github.com/boa-dev/boa/issues/4605
#[test]
fn class_boolean_literal_getter_setter_names() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class C {
                get true() { return this._true; }
                set true(v) { this._true = v; }
                get false() { return this._false; }
                set false(v) { this._false = v; }
            }
            var c = new C();
            c.true = 42;
            c.false = 84;
        "#}),
        TestAction::assert_eq("c.true", 42),
        TestAction::assert_eq("c.false", 84),
    ]);
}

/// 15.7.14 `ClassDefinitionEvaluation`: the name of a class is bound before the heritage and the
/// computed element names are evaluated, and has no value until after them.
#[test]
fn class_name_has_no_value_in_heritage_and_computed_names() {
    let early = [
        "class A extends A {}",
        "class A extends (A, Object) {}",
        "class A { [A.name]() {} }",
        "class A { static [A.name]() {} }",
        "class A { get [A.name]() { return 1; } }",
        "class A { static set [A.name](v) {} }",
        "class A { [A] = 1; }",
        "class A { static [A] = 1; }",
        "class A { [(() => A.name)()]() {} }",
        "(class A { [A.name]() {} })",
        "(class A { static [A] = 1; })",
        "(function () { class A { [A.name]() {} } })()",
        "(function () { (class A extends A {}); })()",
    ];
    run_test_actions(early.map(|source| {
        TestAction::assert(format!(
            "try {{ {source}; false }} catch (e) {{ e instanceof ReferenceError }}"
        ))
    }));
}

#[test]
fn class_name_has_its_value_in_static_elements_and_later() {
    run_test_actions([
        TestAction::assert("class A { static x = A.name; } A.x === 'A'"),
        TestAction::assert("let n; class B { static { n = B.name; } } n === 'B'"),
        TestAction::assert("class C { static [`x`] = C; static { this.y = C.x; } } C.y === C"),
        TestAction::assert(
            "(function () { let f; class D { [(f = () => D, 'm')]() {} } return f() === D; })()",
        ),
        TestAction::assert(
            "(function () { class E { m() { return E; } } return new E().m() === E; })()",
        ),
    ]);
}

#[test]
fn private_accessors_read_super_from_the_parent() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class A {
                m() { return 'A.m'; }
                static m() { return 'static A.m'; }
            }
            class B extends A {
                m() { return 'B.m'; }
                static m() { return 'static B.m'; }
                get #p() { return super.m(); }
                set #s(v) { this.seen = super.m(); }
                read() { return this.#p; }
                write() { this.#s = 1; return this.seen; }
                static get #q() { return super.m(); }
                static set #t(v) { this.seen = super.m(); }
                static read(self) { return self.#q; }
                static write(self) { self.#t = 1; return self.seen; }
            }
        "#}),
        TestAction::assert_eq("new B().read()", js_str!("A.m")),
        TestAction::assert_eq("new B().write()", js_str!("A.m")),
        TestAction::assert_eq("B.read(B)", js_str!("static A.m")),
        TestAction::assert_eq("B.write(B)", js_str!("static A.m")),
    ]);
}

#[test]
fn static_private_method_reads_super_from_the_parent_class() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class A { static m() { return 'static A.m'; } }
            class B extends A {
                static m() { return 'static B.m'; }
                static #p() { return super.m(); }
                static call(self) { return this.#p.call(self); }
            }
        "#}),
        TestAction::assert_eq("B.call(B)", js_str!("static A.m")),
        TestAction::assert_eq("B.call({})", js_str!("static A.m")),
    ]);
}

#[test]
fn static_field_throws_if_property_cannot_be_defined() {
    const CANNOT_DEFINE: &str = "failed to define own property";
    let non_configurable = |field: &str| {
        TestAction::assert_native_error(
            format!(
                "(class {{
                    static {{
                        Object.defineProperty(this, 'x', {{ value: 1, configurable: false }});
                    }}
                    {field}
                }})"
            ),
            crate::JsNativeErrorKind::Type,
            CANNOT_DEFINE,
        )
    };

    run_test_actions([
        non_configurable("static x = 2;"),
        non_configurable("static x;"),
        non_configurable("static x = () => {};"),
        non_configurable("static ['x'] = 2;"),
        TestAction::assert_native_error(
            "(class { static { Object.freeze(this); } static x = 2; })",
            crate::JsNativeErrorKind::Type,
            CANNOT_DEFINE,
        ),
        // Defining a field again is allowed while the property is configurable.
        TestAction::assert_eq("(class { static x = 1; static x = 2; }).x", 2),
    ]);
}
