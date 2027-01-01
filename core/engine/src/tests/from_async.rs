//! What `Array.fromAsync` leaves behind: it resumes its steps in jobs, on a frame of their own.

use std::sync::atomic::Ordering;

use crate::{Context, JsResult, JsValue, NativeFunction, Source, js_string};

/// A promise that cannot be awaited: reading its `constructor` throws.
const BAD: &str = "function bad() {
    let p = Promise.resolve(1);
    Object.defineProperty(p, 'constructor', { get() { throw new Error('bad') } });
    return p;
}";

fn context() -> Context {
    let mut context = Context::default();
    context
        .eval(Source::from_bytes(
            "var out = ''; function say(x) { out += x + ';' }",
        ))
        .unwrap();
    context
}

fn eval(context: &mut Context, script: &str) -> JsValue {
    context.eval(Source::from_bytes(script)).unwrap()
}

/// Runs `script`, then the jobs, and looks at what was said and what is left.
fn case(script: &str, said: &str) {
    let mut context = context();
    eval(&mut context, BAD);
    let left = (context.vm.frames.len(), context.vm.stack.height());
    eval(&mut context, script);
    context.run_jobs().unwrap();
    assert_eq!(
        eval(&mut context, "out"),
        js_string!(said).into(),
        "{script}"
    );
    assert_eq!(
        left,
        (context.vm.frames.len(), context.vm.stack.height()),
        "{script}: frames and stack"
    );
}

#[test]
fn a_mapped_array() {
    case(
        "Array.fromAsync([1, Promise.resolve(2)], x => x + 1).then(a => say(a.join()))",
        "2,3;",
    );
}

#[test]
fn a_value_that_cannot_be_awaited_rejects() {
    for items in [
        "{ length: 1, 0: bad() }",
        "{ length: 2, 0: 1, 1: bad() }",
        "{ length: 2, 0: 1, 1: 2 }, bad",
    ] {
        case(
            &format!("Array.fromAsync({items}).then(() => say('ok'), e => say(e.message))"),
            "bad;",
        );
    }
    case(
        "var n = 0;
        var it = { [Symbol.asyncIterator]() { return {
            next() { return n++ ? bad() : { done: false, value: 1 } } } } };
        Array.fromAsync(it).then(() => say('ok'), e => say(e.message))",
        "bad;",
    );
}

#[test]
fn a_mapped_value_that_cannot_be_awaited_closes_the_iterator() {
    case(
        "var it = { [Symbol.asyncIterator]() { return {
            next() { return { done: false, value: 1 } },
            return() { say('closed'); return {} } } } };
        Array.fromAsync(it, bad).then(() => say('ok'), e => say(e.message))",
        "closed;bad;",
    );
}

#[test]
fn the_caller_goes_on_after_a_value_that_cannot_be_awaited() {
    case(
        "function f(a, b, c) {
            let x = a + b;
            Array.fromAsync({ length: 2, 0: 1, 1: bad() }).then(() => say('ok'), e => say(e.message));
            return x + c;
        }
        say(f(1, 2, 3));
        Promise.resolve().then().then().then().then().then(() => say('later'))",
        "6;bad;later;",
    );
}

#[test]
fn an_async_generator_that_calls_it_stays_whole() {
    case(
        "async function* g() {
            let p = Array.fromAsync([1, 2, 3]);
            yield 'a'; yield 'b'; yield 'c';
            say((await p).join());
        }
        (async () => { for await (const x of g()) say(x); say('end') })().catch(e => say(e))",
        "a;b;c;1,2,3;end;",
    );
    // The reader is slow, so that the jobs of `fromAsync` run while the generator waits.
    case(
        "async function* g() {
            Array.fromAsync([1, 2, 3]).then(a => say(a.join()));
            yield 'a'; yield 'b'; yield 'c';
        }
        (async () => {
            const i = g();
            for (let k = 0; k < 4; k++) {
                say((await i.next()).value);
                for (let j = 0; j < 20; j++) await 0;
            }
        })().catch(e => say(e))",
        "a;1,2,3;b;c;undefined;",
    );
}

#[test]
fn in_async_functions_jobs_and_itself() {
    case(
        "async function f(k) {
            let q = k * 2;
            let a = await Array.fromAsync([1, Promise.resolve(2)], async x => x * q);
            return a.join() + q;
        }
        f(5).then(say)",
        "10,2010;",
    );
    case(
        "Promise.resolve([1, 2]).then(Array.fromAsync.bind(Array)).then(a => say(a.join()))",
        "1,2;",
    );
    case(
        "Array.fromAsync([1, 2], x => Array.fromAsync([x, x * 10], y => y + 1))
            .then(a => say(JSON.stringify(a)))",
        "[[2,11],[3,21]];",
    );
}

/// The host stops the mapping function; no frame may be left and no script may run after it.
fn stopped(items: &str) {
    #[allow(clippy::unnecessary_wraps)]
    fn stop(_: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        context.interrupt_flag().store(true, Ordering::SeqCst);
        Ok(JsValue::undefined())
    }
    let mut context = context();
    context
        .register_global_callable(js_string!("stop"), 0, NativeFunction::from_fn_ptr(stop))
        .unwrap();
    let left = (context.vm.frames.len(), context.vm.stack.height());
    eval(
        &mut context,
        &format!(
            "Array.fromAsync({items}, () => {{ stop(); for (;;) {{}} }})
                .then(() => say('ok'), e => say('caught ' + e))"
        ),
    );
    assert!(context.run_jobs().is_err(), "{items}: not stopped");
    context.interrupt_flag().store(false, Ordering::SeqCst);
    assert_eq!(
        left,
        (context.vm.frames.len(), context.vm.stack.height()),
        "{items}: frames and stack"
    );
    context.run_jobs().unwrap();
    assert_eq!(eval(&mut context, "out"), js_string!("").into(), "{items}");
}

#[test]
fn a_stopped_array_like_leaves_nothing() {
    stopped("{ length: 3 }");
}

#[test]
fn a_stopped_iterator_leaves_nothing() {
    stopped(
        "{ [Symbol.asyncIterator]() { return {
            next() { return { done: false, value: 1 } },
            return() { say('return ran'); return {} } } } }",
    );
}
