//! `using` and `await using` in the head of a `for` loop.

use crate::{Module, Source, TestAction, builtins::promise::PromiseState, run_test_actions};
use boa_macros::js_str;
use indoc::indoc;

/// `log` collects what happens; `res(name)` is a resource that writes `-name` when it is disposed
/// of; `throwing(name)` is one whose disposal then throws `name`.
const HARNESS: &str = indoc! {r"
    var log = [];
    function res(name) {
        return { name, [Symbol.dispose]() { log.push('-' + this.name + arguments.length); } };
    }
    function throwing(name) {
        return { name, [Symbol.dispose]() { log.push('-' + name); throw name; } };
    }
    function ares(name) {
        return {
            async [Symbol.asyncDispose]() {
                log.push('-' + name);
                await null;
                log.push('/' + name);
            },
        };
    }
    function items(...list) {
        let i = 0;
        return {
            [Symbol.iterator]() { return this; },
            next() { return i < list.length ? { value: list[i++] } : { done: true }; },
            return() { log.push('closed'); return {}; },
        };
    }
    function caught(f) {
        try { f(); } catch (e) { return e; }
        return 'nothing thrown';
    }
    function take() { const taken = log.join(' '); log = []; return taken; }
"};

/// Runs `script`, then the jobs, and compares what was logged.
fn logs(script: &'static str, expected: &'static str) -> [TestAction; 2] {
    let script = format!("take();\n{script}");
    let check = format!("take() === {expected:?}");
    [TestAction::run(script), TestAction::assert(check)]
}

fn run(cases: impl IntoIterator<Item = (&'static str, &'static str)>) {
    let mut actions = vec![TestAction::run(HARNESS)];
    for (script, expected) in cases {
        actions.extend(logs(script, expected));
    }
    run_test_actions(actions);
}

#[test]
fn a_for_loop_disposes_once_when_it_is_left() {
    run([
        (
            "for (using a = res('a'), b = res('b'); log.length < 2; ) log.push('round'); log.push('after');",
            "round round -b0 -a0 after",
        ),
        ("for (using a = res('a'); false; ) {}", "-a0"),
        (
            "for (using a = res('a'); ; ) { log.push('body'); break; } log.push('after');",
            "body -a0 after",
        ),
        (
            "(function () { for (using a = res('a'); ; ) return log.push('value'); })(); log.push('after');",
            "value -a0 after",
        ),
        (
            "log.push(caught(() => { for (using a = res('a'); ; ) throw 'x'; }));",
            "-a0 x",
        ),
        (
            "outer: for (let i = 0; i < 2; i++) { for (using a = res(i); ; ) continue outer; }",
            "-00 -10",
        ),
        (
            "a: b: for (let i = 0; i < 2; i++) { for (using r = res(i); ; ) continue a; }",
            "-00 -10",
        ),
        // A label of the loop with the declaration, with another label in front of it.
        (
            "let n = 0; a: b: for (using r = res('r'); n < 2; n++) { log.push(n); continue a; }",
            "0 1 -r0",
        ),
        (
            "found: { for (using r = res('r'); ; ) break found; } log.push('after');",
            "-r0 after",
        ),
        // An initializer that fails leaves the earlier resources to be disposed of.
        (
            "log.push(caught(() => { for (using a = res('a'), b = (() => { throw 'x'; })(); ; ); }));",
            "-a0 x",
        ),
        (
            "for (using a = null, b = undefined; ; ) { log.push('body'); break; }",
            "body",
        ),
        // The value of `return` survives a disposal that runs code of its own.
        (
            "log.push((function () { for (using a = { [Symbol.dispose]() { try { throw 1 } catch {} } }; ; ) return 'kept'; })());",
            "kept",
        ),
        // A closure sees the one binding of the loop.
        (
            "let f; for (using a = res('a'); ; ) { f = () => a.name; break; } log.push(f());",
            "-a0 a",
        ),
    ]);
}

#[test]
fn a_for_of_loop_disposes_at_the_end_of_each_round() {
    run([
        (
            "for (using x of items(res('a'), res('b'))) log.push(x.name);",
            "a -a0 b -b0",
        ),
        (
            "for (using x of items(res('a'), res('b'))) { log.push(x.name); continue; }",
            "a -a0 b -b0",
        ),
        (
            "for (using x of items(res('a'), res('b'))) { log.push(x.name); break; }",
            "a -a0 closed",
        ),
        (
            "(function () { for (using x of items(res('a'))) return log.push(x.name); })();",
            "a -a0 closed",
        ),
        (
            "log.push(caught(() => { for (using x of items(res('a'))) throw 'x'; }));",
            "-a0 closed x",
        ),
        (
            "outer: for (let i = 0; i < 2; i++) for (using x of items(res(i))) continue outer;",
            "-00 closed -10 closed",
        ),
        ("for (using x of [null, undefined]) log.push(x);", " "),
        (
            "let fs = []; for (using x of [res('a'), res('b')]) fs.push(() => x.name); fs.forEach(f => log.push(f()));",
            "-a0 -b0 a b",
        ),
        // Errors of the disposal and of the resource close the iterator.
        (
            "log.push(caught(() => { for (using x of items(throwing('t'), res('b'))) log.push('body'); }));",
            "body -t closed t",
        ),
        (
            "log.push(caught(() => { for (using x of items(throwing('t'))) break; }));",
            "-t closed t",
        ),
        (
            "log.push(caught(() => { for (using x of items(1)) log.push('body'); }).name);",
            "closed TypeError",
        ),
    ]);
}

#[test]
fn a_value_that_cannot_be_read_leaves_the_outer_iterator_alone() {
    // A failing `IteratorValue` closes no iterator, and the outer loop goes on.
    let mut actions = vec![TestAction::run(HARNESS)];
    for script in [
        "for (const o of items(1, 2)) { try { for (using x of bad()) log.push('body'); } catch (e) { log.push(o + e); } }",
        "(async () => { for (const o of items(1, 2)) { try { for (await using x of bad()) log.push('body'); } catch (e) { log.push(o + e); } } })();",
    ] {
        actions.push(TestAction::run(format!(
            "take();
             var bad = () => ({{
                 [Symbol.iterator]() {{ return this; }},
                 next() {{ return {{ done: false, get value() {{ throw 'V'; }} }}; }},
                 return() {{ log.push('closed bad'); return {{}}; }},
             }});
             {script}"
        )));
        actions.push(TestAction::inspect_context(|context| {
            context.run_jobs().expect("the jobs run");
        }));
        actions.push(TestAction::assert("take() === '1V 2V'"));
    }
    run_test_actions(actions);
}

#[test]
fn errors_of_a_disposal_suppress_the_error_before_them() {
    run([
        (
            "let e = caught(() => { for (using a = throwing('a'), b = throwing('b'); ; ) throw 'body'; });
             log.push(e instanceof SuppressedError, e instanceof Error, e.error, e.suppressed.error, e.suppressed.suppressed);",
            "-b -a true true a b body",
        ),
        (
            "let f = caught(() => { for (using a = throwing('a'); ; ) break; }); log.push(f);",
            "-a a",
        ),
        (
            "let g = caught(() => { for (using x of [throwing('a')]) throw 'body'; });
             log.push(g.error, g.suppressed);",
            "-a a body",
        ),
        (
            "log.push(caught(() => { (function () { for (using a = throwing('a'); ; ) return 1; })(); }));",
            "-a a",
        ),
    ]);
}

#[test]
fn what_cannot_be_disposed_of_is_a_type_error() {
    run([
        (
            "for (const v of [1, 'a', true, Symbol(), {}, { [Symbol.dispose]: 1 }, { [Symbol.asyncDispose]() {} }]) {
                 log.push(caught(() => { for (using x = v; ; ) log.push('body'); }).name);
                 log.push(caught(() => { for (using x of [v]) log.push('body'); }).name);
             }",
            "TypeError TypeError TypeError TypeError TypeError TypeError TypeError TypeError TypeError TypeError TypeError TypeError TypeError TypeError",
        ),
        (
            "log.push(caught(() => { for (using x = res('a'); ; ) x = 1; }).name);
             log.push(caught(() => { for (using x of [res('b')]) x = 1; }).name);",
            "-a0 TypeError -b0 TypeError",
        ),
        (
            "log.push(caught(() => { const y = null; { for (using y of [y]); } }).name);",
            "ReferenceError",
        ),
    ]);
}

#[test]
fn using_stays_a_name_where_no_declaration_starts() {
    run([
        ("var using; for (using of [1, 2]) log.push(using);", "1 2"),
        (
            "var using, of = [3]; for (using of of) log.push(using);",
            "3",
        ),
        ("for (using of = null; ; ) { log.push(of); break; }", ""),
        (
            "var using = 0; for (using; using < 1; using++) log.push(using);",
            "0",
        ),
    ]);
}

#[test]
fn a_generator_disposes_when_it_is_returned_from() {
    run([
        (
            "function* g() { for (using a = res('a'); ; ) yield 1; }
             let it = g(); it.next(); log.push('out'); log.push(it.return(7).value);",
            "out -a0 7",
        ),
        (
            "function* h() { for (using x of [res('a'), res('b')]) yield x.name; }
             let jt = h(); log.push(jt.next().value); log.push(jt.return(7).value);",
            "a -a0 7",
        ),
        (
            "let kt = g(); kt.next(); log.push(caught(() => kt.throw('x')));",
            "-a0 x",
        ),
        (
            "function* t() { for (using a = throwing('a'); ; ) yield 1; }
             let lt = t(); lt.next(); log.push(caught(() => lt.return(7)));",
            "-a a",
        ),
    ]);
}

#[test]
fn await_using_awaits_the_disposal() {
    let mut actions = vec![TestAction::run(HARNESS)];
    for (script, expected) in [
        (
            "(async () => { for (await using a = ares('a'), b = ares('b'); ; ) break; log.push('after'); })();",
            "-b /b -a /a after",
        ),
        (
            "(async () => { for (await using x of [ares('a'), ares('b')]) log.push('body'); })();",
            "body -a /a body -b /b",
        ),
        (
            "(async () => { for await (await using x of [Promise.resolve(ares('a'))]) log.push('body'); })();",
            "body -a /a",
        ),
        (
            "(async () => { for await (using x of [Promise.resolve(res('a'))]) log.push('body'); })();",
            "body -a0",
        ),
        // `[Symbol.dispose]` serves too. What it returns is not awaited.
        (
            "(async () => { for (await using x of [{ [Symbol.dispose]() { log.push('sync'); return new Promise(() => {}); } }]); log.push('after'); })();",
            "sync after",
        ),
        (
            "(async () => { try { for (await using x of [throwing('t')]); } catch (e) { log.push('caught', e); } })();",
            "-t caught t",
        ),
        (
            "(async () => { try { for (await using x of [{ async [Symbol.asyncDispose]() { throw 'd'; } }]) throw 'body'; }
                           catch (e) { log.push(e.error, e.suppressed); } })();",
            "d body",
        ),
        // `null` only awaits, and once however often it is there.
        (
            "Promise.resolve().then(() => log.push('1')).then(() => log.push('2'));
             (async () => { for (await using a = null, b = undefined; ; ) break; log.push('after'); })();",
            "1 after 2",
        ),
        (
            "Promise.resolve().then(() => log.push('1')).then(() => log.push('2'));
             (async () => { for (await using a = null, b = { [Symbol.asyncDispose]() {} }; ; ) break; log.push('after'); })();",
            "1 after 2",
        ),
        (
            "Promise.resolve().then(() => log.push('1'));
             (async () => { for (using a = null; ; ) break; log.push('after'); })();",
            "after 1",
        ),
        (
            "async function* g() { for (await using a = ares('a'); ; ) yield 1; }
             (async () => { let it = g(); await it.next(); log.push((await it.return(7)).value); })();",
            "-a /a 7",
        ),
    ] {
        actions.push(TestAction::run(format!("take();\n{script}")));
        actions.push(TestAction::inspect_context(|context| {
            context.run_jobs().expect("the jobs run");
        }));
        actions.push(TestAction::assert(format!("take() === {expected:?}")));
    }
    run_test_actions(actions);
}

#[test]
fn a_module_that_only_disposes_awaits_at_its_top_level() {
    run_test_actions([TestAction::inspect_context(|context| {
        for source in [
            "for (await using a = null; ; ) break;",
            "for (await using a of [null]);",
        ] {
            let module = Module::parse(Source::from_bytes(source), None, context).unwrap();
            let loaded = module.load(context);
            context.run_jobs().unwrap();
            assert!(matches!(loaded.state(), PromiseState::Fulfilled(_)));
            module.link(context).unwrap();
            let promise = module.evaluate(context).unwrap();
            // A module that awaits is not done when `evaluate` returns.
            assert!(matches!(promise.state(), PromiseState::Pending));
            context.run_jobs().unwrap();
            assert!(matches!(promise.state(), PromiseState::Fulfilled(_)));
        }
    })]);
}

#[test]
fn suppressed_error_is_a_constructor() {
    run_test_actions([
        TestAction::assert_eq("SuppressedError.name", js_str!("SuppressedError")),
        TestAction::assert_eq("SuppressedError.length", 3),
        TestAction::assert("Object.getPrototypeOf(SuppressedError) === Error"),
        TestAction::assert("Object.getPrototypeOf(SuppressedError.prototype) === Error.prototype"),
        TestAction::assert_eq("SuppressedError.prototype.name", js_str!("SuppressedError")),
        TestAction::run("var e = SuppressedError(1, 2, 'm');"),
        TestAction::assert("e instanceof SuppressedError && e.error === 1 && e.suppressed === 2"),
        TestAction::assert_eq("e.message", js_str!("m")),
        TestAction::assert_eq("Object.keys(e).length", 0),
        TestAction::assert("!Object.hasOwn(new SuppressedError(), 'message')"),
    ]);
}

#[test]
fn the_completion_value_of_the_loop_survives_the_disposal() {
    run_test_actions([
        TestAction::run(HARNESS),
        TestAction::assert_eq("eval(\"for (using a = res('a'); ; ) { 5; break; }\")", 5),
        TestAction::assert_eq("eval(\"for (using a of [res('a')]) 6;\")", 6),
    ]);
}

#[cfg(feature = "annex-b")]
#[test]
fn a_function_in_a_block_does_not_get_past_the_name_of_the_head() {
    run_test_actions([TestAction::assert(
        "(function () { for (using f of [null]) { { function f() {} } } return typeof f; })() === 'undefined'",
    )]);
}
