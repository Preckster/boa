use indoc::indoc;

use crate::{
    Context, JsNativeErrorKind, TestAction, builtins::weak_map::NativeWeakMap, js_string,
    run_test_actions,
};

/// How many symbol keys the `WeakMap` in the global `map` holds.
fn symbol_entries(context: &mut Context) -> usize {
    context
        .global_object()
        .get(js_string!("map"), context)
        .unwrap()
        .as_object()
        .unwrap()
        .downcast_ref::<NativeWeakMap>()
        .unwrap()
        .symbol_entries()
}

#[test]
fn symbols_as_weak_keys() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var key = Symbol("k"), other = Symbol("k");
            var map = new WeakMap([[key, { v: 1 }]]);
            var set = new WeakSet([key, Symbol.iterator]);
            var ref = new WeakRef(key);
        "#}),
        TestAction::inspect_context(|_| boa_gc::force_collect()),
        TestAction::assert("map.get(key).v === 1 && map.has(key) && !map.has(other)"),
        TestAction::assert("set.has(key) && set.has(Symbol.iterator) && !set.has(other)"),
        TestAction::assert("ref.deref() === key"),
        TestAction::assert("map.getOrInsert(key, 2).v === 1 && map.getOrInsert(other, 2) === 2"),
        TestAction::assert("map.getOrInsertComputed(Symbol.match, () => 3) === 3"),
        TestAction::assert("map.delete(key) && !map.delete(key) && map.get(key) === undefined"),
        TestAction::assert("set.delete(key) && !set.delete(key) && !set.has(key)"),
    ]);
}

#[test]
fn symbols_in_a_finalization_registry() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var calls = 0;
            var registry = new FinalizationRegistry(() => calls++);
            var token = Symbol("token");
            registry.register(Symbol("target"), 1, token);
            registry.register({}, 2, Symbol.iterator);
        "#}),
        TestAction::assert("!registry.unregister(Symbol('token'))"),
        TestAction::assert("registry.unregister(token) && !registry.unregister(token)"),
        TestAction::assert("registry.unregister(Symbol.iterator)"),
        TestAction::inspect_context(|_| boa_gc::force_collect()),
        TestAction::inspect_context(|context| context.run_jobs().unwrap()),
        TestAction::assert_eq("calls", 0),
    ]);
}

#[test]
fn registered_symbols_are_not_held_weakly() {
    let refused = [
        "new WeakMap().set(Symbol.for('a'), 1)",
        "new WeakMap().getOrInsert(Symbol.for('a'), 1)",
        "new WeakMap().getOrInsertComputed(Symbol.for('a'), () => 1)",
        "new WeakSet().add(Symbol.for('a'))",
        "new WeakRef(Symbol.for('a'))",
        "new FinalizationRegistry(() => {}).register(Symbol.for('a'))",
        "new FinalizationRegistry(() => {}).register({}, 1, Symbol.for('a'))",
        "new FinalizationRegistry(() => {}).unregister(Symbol.for('a'))",
    ];
    run_test_actions(refused.map(|source| {
        TestAction::assert_native_error(source, JsNativeErrorKind::Type, error_message(source))
    }));
    run_test_actions([TestAction::assert(indoc! {r#"
        const key = Symbol.for('a');
        !new WeakMap().has(key) && new WeakMap().get(key) === undefined
            && !new WeakMap().delete(key) && !new WeakSet().has(key) && !new WeakSet().delete(key)
    "#})]);
}

fn error_message(source: &str) -> &'static str {
    if source.contains(".set(") {
        "WeakMap.set: the key must be an object or a symbol that is not registered, got `symbol`"
    } else if source.contains("getOrInsertComputed") {
        "WeakMap.getOrInsertComputed: the key must be an object or a symbol that is not registered, got `symbol`"
    } else if source.contains("getOrInsert") {
        "WeakMap.getOrInsert: the key must be an object or a symbol that is not registered, got `symbol`"
    } else if source.contains("WeakSet") {
        "WeakSet.add: the value must be an object or a symbol that is not registered, got `symbol`"
    } else if source.contains("WeakRef") {
        "WeakRef: the target must be an object or a symbol that is not registered, got `symbol`"
    } else if source.contains(".unregister(") {
        "FinalizationRegistry.prototype.unregister: `unregisterToken` must be an object or a symbol that is not registered"
    } else if source.contains("1, Symbol") {
        "FinalizationRegistry.prototype.register: `unregisterToken` must be an object, a symbol that is not registered, or undefined"
    } else {
        "FinalizationRegistry.prototype.register: `target` must be an object or a symbol that is not registered"
    }
}

#[test]
fn entries_of_lost_symbols_are_thrown_out() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var map = new WeakMap();
            var kept = [];
            for (let i = 0; i < 40; i++) {
                const key = Symbol();
                kept.push(key);
                map.set(key, i);
            }
            for (let i = 0; i < 10000; i++) {
                map.set(Symbol(), i);
            }
        "#}),
        TestAction::assert("kept.every((key, i) => map.get(key) === i)"),
        TestAction::inspect_context(|context| {
            let entries = symbol_entries(context);
            assert!((40..=200).contains(&entries), "{entries} entries");
        }),
    ]);
}
