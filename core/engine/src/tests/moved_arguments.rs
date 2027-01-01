//! A call of a plain function copies the arguments that its code begins by reading (topic `moved-arguments`).

use indoc::indoc;

use crate::builtins::function::OrdinaryFunction;
use crate::{Context, JsValue, Source, TestAction, run_test_actions};

/// How many arguments a call of the function that `source` gives copies itself.
fn moved(source: &str) -> u16 {
    let value = Context::default()
        .eval(Source::from_bytes(source))
        .expect("the source must run");
    let object = value.as_object().expect("a function");
    let function = object
        .downcast_ref::<OrdinaryFunction>()
        .expect("an ordinary function");
    function.code.moved_arguments()
}

#[test]
fn only_a_plain_function() {
    assert_eq!(moved("(function (a, b) { return a; })"), 2);
    assert_eq!(moved("((a) => a)"), 1);
    assert_eq!(moved("({ m(a, b, c) {} }).m"), 3);
    assert_eq!(moved("(function () {})"), 0);
    assert_eq!(moved("(function (a, ...rest) {})"), 1);
    assert_eq!(moved("(function (a, b = 1) {})"), 1);
    assert_eq!(moved("(function* (a) {})"), 0);
    assert_eq!(moved("(async function (a) {})"), 0);
    assert_eq!(moved("(async (a) => a)"), 0);
    assert_eq!(moved("(class { constructor(a) {} })"), 0);
    // No more than the flags can count.
    let names: Vec<String> = (0..20).map(|i| format!("a{i}")).collect();
    assert_eq!(moved(&format!("(function ({}) {{}})", names.join(","))), 15);
}

/// The frame of a call begins behind the opcodes whose work the call has done.
#[test]
#[cfg(not(feature = "trace"))]
fn the_code_starts_behind_what_was_copied() {
    for given in [0, 2, 3, 5] {
        let context = &mut Context::default();
        let value = context
            .eval(Source::from_bytes("(function (a, b, c) { return b; })"))
            .expect("the source must run");
        let object = value.as_object().expect("a function");
        let arguments: Vec<JsValue> = (0..given).map(|i| JsValue::new(100 + i)).collect();
        context.vm.stack.push(JsValue::undefined());
        context.vm.stack.push(value.clone());
        context
            .vm
            .stack
            .calling_convention_push_arguments(&arguments);
        object
            .__call__(arguments.len())
            .resolve(context)
            .expect("the call must work");

        // Three `GetArgument` of nine bytes each.
        assert_eq!(context.vm.frame().pc, 27);
        let count = context.vm.frame().code_block.register_count as usize;
        let registers: Vec<JsValue> = (0..count)
            .map(|i| context.vm.get_register(i).clone())
            .collect();
        for argument in arguments.iter().take(3) {
            assert!(registers.contains(argument), "{given}: {registers:?}");
        }
        // They are copied: the arguments stay where they were pushed.
        assert_eq!(
            context.vm.stack.get_arguments(context.vm.frame()),
            arguments.as_slice()
        );
    }
}

#[test]
fn the_arguments_arrive() {
    let many = indoc! {r"
        const names = Array.from({ length: 20 }, (_, i) => 'a' + i);
        const many = Function(...names, 'return [' + names + '].join()');
        many(...names.keys())
    "};
    run_test_actions([
        TestAction::assert_eq(
            "(function (a, b, c) { return [a, b, c].join(); })(1)",
            crate::js_str!("1,,"),
        ),
        TestAction::assert_eq(
            "(function (a, b) { return [a, b].join(); })(1, 2, 3, 4)",
            crate::js_str!("1,2"),
        ),
        TestAction::assert_eq("(function (a, a) { return a; })(1, 2)", 2),
        TestAction::assert_eq("(function (a) { arguments[0] = 5; return a; })(1)", 5),
        TestAction::assert_eq(
            "(function (a) { 'use strict'; arguments[0] = 5; return a + arguments[0]; })(1)",
            6,
        ),
        TestAction::assert_eq(
            "(function (a, ...r) { return a + r.join(); })(1, 2, 3)",
            crate::js_str!("12,3"),
        ),
        TestAction::assert_eq("(function (a) { return () => a; })(6)()", 6),
        TestAction::assert_eq("(function (a, b) { return eval('a + b'); })(3, 4)", 7),
        TestAction::assert_eq("(function (a, b = a) { return a + b; })(3)", 6),
        TestAction::assert_eq(
            many,
            crate::js_str!("0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19"),
        ),
    ]);
}

#[test]
fn a_collection_at_every_allocation_finds_nothing() {
    boa_gc::control::set_growth(false);
    boa_gc::control::set_threshold(0);
    run_test_actions([TestAction::assert_eq(
        indoc! {r"
            function join(a, b, c) { const made = { a, b, c }; return made.a.x + made.b.x + made.c; }
            let all = '';
            for (let i = 0; i < 20; i++) all = join({ x: 'a' + i }, { x: 'b' }, [i]);
            all
        "},
        crate::js_str!("a19b19"),
    )]);
}
