//! What the standard has and Boa 0.22.0 built only with the feature `experimental`.

use crate::{TestAction, js_string, run_test_actions};

#[test]
fn from_async_is_error_and_pause_need_no_feature() {
    run_test_actions([
        TestAction::run(
            "var out; Array.fromAsync([Promise.resolve(1), 2], x => x * 10).then(a => out = a.join())",
        ),
        TestAction::inspect_context(|context| context.run_jobs().unwrap()),
        TestAction::assert_eq("out", js_string!("10,20")),
        TestAction::run(
            "Array.fromAsync({ length: 2, 0: 'a', 1: Promise.resolve('b') }).then(a => out = a.join())",
        ),
        TestAction::inspect_context(|context| context.run_jobs().unwrap()),
        TestAction::assert_eq("out", js_string!("a,b")),
        TestAction::assert("Error.isError(new TypeError()) && !Error.isError({ name: 'Error' })"),
        TestAction::assert_eq("Atomics.pause(3)", crate::JsValue::undefined()),
    ]);
}
