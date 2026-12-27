//! An array pattern does not ask an iterator that is done, and `for await` reads nothing from what `next` returns
//! before it has awaited it. V8 gives the same answers.

use crate::{Context, JsValue, Source, js_string};

/// Runs the scripts, each in a context of its own, with its jobs, and names every one whose `result` is not `true`.
fn all_true(prelude: &str, sources: &[&str]) {
    let mut wrong = Vec::new();
    for source in sources {
        let context = &mut Context::default();
        let script = format!("var result;\n{prelude}\n{source}");
        let value = context
            .eval(Source::from_bytes(&script))
            .and_then(|_| context.run_jobs())
            .and_then(|()| context.global_object().get(js_string!("result"), context));
        match value {
            Ok(value) if value == JsValue::new(true) => {}
            other => wrong.push(format!("{source}\n    {other:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// An iterable that counts the calls of its `next` and of its `return`.
const COUNTED: &str = r"
    let calls = 0, returns = 0;
    function counted(values) {
        calls = returns = 0;
        let i = 0;
        return {
            [Symbol.iterator]() { return this; },
            next() { calls++; return i < values.length ? { value: values[i++], done: false } : { done: true }; },
            return() { returns++; return {}; },
        };
    }";

#[test]
fn a_pattern_does_not_ask_a_done_iterator() {
    all_true(
        COUNTED,
        &[
            // Holes.
            r"const [, , , , x] = counted([1, , 3]);
              result = calls === 4 && returns === 0 && x === undefined;",
            r"[, , ,] = counted([]);
              result = calls === 1 && returns === 0;",
            // Names, with and without a default.
            r"const [a, b = 2, c] = counted([]);
              result = calls === 1 && returns === 0 && a === undefined && b === 2 && c === undefined;",
            // A property as the target, and a pattern inside.
            r"const o = {}; let y;
              [o.a, o.b, [y] = [5], o.c = 6] = counted([]);
              result = calls === 1 && returns === 0 && o.a === undefined && o.b === undefined && y === 5 && o.c === 6;",
            // Every kind of rest element.
            r"const [a, ...r] = counted([]);
              result = calls === 1 && returns === 0 && r.length === 0;",
            r"const o = {};
              [, , ...o.r] = counted([1]);
              result = calls === 2 && returns === 0 && o.r.length === 0;",
            r"const [, ...[z]] = counted([]);
              result = calls === 1 && returns === 0 && z === undefined;",
            // An iterator that is not done is asked for each element and closed.
            r"const [, , w] = counted([1, 2, 3, 4]);
              result = calls === 3 && returns === 1 && w === 3;",
        ],
    );
}

#[test]
fn for_await_reads_done_from_the_awaited_result_only() {
    all_true(
        "",
        &[
            // An ordinary iterable: `next` of the loop gives a promise.
            r"let reads = 0;
              Object.defineProperty(Object.prototype, 'done', { get() { reads++; }, configurable: true });
              (async () => {
                  const seen = [];
                  for await (const x of [1, Promise.resolve(2)]) seen.push(x);
                  result = seen.join() === '1,2' && reads === 0;
              })();",
            // A promise of an async iterator, with a `done` of its own.
            r"let i = 0, reads = 0;
              const iterable = { [Symbol.asyncIterator]() { return { next() {
                  const promise = Promise.resolve({ value: i, done: i++ === 2 });
                  Object.defineProperty(promise, 'done', { get() { reads++; throw 'read'; } });
                  return promise;
              } }; } };
              (async () => {
                  const seen = [];
                  for await (const x of iterable) seen.push(x);
                  result = seen.join() === '0,1' && reads === 0;
              })();",
            // What is no object fails after the `await`, not at the call, and closes nothing.
            r"let returns = 0;
              const log = [];
              const iterable = { [Symbol.asyncIterator]() { return {
                  next() { Promise.resolve().then(() => log.push('tick')); return 1; },
                  return() { returns++; return {}; },
              }; } };
              (async () => {
                  try { for await (const x of iterable); } catch (e) { log.push(e.constructor.name); }
                  result = log.join() === 'tick,TypeError' && returns === 0;
              })();",
            // An error of `next` itself, and a rejected promise: neither closes the iterator.
            r"let returns = 0;
              const of = (next) => ({ [Symbol.asyncIterator]() { return { next, return() { returns++; return {}; } }; } });
              (async () => {
                  const log = [];
                  for (const next of [() => { throw 'call'; }, () => Promise.reject('rejected'), undefined]) {
                      try { for await (const x of of(next)); } catch (e) { log.push(typeof e === 'string' ? e : e.constructor.name); }
                  }
                  result = log.join() === 'call,rejected,TypeError' && returns === 0;
              })();",
            // The built-in `next` of an array iterator as the method of an async iterator: its result object is
            // awaited like any other.
            r"(async () => {
                  const seen = [];
                  for await (const x of { [Symbol.asyncIterator]() { return [3, 4][Symbol.iterator](); } }) seen.push(x);
                  result = seen.join() === '3,4';
              })();",
        ],
    );
}
