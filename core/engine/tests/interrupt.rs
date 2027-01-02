//! The host stops a running script with [`Context::interrupt_flag`].

#![allow(unused_crate_dependencies)]

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use boa_engine::{
    Context, JsError, JsResult, JsValue, Module, NativeFunction, Source, error::EngineError,
    error::RuntimeLimitError, js_string,
};

/// How long after the request a script may still run. Generous: the machines that test are loaded.
const SOON: Duration = Duration::from_secs(5);

fn interrupted(error: &JsError) -> bool {
    matches!(
        error.as_engine(),
        Some(EngineError::RuntimeLimit(RuntimeLimitError::Interrupted))
    )
}

fn run(context: &mut Context, script: &str) -> Result<JsValue, JsError> {
    context.eval(Source::from_bytes(script))
}

/// Runs `script` after `setup`, asks from another thread that it stops, and checks that it does,
/// that no `catch` or `finally` ran, and that the context goes on.
fn stops(setup: &str, script: &str) {
    let mut context = Context::default();
    // A loop of the setup must not count against anything later.
    run(&mut context, setup).expect("the setup runs");
    run(&mut context, "var ran = '';").expect("runs");

    let flag = context.interrupt_flag();
    let asked = Arc::new(AtomicBool::new(false));
    let host = thread::spawn({
        let asked = asked.clone();
        move || {
            thread::sleep(Duration::from_millis(100));
            asked.store(true, Ordering::SeqCst);
            flag.store(true, Ordering::SeqCst);
        }
    });

    let started = Instant::now();
    let result = run(
        &mut context,
        &format!(
            "try {{ {script} }} catch (e) {{ ran += 'catch ' + e }} finally {{ ran += 'finally' }}"
        ),
    );
    let took = started.elapsed();
    host.join().expect("the thread ends");

    let error = result.expect_err(script);
    assert!(interrupted(&error), "{script}: {error}");
    assert!(asked.load(Ordering::SeqCst), "{script} ended by itself");
    assert!(took < SOON, "{script} went on for {took:?}");

    context.interrupt_flag().store(false, Ordering::SeqCst);
    let after = run(&mut context, "ran + [1, 2].map(x => x * 2)").expect(script);
    assert_eq!(
        after.to_string(&mut context).expect("a string"),
        "2,4",
        "{script}"
    );
}

#[test]
fn loops() {
    stops("", "for (;;) {}");
    stops("", "while (true) { continue; }");
    stops("", "do {} while (true)");
    stops("", "a: for (;;) { for (;;) { continue a; } }");
    stops("", "for (let i = 0; ; i++) { let f = () => i; }");
    stops(
        "var endless = { [Symbol.iterator]() { return { next: () => ({}) } } };",
        "for (const x of endless) {}",
    );
}

#[test]
fn calls_without_a_loop() {
    // Every level calls twice: it would run for longer than the universe.
    stops("function f(n) { if (n) { f(n - 1); f(n - 1) } }", "f(200)");
}

#[test]
fn inside_functions_that_catch() {
    stops(
        "function f() { try { for (;;) {} } catch (e) { ran += 'inner catch' } finally { ran += 'inner finally' } }",
        "f()",
    );
    stops(
        "function* g() { try { for (;;) {} } finally { ran += 'g' } }",
        "g().next()",
    );
    stops("", "[1].forEach(function () { for (;;) {} })");
    stops("", "new Promise(() => { for (;;) {} })");
    stops("", "(async () => { for (;;) {} })()");
}

#[test]
fn regular_expressions() {
    let long = "var long = 'ab'.repeat(100000);";
    // Backtracking from each start position: minutes.
    // The capture keeps it away from the linear matcher, which has this done in no time.
    stops(long, "/(a|b)*c/.test(long)");
    stops(long, "/(?:a|b)*c/.exec(long + '\u{100}')");
    stops(long, "/(?:a|b)*c/u.exec(long + '\u{1F600}')");
    // Exponential from one start position.
    stops("var a = 'a'.repeat(64) + 'b';", "/^(a|a)*$/.test(a)");
    stops("var a = 'a'.repeat(64) + 'b';", "/(?=^(a|a)*$)/.test(a)");
    stops("var a = 'a'.repeat(64) + 'b';", "/^(?!(a|a)*$)x/.test(a)");
    // Exponential without a loop inside the pattern: only the backtracking counts steps.
    stops(
        "var a = 'a'.repeat(40);",
        "new RegExp('^' + '(a|a)'.repeat(40) + 'b').test(a)",
    );
    // A loop of empty matches never backtracks.
    stops("", "/(?:^){4000000000}/.test('')");
    stops(long, "long.replace(/(a|b)*c/g, '')");
    stops(long, "long.split(/(a|b)*c/)");
}

/// The linear matcher cannot be stopped, so a long text with a large automaton is not left to it.
/// It would take a minute or more.
#[test]
fn a_large_automaton_on_a_long_text() {
    stops(
        "var s = 77, part = '', two = ['a', 'b'];
         for (var i = 0; i < 4096; i++) { s ^= s << 13; s ^= s >>> 17; s ^= s << 5; part += two[(s >>> 0) % 2]; }
         var text = part.repeat(255);",
        "/(?:[ab]*a[ab]{900}){4}c/.test(text)",
    );
}

#[test]
fn a_stopped_search_is_not_a_failed_one() {
    // `exec` reads `lastIndex` itself, so the flag is set after the check of its call.
    let mut context = with_stop(
        "var r = /(?:a|b)*c/g; var last = { valueOf: stop }; r.lastIndex = last;
         var s = 'ab'.repeat(1000);",
    );
    let error = run(&mut context, "r.exec(s)").expect_err("stopped");
    assert!(interrupted(&error), "{error}");
    context.interrupt_flag().store(false, Ordering::SeqCst);
    // A failed search would have set it to 0.
    let kept = run(&mut context, "r.lastIndex === last").expect("runs");
    assert_eq!(kept.as_boolean(), Some(true));
}

#[test]
fn long_loops_of_built_ins() {
    let huge = "var huge = { length: 2 ** 53 - 1 };";
    for method in [
        "indexOf",
        "lastIndexOf",
        "includes",
        "join",
        "reverse",
        "fill",
        "copyWithin",
    ] {
        let argument = if method == "copyWithin" { "0, 1" } else { "1" };
        stops(
            huge,
            &format!("Array.prototype.{method}.call(huge, {argument})"),
        );
    }
    stops(huge, "Array.prototype.unshift.call({ length: 2 ** 52 }, 1)");
    stops(huge, "Array.prototype.forEach.call(huge, x => x)");
    stops(huge, "Array.prototype.reduce.call(huge, x => x)");
    stops(huge, "Array.prototype.reduceRight.call(huge, x => x)");
    // `Array.from` refuses a longer one before its loop.
    stops("", "Array.from({ length: 2 ** 32 - 1 })");
    stops(huge, "Array.prototype.toLocaleString.call(huge)");
    stops(huge, "Array.prototype.sort.call(huge)");
    stops(
        "var sparse = []; sparse.length = 2 ** 32 - 1;",
        "JSON.stringify(sparse)",
    );
    stops(huge, "[...Array.prototype.values.call(huge)]");
    stops("", "Math.max.apply(null, { length: 2 ** 32 })");
}

#[test]
fn sort() {
    let numbers = "var numbers = Array.from({ length: 3000000 }, (_, i) => (i * 7919) % 3000017);";
    stops(numbers, "for (;;) { numbers.slice().sort() }");
    stops(
        numbers,
        "numbers.sort((a, b) => { for (let i = 0; i < 100; i++) {} return a - b })",
    );
}

#[test]
fn repeat_and_json() {
    stops("", "for (;;) { 'x'.repeat(100000000) }");
    stops(
        "var text = '[' + '1,'.repeat(3000000) + '1]';",
        "for (;;) { JSON.parse(text) }",
    );
}

/// A context with a `stop()` that sets the flag. A built-in that calls it while it reads its
/// arguments is past the check of its own call, so only its loop can notice.
fn with_stop(setup: &str) -> Context {
    #[allow(
        clippy::unnecessary_wraps,
        reason = "the signature of a native function"
    )]
    fn stop(_: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        context.interrupt_flag().store(true, Ordering::SeqCst);
        Ok(0.into())
    }
    let mut context = Context::default();
    context
        .register_global_callable(js_string!("stop"), 0, NativeFunction::from_fn_ptr(stop))
        .expect("registers");
    run(&mut context, setup).expect("the setup runs");
    context
}

#[test]
fn built_ins_notice_by_themselves() {
    let setup = "var numbers = Array.from({ length: 5000 }, (_, i) => i);
        var sortable = numbers.slice();
        Object.defineProperty(sortable, 4999, { get: stop, set() {} });
        var text = '[' + '1,'.repeat(5000) + '1]';
        var armed = false;
        var keys = Array.prototype.keys.call({ get length() { if (armed) stop(); return 5000 } });
        for (let i = 0; i < 1023; i++) keys.next();";
    for script in [
        "numbers.indexOf(-1, { valueOf: stop })",
        "numbers.join({ toString: stop })",
        // The last element is read after the last check of the loop that reads them.
        // `toSorted` and not `sort`, whose writing back would call the setter and notice there.
        "sortable.toSorted()",
        // The length is read after the check of the call to `next`; keys need no other call.
        "armed = true; keys.next()",
        "new Int32Array(5000).indexOf(1, { valueOf: stop })",
        "JSON.parse({ toString() { stop(); return text } })",
        "'x'.repeat({ valueOf() { stop(); return 5000 } })",
        "new Uint8Array(5000).toBase64({ get omitPadding() { stop() } })",
        "Uint8Array.fromBase64('A'.repeat(8000), { get alphabet() { stop() } })",
        "Uint8Array.fromBase64(' '.repeat(8000), { get alphabet() { stop() } })",
    ] {
        match run(&mut with_stop(setup), script) {
            Err(error) => assert!(interrupted(&error), "{script}: {error}"),
            Ok(_) => panic!("{script} was not stopped"),
        }
    }
}

#[test]
fn the_host_may_bring_its_own_flag() {
    let flag = Arc::new(AtomicBool::new(true));
    let mut context = Context::default();
    context.set_interrupt_flag(flag.clone());
    let error = run(&mut context, "for (;;) {}").expect_err("stopped");
    assert!(interrupted(&error), "{error}");
    flag.store(false, Ordering::SeqCst);
    run(&mut context, "for (let i = 0; i < 10; i++) {}").expect("runs");
}

#[test]
fn modules_and_jobs() {
    let mut context = Context::default();
    run(
        &mut context,
        "var ran = ''; function again() { Promise.resolve().then(again) } again();",
    )
    .expect("runs");
    context.interrupt_flag().store(true, Ordering::SeqCst);
    let error = context.run_jobs().expect_err("stopped");
    assert!(interrupted(&error), "{error}");
    context.interrupt_flag().store(false, Ordering::SeqCst);
}

/// The flag is set while the script runs `stop()`; the error reaches the host, from the script or
/// from its jobs, nothing panics and the context goes on.
#[test]
fn async_functions_and_generators() {
    for script in [
        "(async function* () { stop(); for (;;) {} })().next()",
        "var g = (async function* () { await 0; stop(); for (;;) {} })(); g.next(); g.next()",
        "(async () => { await 0; stop(); for (;;) {} })()",
    ] {
        let mut context = with_stop("var ran = '';");
        let error = run(&mut context, script)
            .and_then(|_| context.run_jobs().map(|()| JsValue::undefined()))
            .expect_err(script);
        assert!(interrupted(&error), "{script}: {error}");
        context.interrupt_flag().store(false, Ordering::SeqCst);
        run(
            &mut context,
            "if (typeof g === 'object') g.next().then(r => ran += r.done)",
        )
        .expect(script);
        context.run_jobs().expect(script);
        let ran = run(&mut context, "typeof g === 'object' ? ran : 'true'").expect(script);
        assert_eq!(
            ran.to_string(&mut context).expect("a string"),
            "true",
            "{script}"
        );
    }
}

#[test]
fn modules() {
    for source in [
        "stop(); for (;;) {} await 0;",
        "await 0; stop(); for (;;) {}",
    ] {
        let mut context = with_stop("");
        let module = Module::parse(Source::from_bytes(source), None, &mut context).expect("parses");
        let _promise = module.load_link_evaluate(&mut context);
        let error = context.run_jobs().expect_err(source);
        assert!(interrupted(&error), "{source}: {error}");
        context.interrupt_flag().store(false, Ordering::SeqCst);
        run(&mut context, "for (let i = 0; i < 10; i++) {}").expect("runs");
    }
}

#[test]
fn an_import_that_waits() {
    let mut context = Context::default();
    run(&mut context, "import('nothing').catch(() => {})").expect("runs");
    context.interrupt_flag().store(true, Ordering::SeqCst);
    // Refused by the loader: nothing of a script runs, so there may be no error at all.
    if let Err(error) = context.run_jobs() {
        assert!(interrupted(&error), "{error}");
    }
}

/// Loops in Rust whose calls all go to native functions.
#[test]
fn loops_over_native_functions() {
    stops(
        "var endless = { [Symbol.iterator]() { return { next: Object.bind(null, null) } } };",
        "new Set(endless)",
    );
}

/// Entries that a native callback adds without end: it asks to stop at the hundredth.
#[test]
fn for_each_with_a_native_callback() {
    fn grow(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        let next = args[1].to_number(context)? + 1.0;
        if next >= 100.0 {
            context.interrupt_flag().store(true, Ordering::SeqCst);
        }
        let collection = args[2].as_object().expect("a collection");
        let name = if collection.has_property(js_string!("add"), context)? {
            js_string!("add")
        } else {
            js_string!("set")
        };
        let add = collection.get(name, context)?;
        add.as_callable()
            .expect("a method")
            .call(&args[2], &[next.into(), next.into()], context)
    }
    for script in [
        "new Set([0]).forEach(grow)",
        "new Map([[0, 0]]).forEach(grow)",
    ] {
        let mut context = Context::default();
        context
            .register_global_callable(js_string!("grow"), 3, NativeFunction::from_fn_ptr(grow))
            .expect("registers");
        let error = run(&mut context, script).expect_err(script);
        assert!(interrupted(&error), "{script}: {error}");
    }
}

#[test]
fn a_stopped_match_does_not_try_the_next_start() {
    // Each start position reads the rest of the text: all of them take minutes.
    stops("var a = 'a'.repeat(3000000);", "/a*b/.test(a)");
}

#[test]
fn more_loops_over_a_length() {
    stops(
        "var sparse = []; sparse.length = 2 ** 32 - 1;",
        "JSON.stringify({}, sparse)",
    );
    stops("", "String.raw({ raw: { length: 2 ** 53 - 1 } })");
    stops(
        "var r = /a/g, done; r.exec = () => done ? null : (done = true, { length: 2 ** 32, index: 0, 0: 'a' });",
        "done = false; 'a'.replace(r, '')",
    );
    stops(
        "var splitter = { lastIndex: 0, exec() { this.lastIndex = 1; return { length: 2 ** 32 } } };
         var rx = { flags: '', constructor: { [Symbol.species]: function () { return splitter } } };",
        "RegExp.prototype[Symbol.split].call(rx, 'ab')",
    );
}

#[cfg(feature = "intl_bundled")]
#[test]
fn locales_of_a_huge_length() {
    stops("", "Intl.getCanonicalLocales({ length: 2 ** 53 - 1 })");
}

/// The stop is asked for before the walk begins, by the last script that runs for it, so only the walk can notice.
/// It would end by itself, with a value.
#[test]
fn a_walk_along_prototypes() {
    let setup = "var asks = { get prototype() { stop(); return {} } };
        var F = Object.defineProperty(() => 1, 'prototype', Object.getOwnPropertyDescriptor(asks, 'prototype'));
        var key = { toString() { stop(); return 'nothing' } };
        var p = new Proxy({}, { ownKeys() { stop(); return [] } });";
    for script in [
        "({}) instanceof F",
        "({}).__lookupGetter__(key)",
        "({}).__lookupSetter__(key)",
        "for (var name in p) {}",
    ] {
        match run(&mut with_stop(setup), script) {
            Err(error) => assert!(interrupted(&error), "{script}: {error}"),
            Ok(_) => panic!("{script} was not stopped"),
        }
    }
}

#[test]
fn matches_of_a_native_exec() {
    let regexp = "var r = /a/g; r.exec = Object.prototype.valueOf.bind(['x']);";
    stops(regexp, "r[Symbol.match]('abc')");
    stops(regexp, "r[Symbol.replace]('abc', '')");
}

#[test]
fn promise_jobs_of_native_functions() {
    // Each job makes the next one. `forEach` looks at the flag by itself; in the second chain
    // nothing does but the queue.
    for script in [
        "var t = []; t[0] = t; t.then = Array.prototype.forEach; Promise.resolve(t);",
        "var v = {}; var p = Promise.resolve(v); v.then = Promise.prototype.then.bind(p);
         Promise.resolve(v);",
    ] {
        let mut context = Context::default();
        run(&mut context, script).expect("runs");
        let flag = context.interrupt_flag();
        let host = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            flag.store(true, Ordering::SeqCst);
        });
        let error = context.run_jobs().expect_err("stopped");
        host.join().expect("the thread ends");
        assert!(interrupted(&error), "{script}: {error}");
    }
}

/// A native callback asks to stop at its first call. No call of it checks the flag, so the loop
/// has to, before its next step: 1024 calls of a slow one would take too long.
#[test]
fn loops_with_a_native_callback() {
    // `every` goes on only while its callback says yes.
    #[allow(
        clippy::unnecessary_wraps,
        reason = "the signature of a native function"
    )]
    fn yes(_: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        context.interrupt_flag().store(true, Ordering::SeqCst);
        Ok(true.into())
    }
    let setup = "var a = Array.from({ length: 100 }, (_, i) => i), t = new Int32Array(a);
        var like = { length: 100 };
        var other = { size: 1000, has: stop, keys() { return [].values() } };";
    let mut scripts = Vec::new();
    for on in ["a", "t"] {
        for method in [
            "forEach",
            "filter",
            "map",
            "some",
            "reduce",
            "reduceRight",
            "find",
            "findIndex",
            "findLast",
            "findLastIndex",
            "sort",
            "toSorted",
        ] {
            scripts.push(format!("{on}.{method}(stop)"));
        }
        scripts.push(format!("{on}.every(yes)"));
    }
    scripts.extend(
        [
            "a.flatMap(stop)",
            "Array.from(like, stop)",
            "Int32Array.from(like, stop)",
            "Int32Array.from(a, stop)",
            "new Set(a).isDisjointFrom(other)",
            "new Set(a).difference(other)",
            "new Set(a).intersection(other)",
            "other.has = yes; new Set(a).isSubsetOf(other)",
            "'aaa'.replaceAll('a', stop)",
            "'aaa'.replace(/a/g, stop)",
            "JSON.parse('[1, 2, 3]', stop)",
            "JSON.stringify([{ toJSON: stop }, { toJSON: stop }])",
        ]
        .map(String::from),
    );
    for script in scripts {
        let mut context = with_stop("");
        context
            .register_global_callable(js_string!("yes"), 0, NativeFunction::from_fn_ptr(yes))
            .expect("registers");
        run(&mut context, setup).expect("the setup runs");
        match run(&mut context, &script) {
            Err(error) => assert!(interrupted(&error), "{script}: {error}"),
            Ok(_) => panic!("{script} was not stopped"),
        }
    }
}

/// The same for calls that each take long: at every 1024th step they would go on for minutes.
#[test]
fn slow_native_calls() {
    stops(
        "var s = 'a'.repeat(1000000), many = Array(1000000).fill(0);",
        "many.forEach(s.indexOf.bind(s, 'b'))",
    );
}

/// A search compares the whole needle at nearly every position, which takes minutes.
#[test]
fn searches_for_a_long_needle() {
    let setup = "var text = 'a'.repeat(4000000), last = 'a'.repeat(2000000) + 'ba';";
    stops(setup, "text.indexOf(last)");
    stops(setup, "text.includes(last)");
    stops(setup, "text.split(last)");
    stops(setup, "text.replace(last, '')");
    stops(setup, "text.replaceAll(last, '')");
    stops(setup, "text.lastIndexOf(last)");
}

/// `Object.defineProperties` has two loops. The first ends by itself, and does not leave it to the
/// second: the getter of the last property is not reached.
#[test]
fn the_loop_that_reads_descriptors() {
    fn reach(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        let global = context.global_object();
        global.set(js_string!("reached"), true, true, context)?;
        Ok(this.clone())
    }
    let mut context = with_stop("var reached = false;");
    context
        .register_global_callable(js_string!("reach"), 0, NativeFunction::from_fn_ptr(reach))
        .expect("registers");
    let setup = "var many = {}; for (let i = 0; i < 5000; i++) many['p' + i] = {};
        Object.defineProperty(many, 'late', { get: reach, enumerable: true });
        var props = new Proxy(many, { get ownKeys() { stop(); } });";
    run(&mut context, setup).expect("runs");
    let error = run(&mut context, "Object.defineProperties({}, props)").expect_err("stopped");
    assert!(interrupted(&error), "{error}");
    context.interrupt_flag().store(false, Ordering::SeqCst);
    let reached = run(&mut context, "reached").expect("runs");
    assert_eq!(reached.as_boolean(), Some(false));
}

/// Loops over the properties of an object that call no function. The handler has no traps; its
/// getter asks to stop when the built-in looks for the first one, before the loop.
#[test]
fn loops_over_properties() {
    let setup = "var many = {}; for (let i = 0; i < 5000; i++) many['p' + i] = {};
        var frozen = Object.freeze({ ...many });
        var on = (target, trap) => new Proxy(target, { get [trap]() { stop(); } });";
    for script in [
        "Object.freeze(on(many, 'preventExtensions'))",
        "Object.seal(on(many, 'preventExtensions'))",
        "Object.isFrozen(on(frozen, 'isExtensible'))",
        "Object.keys(on(many, 'ownKeys'))",
        "Object.entries(on(many, 'ownKeys'))",
        "Object.assign({}, on(many, 'ownKeys'))",
        "({ ...on(many, 'ownKeys') })",
        "Object.getOwnPropertyDescriptors(on(many, 'ownKeys'))",
        "Object.defineProperties({}, on(many, 'ownKeys'))",
        // Asked for after the descriptors were read, so only the loop that defines can notice.
        "var late = { get() { stop(); return {}; }, enumerable: true };
         Object.defineProperties({}, Object.defineProperty({ ...many }, 'late', late))",
    ] {
        let mut context = with_stop(setup);
        match run(&mut context, script) {
            Err(error) => assert!(interrupted(&error), "{script}: {error}"),
            Ok(_) => panic!("{script} was not stopped"),
        }
        context.interrupt_flag().store(false, Ordering::SeqCst);
        run(&mut context, "Object.keys({ ...many }).length").expect(script);
    }
}

/// Each takes many seconds or minutes if it is not stopped.
#[test]
fn arithmetic_on_large_integers() {
    stops("", "3n ** 400000000n");
    stops("var large = 3n ** 20000000n;", "for (;;) large * large");
    stops(
        "var large = 3n ** 40000000n, half = 7n ** 10000000n;",
        "for (;;) large / half",
    );
    stops(
        "var large = 3n ** 40000000n, half = 7n ** 10000000n;",
        "for (;;) large % half",
    );
    stops("var large = 3n ** 40000000n;", "for (;;) String(large)");
    stops("var large = 3n ** 40000000n;", "for (;;) large.toString(7)");
    stops(
        "var digits = '7'.repeat(20000000);",
        "for (;;) BigInt(digits)",
    );
}

/// The flag is set after the check of the call or of the loop, so only the arithmetic can notice.
#[test]
fn arithmetic_notices_by_itself() {
    let setup = "var large = 3n ** 3000000n, half = 7n ** 500000n;
        var digits = '7'.repeat(300000);
        var then = value => ({ valueOf() { stop(); return value; }, toString: undefined });";
    for script in [
        "large * then(large)",
        "large / then(half)",
        // A divisor that is shorter than one part.
        "large / then(3n ** 100000n)",
        "large % then(half)",
        "3n ** then(3000000n)",
        "large.toString(then(7))",
        "BigInt(then(digits))",
        "BigInt(then('0' + digits))",
        "1n == then('0' + digits)",
        "1n == then(digits)",
        "then(digits) == 1n",
        "1n < then(digits)",
        "`${{ toString() { stop(); return large; } }}`",
    ] {
        match run(&mut with_stop(setup), script) {
            Err(error) => assert!(interrupted(&error), "{script}: {error}"),
            Ok(_) => panic!("{script} was not stopped"),
        }
    }
}

/// The option that is read last asks to stop, or the value itself.
#[cfg(feature = "intl_bundled")]
#[test]
fn large_integers_in_a_locale() {
    let setup = "var large = 3n ** 3000000n;";
    for script in [
        "large.toLocaleString('en', { get signDisplay() { stop(); } })",
        "new Intl.NumberFormat('en').format({ valueOf() { stop(); return large; } })",
    ] {
        match run(&mut with_stop(setup), script) {
            Err(error) => assert!(interrupted(&error), "{script}: {error}"),
            Ok(_) => panic!("{script} was not stopped"),
        }
    }
    // Too large for a Number, so its digits are not worked out.
    stops(
        "var text = '0x' + '7'.repeat(10000000), format = new Intl.NumberFormat('en');",
        "for (;;) format.format(text)",
    );
}

/// Loops over the characters of a text, of one and of two code units.
#[test]
fn escapes_of_long_texts() {
    let setup = "var then = text => ({ toString() { stop(); return text; } });
        var plain = 'a'.repeat(5000), wide = '\u{1F600}'.repeat(5000), escaped = '%41'.repeat(5000);";
    for script in [
        "encodeURIComponent(then(plain))",
        "encodeURI(then(wide))",
        "decodeURIComponent(then(plain))",
        "decodeURI(then(escaped))",
    ] {
        match run(&mut with_stop(setup), script) {
            Err(error) => assert!(interrupted(&error), "{script}: {error}"),
            Ok(_) => panic!("{script} was not stopped"),
        }
    }
}

#[cfg(feature = "annex-b")]
#[test]
fn escape_of_a_long_text() {
    let script = "escape({ toString() { stop(); return 'a'.padEnd(5000); } })";
    let error = run(&mut with_stop(""), script).expect_err("stopped");
    assert!(interrupted(&error), "{error}");
}

#[test]
fn a_loop_of_the_host_asks_at_every_1024th_step() {
    let context = Context::default();
    context.interrupt_flag().store(true, Ordering::SeqCst);
    for step in 0..1023 {
        context.check_interrupt_every(step).expect("does not look");
    }
    let error = context.check_interrupt_every(1023).expect_err("looks");
    assert!(interrupted(&error), "{error}");
}

#[test]
fn a_back_reference_to_a_long_capture() {
    // Each start position compares the rest of the text with itself.
    stops("var a = 'a'.repeat(30000000);", "/(?=(a*))\\1b/.test(a)");
}

/// `Array.fromAsync` takes each step in a job of its own, with no script between them.
#[test]
fn from_async_notices() {
    for items in ["{ length: 100000 }", "new Array(100000).fill(0)"] {
        let mut context = with_stop("");
        let script = format!("Array.fromAsync({items}, stop)");
        let error = run(&mut context, &script)
            .and_then(|_| context.run_jobs().map(|()| JsValue::undefined()))
            .expect_err(&script);
        assert!(interrupted(&error), "{script}: {error}");
        context.interrupt_flag().store(false, Ordering::SeqCst);
        run(&mut context, "for (let i = 0; i < 10; i++) {}").expect("runs");
    }
}
