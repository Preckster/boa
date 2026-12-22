use boa_macros::js_str;
use indoc::indoc;

use crate::{JsNativeErrorKind, TestAction, run_test_actions};

#[test]
// https://github.com/boa-dev/boa/issues/2317
fn fun_block_eval_2317() {
    run_test_actions([
        TestAction::assert_eq(
            indoc! {r#"
                (function(y){
                    {
                        eval("var x = 'inner';");
                    }
                    return y + x;
                })("arg");
            "#},
            js_str!("arginner"),
        ),
        TestAction::assert_eq(
            indoc! {r#"
                (function(y = "default"){
                    {
                        eval("var x = 'inner';");
                    }
                    return y + x;
                })();
            "#},
            js_str!("defaultinner"),
        ),
    ]);
}

#[test]
// https://github.com/boa-dev/boa/issues/2719
fn with_env_not_panic() {
    run_test_actions([TestAction::assert_native_error(
        indoc! {r#"
            with({ p1:1,  }) {k[oa>>2]=d;}
            {
            let a12345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890 = 1,
                b = "";
            }
        "#},
        JsNativeErrorKind::Reference,
        "k is not defined",
    )]);
}

#[test]
// https://github.com/boa-dev/boa/issues/4350
fn indirect_eval_function_var_binding_4350() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            var t = [];

            var s1 = `
            function core() { t.push(1) }

            core.prototype.a = function () { t.push(2) }
            core.prototype.b = function () { t.push(3) }
            `;
            var s2 = `
            function core() { t.push(1) }

            core.prototype.a = function () { t.push(2) }
            core.prototype.b = function () { t.push(3) }
            var core = new core();
            `;
            var s3 = `
            function core() { t.push(1) }
            var core = new core();
            `;

            function run_ctx(s) {
                (1,eval)(s);
            }

            function test() {
                run_ctx(s1);
                var core1 = new core();

                run_ctx(s2);
                var core2 = core;

                run_ctx(s3);
                var core3 = core;
                return [core1, core2, core3].toString();
            }

            test();
        "#},
        js_str!("[object Object],[object Object],[object Object]"),
    )]);
}

#[test]
// https://github.com/boa-dev/boa/issues/5333
fn eval_created_bindings_can_be_deleted_5333() {
    run_test_actions([
        TestAction::assert_eq(
            indoc! {r#"
                (function() {
                    var initial = null;
                    var deleted = null;
                    var postDeletion;
                    eval('initial = x; deleted = delete x; postDeletion = function() { x; }; var x;');
                    try {
                        postDeletion();
                        return 'no throw';
                    } catch (e) {
                        return String(initial) + ':' + String(deleted) + ':' + e.name;
                    }
                }());
            "#},
            js_str!("undefined:true:ReferenceError"),
        ),
        TestAction::assert_eq(
            indoc! {r#"
                (function() {
                    var initial;
                    var deleted = null;
                    var postDeletion;
                    eval('initial = f; deleted = delete f; postDeletion = function() { f; }; function f() { return 33; }');
                    try {
                        postDeletion();
                        return 'no throw';
                    } catch (e) {
                        return typeof initial + ':' + String(initial()) + ':' + String(deleted) + ':' + e.name;
                    }
                }());
            "#},
            js_str!("function:33:true:ReferenceError"),
        ),
        TestAction::assert_eq(
            indoc! {r#"
                (function() {
                    delete globalThis.x;
                    eval('delete x; var x = 1;');
                    var result = typeof globalThis.x + ':' + String(globalThis.x);
                    delete globalThis.x;
                    return result;
                }());
            "#},
            js_str!("number:1"),
        ),
        TestAction::assert_eq(
            indoc! {r#"
                (function() {
                    delete globalThis.x;
                    var result = eval('var x = delete x; x;');
                    var global = globalThis.x;
                    delete globalThis.x;
                    return String(result) + ':' + String(global);
                }());
            "#},
            js_str!("true:true"),
        ),
        TestAction::assert_eq(
            indoc! {r#"
                (function() {
                    delete globalThis.x;
                    var x = 'outer';
                    var result = (function() {
                        return eval('var x = delete x; x;');
                    }());
                    var global = globalThis.x;
                    delete globalThis.x;
                    return String(result) + ':' + String(x) + ':' + String(global);
                }());
            "#},
            js_str!("true:true:undefined"),
        ),
        TestAction::assert_eq(
            indoc! {r#"
                (function() {
                    delete globalThis.x;
                    eval('var x; delete x;');
                    eval('var x = 2;');
                    var result = String(x) + ':' + String(globalThis.x);
                    delete globalThis.x;
                    return result;
                }());
            "#},
            js_str!("2:undefined"),
        ),
        TestAction::assert_eq(
            indoc! {r#"
                (function() {
                    delete globalThis.f;
                    eval('function f() {}; delete f;');
                    eval('function f() { return 2; }');
                    var result = String(f()) + ':' + String(globalThis.f);
                    delete globalThis.f;
                    return result;
                }());
            "#},
            js_str!("2:undefined"),
        ),
    ]);
}

#[test]
fn direct_eval_reads_the_name_of_a_function_expression() {
    run_test_actions([
        // The smallest of the programs that panicked.
        TestAction::assert_eq(
            "(function f() { 'use strict'; return eval('() => typeof f'); })()()",
            js_str!("function"),
        ),
        TestAction::assert_eq(
            "(function f() { return typeof eval('f'); })()",
            js_str!("function"),
        ),
        TestAction::assert_eq(
            "typeof (function* g() { 'use strict'; yield eval('g'); })().next().value",
            js_str!("function"),
        ),
        TestAction::assert_eq(
            "var h; (async function f() { 'use strict'; h = typeof eval('f'); })(); h",
            js_str!("function"),
        ),
        TestAction::assert_eq(
            "var i; (async function* f() { 'use strict'; i = typeof eval('f'); })().next(); i",
            js_str!("function"),
        ),
        TestAction::assert_eq(
            "(function f(a = eval('typeof f')) { return a; })()",
            js_str!("function"),
        ),
    ]);
}

#[test]
fn direct_eval_in_a_class_or_object_reads_the_bindings_around_it() {
    // Every case is in a function of its own: its `x` is a local of that function.
    let cases = [
        "return { m() { return eval('x'); } }.m();",
        "return { get m() { return eval('x'); } }.m;",
        "return { m(a = eval('x')) { return a; } }.m();",
        "return { *m() { yield eval('x'); } }.m().next().value;",
        "return { m() { return eval('() => x'); } }.m()();",
        "return Object.keys({ [eval('x')]() {} })[0];",
        "return new (class { m() { return eval('x'); } })().m();",
        "return (class { static m() { return eval('x'); } }).m();",
        "class C { #p() { return eval('x'); } m() { return this.#p(); } } return new C().m();",
        "return new (class { f = eval('x'); })().f;",
        "return (class { static f = eval('x'); }).f;",
        "return new (class { #f = eval('x'); g() { return this.#f; } })().g();",
        "return (class { static #f = eval('x'); static g() { return this.#f; } }).g();",
        "var r; class C { static { r = eval('x'); } } return r;",
        "var C = class { [eval('x')]() {} }; return Object.getOwnPropertyNames(C.prototype)[1];",
    ];
    run_test_actions(cases.map(|case| {
        TestAction::assert_eq(
            format!("(function () {{ var x = 'v'; {case} }})()"),
            js_str!("v"),
        )
    }));
    // The same for the bindings of a block.
    run_test_actions([
        TestAction::assert_eq(
            "(function () { var r; { let x = 'v'; r = { m() { return eval('x'); } }.m(); } return r; })()",
            js_str!("v"),
        ),
        TestAction::assert_eq(
            "(function () { var r; for (let x of ['v']) { r = { m() { return eval('x'); } }.m(); } return r; })()",
            js_str!("v"),
        ),
    ]);
}
