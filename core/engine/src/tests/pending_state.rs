//! What the engine keeps while a script runs in between (topic `pending-state`).

use crate::{TestAction, js_string, run_test_actions};

#[test]
fn the_active_function_is_there_again_after_a_built_in_inside() {
    run_test_actions([
        TestAction::run(
            r#"
            function same(inside) {
                const re = /a/;
                Object.defineProperty(re, Symbol.match, { get() { inside(); return true; } });
                return RegExp(re) === re;
            }
            "#,
        ),
        TestAction::assert("same(() => Math.abs(1))"),
        TestAction::assert("same(() => Reflect.construct(Object, []))"),
        TestAction::assert("same(() => { try { null.x; Symbol() + 1; } catch {} })"),
        TestAction::assert("same(() => { try { Reflect.construct(1); } catch {} })"),
        TestAction::assert("same(() => [3, 1, 2].sort((a, b) => Math.sign(a - b)))"),
    ]);
}

#[test]
fn a_pending_return_survives_the_look_up_of_an_iterators_return() {
    run_test_actions([
        TestAction::run(
            r#"
            function iterable(look) {
                const iterator = { next() { return { done: false }; } };
                return {
                    [Symbol.iterator]() {
                        return new Proxy(iterator, {
                            get(target, key) { return key === "return" ? look() : target[key]; },
                        });
                    },
                };
            }
            const there = () => function () { return {}; };
            const missing = () => { (function () { return 5; })(); return undefined; };
            function* pattern(from) { [{} = yield] = from; }
            function* declared(from) { const [{} = yield] = from; }
            function* loop(from) { for (const x of from) yield x; }
            function given(generator, look) {
                const g = generator(iterable(look));
                g.next();
                const result = g.return(777);
                return result.value + " " + result.done;
            }
            "#,
        ),
        TestAction::assert_eq("given(pattern, there)", js_string!("777 true")),
        TestAction::assert_eq("given(pattern, missing)", js_string!("777 true")),
        TestAction::assert_eq("given(declared, there)", js_string!("777 true")),
        TestAction::assert_eq("given(declared, missing)", js_string!("777 true")),
        TestAction::assert_eq("given(loop, there)", js_string!("777 true")),
        TestAction::assert_eq("given(loop, missing)", js_string!("777 true")),
    ]);
}
