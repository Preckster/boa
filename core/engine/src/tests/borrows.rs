//! No built-in holds the borrow of an object while code of the script can run.
//!
//! Code that runs inside a built-in (a conversion, a getter, a callback, an iterator, a species
//! constructor, a proxy trap) may read or write the object that the built-in works on. If the
//! built-in holds a borrow of that object then, the engine panics (`Object already borrowed`).
//!
//! [`every_built_in`] calls every built-in that it finds from the global object, on every kind of
//! object, with arguments whose conversions do exactly that. It needs no list of methods, so it
//! covers a new one by itself; a new constructor needs one line in `borrows/harness.js`, and the
//! test fails until it has it. The other tests here are one for each place that was wrong.

use std::{
    cell::RefCell,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};

use indoc::indoc;

use crate::{Context, JsValue, NativeFunction, Source, TestAction, js_string, run_test_actions};

/// Runs the harness, leaving out the calls in `skip`. Returns the call that stopped the engine.
fn sweep(skip: &[String]) -> Result<i32, (String, String)> {
    let current = Rc::new(RefCell::new(String::new()));
    let mut context = Context::default();
    let mark = {
        let current = current.clone();
        // SAFETY: the closure holds no value that the collector has to trace.
        unsafe {
            NativeFunction::from_closure(move |_, args, context| {
                let label = args
                    .first()
                    .cloned()
                    .unwrap_or_default()
                    .to_string(context)?;
                *current.borrow_mut() = label.to_std_string_escaped();
                Ok(JsValue::undefined())
            })
        }
    };
    context
        .register_global_builtin_callable(js_string!("__mark"), 1, mark)
        .expect("registers");
    let skip = skip
        .iter()
        .map(|label| format!("{label:?}"))
        .collect::<Vec<_>>()
        .join(",");
    let run = format!("sweep(new Set([{skip}]))");

    let result = catch_unwind(AssertUnwindSafe(|| {
        context.eval(Source::from_bytes(include_str!("borrows/harness.js")))?;
        let calls = context.eval(Source::from_bytes(&run))?;
        context.run_jobs()?;
        calls.to_i32(&mut context)
    }));
    let label = current.borrow().clone();
    match result {
        Ok(Ok(calls)) => Ok(calls),
        Ok(Err(error)) => Err((label, error.to_string())),
        Err(panic) => {
            let message = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(ToString::to_string))
                .unwrap_or_default();
            Err((label, message))
        }
    }
}

#[test]
fn every_built_in() {
    let mut skip = Vec::new();
    let mut failures = Vec::new();
    loop {
        match sweep(&skip) {
            Ok(calls) => {
                // The harness found the built-ins: it did not pass for having nothing to do.
                assert!(!failures.is_empty() || calls > 10_000, "only {calls} calls");
                break;
            }
            Err((label, message)) => {
                failures.push(format!("{label}: {message}"));
                if skip.contains(&label) || failures.len() == 40 {
                    break;
                }
                skip.push(label);
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn check(script: &'static str) {
    run_test_actions([TestAction::assert(script)]);
}

#[test]
fn data_view_get() {
    check(indoc! {r#"
        var v = new DataView(new ArrayBuffer(8));
        v.getInt8({ valueOf() { v.x = 1; return 0; } }) === 0 && v.x === 1
    "#});
}

#[test]
fn data_view_set() {
    check(indoc! {r#"
        var v = new DataView(new ArrayBuffer(8));
        v.setInt8({ valueOf() { v.x = 1; return 0; } }, { valueOf() { v.y = 1; return 7; } });
        v.getInt8(0) === 7 && v.x === 1 && v.y === 1
    "#});
}

#[test]
fn array_iterator_length_and_element() {
    check(indoc! {r#"
        var it = Array.prototype.values.call({
            get length() { it.x = 1; return 1; },
            get 0() { it.y = 1; return it.x + it.y; },
        });
        it.next().value === 2 && it.next().done
    "#});
}

#[test]
fn array_iterator_next_from_a_getter() {
    check(indoc! {r#"
        var it = [].values.call({ length: 2, get 0() { return it.next().value + 1; }, 1: 10 });
        it.next().value === 11 && it.next().done
    "#});
}

#[test]
fn regexp_string_iterator() {
    check(indoc! {r#"
        var it;
        var exec = RegExp.prototype.exec;
        RegExp.prototype.exec = function (s) { it.x = 1; return exec.call(this, s); };
        it = 'aa'.matchAll(/a/g);
        [...it].length === 2 && it.x === 1
    "#});
}

#[test]
fn regexp_string_iterator_that_is_not_global() {
    check(indoc! {r#"
        var it;
        var exec = RegExp.prototype.exec;
        RegExp.prototype.exec = function (s) { it.x = 1; return exec.call(this, s); };
        it = RegExp.prototype[Symbol.matchAll].call(/a/, 'aa');
        it.next().value[0] === 'a' && it.next().done
    "#});
}

#[test]
fn class_field_initializer_writes_to_the_class() {
    check(indoc! {r#"
        class A { x = (A.y = 1); #z = (A.w = 2); z() { return this.#z; } }
        var a = new A();
        a.x === 1 && a.z() === 2 && A.y === 1 && A.w === 2
    "#});
}

#[test]
fn class_field_initializer_after_super() {
    check(indoc! {r#"
        class B {}
        class A extends B { x = (A.y = 1); }
        new A().x === 1 && A.y === 1
    "#});
}

#[test]
fn instanceof_of_a_bound_function() {
    check(indoc! {r#"
        function f() {}
        var b = f.bind();
        Object.defineProperty(f, Symbol.hasInstance, { value() { b.x = 1; return true; } });
        ({}) instanceof b && b.x === 1
    "#});
}
