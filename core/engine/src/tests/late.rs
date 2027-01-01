//! Functions that are parsed when they are first called (topic `late-parse`, see `PRECK.md`).

use crate::{
    Context, JsNativeErrorKind, JsValue, Module, NativeFunction, Script, Source,
    builtins::promise::PromiseState,
    bytecompiler::COMPILED,
    js_string,
    read_before::{ReadBefore, ReaderGroup, Reading, kept_bytes},
    spanned_source_text::SourceText,
};
use boa_parser::check::Goal;
use std::num::NonZeroU64;

fn late_context() -> Context {
    let mut context = Context::default();
    context.set_late_functions(true);
    context
}

/// Runs the script and gives how many functions were compiled late.
fn compiled(script: &str) -> usize {
    let before = COMPILED.get();
    late_context()
        .eval(Source::from_bytes(script))
        .expect(script);
    COMPILED.get() - before
}

#[test]
fn a_function_is_compiled_at_its_first_call_and_once() {
    for (script, wanted) in [
        ("function f() { return 1; } function g() { return 2; }", 0),
        (
            "function f() { return 1; } function g() { return 2; } f(); f();",
            1,
        ),
        // A thousand function objects of one text.
        (
            "let n = 0; for (let i = 0; i < 1000; i++) { const f = function () { n += i; }; f(); }",
            1,
        ),
        (
            "const all = []; for (let i = 0; i < 1000; i++) all.push(() => { return i; }); all.map(f => f());",
            1,
        ),
        // One that is in another one, which is called three times.
        (
            "function f() { return function () { return 1; }; } f()(); f()(); f()();",
            2,
        ),
        ("function F() { this.a = 1; } new F(); new F();", 1),
        // Called on the spot: parsed with the script.
        (
            "(function () { return 1; })(); (() => { return 1; })(); !function () {}();",
            0,
        ),
        ("function f() { return eval('1'); } f();", 0),
        // An `eval` can add variables to the function that it is in, and not to the one around that.
        (
            "function f() { eval('var a'); function g() {} g(); } f();",
            0,
        ),
        (
            "(function () { function g() { eval('var a'); } function h() {} g(); h(); })();",
            1,
        ),
        // The check refuses the script (`let` as a variable), so the parser reads all of it.
        ("var let = 1; let; function f() { return 1; } f();", 0),
    ] {
        assert_eq!(compiled(script), wanted, "{script}");
    }
}

#[test]
fn nothing_is_late_without_the_setting() {
    let mut context = Context::default();
    assert!(context.late_functions(), "it is on by default");
    context.set_late_functions(false);
    let before = COMPILED.get();
    context
        .eval(Source::from_bytes("function f() {} f();"))
        .unwrap();
    assert_eq!(COMPILED.get(), before);
}

/// The host can make all code strict. The check has to know it, or an error would come at the call.
#[test]
fn a_strict_context_is_strict_in_late_functions() {
    let mut context = late_context();
    context.strict(true);
    let wrong = "function f() { with (a) b; }";
    assert!(context.eval(Source::from_bytes(wrong)).is_err());
    let script = "function f() { return this; } f() === undefined";
    let value = context.eval(Source::from_bytes(script)).unwrap();
    assert_eq!(value.as_boolean(), Some(true));
}

/// What the first line of the script says has to be known when a function in it is parsed.
#[test]
fn a_strict_script_is_strict_in_late_functions() {
    all_true(&[
        "'use strict'; function f(a) { a = 2; return arguments[0]; } f(1) === 1",
        "'use strict'; let ok = false;
         const f = function g() { try { g = 1; } catch (e) { ok = e instanceof TypeError; } }; f(); ok",
        "'use strict'; function f() { { function g() {} } return typeof g; } f() === 'undefined'",
        "'use strict'; function f() { return function () { return this; }; } f()() === undefined",
    ]);
}

/// The same for strict code around a late function in a script that is not strict.
#[test]
fn a_strict_function_or_class_is_strict_in_late_functions() {
    all_true(&[
        "const o = function () { 'use strict'; function f(a) { a = 2; return arguments[0]; } return f(1); };
         o() === 1",
        "const o = function () { 'use strict'; function f() { { function g() {} } return typeof g; } return f(); };
         o() === 'undefined'",
        "class C { m() { let ok = false;
           const f = function g() { try { g = 1; } catch (e) { ok = e instanceof TypeError; } }; f(); return ok; } }
         new C().m()",
    ]);
}

/// Runs each script in a context of its own. Each has to end with `true`. Names all that do not.
fn all_true(scripts: &[&str]) {
    let wrong: Vec<_> = scripts
        .iter()
        .filter_map(|script| {
            let end = std::panic::catch_unwind(|| {
                let mut context = late_context();
                match context.eval(Source::from_bytes(script)) {
                    Ok(value) if value.as_boolean() == Some(true) => None,
                    Ok(value) => Some(value.display().to_string()),
                    Err(error) => Some(error.to_string()),
                }
            });
            end.unwrap_or_else(|_| Some("a panic".into()))
                .map(|end| format!("{script}\n    ended with {end}"))
        })
        .collect();
    assert!(wrong.is_empty(), "WRONG:\n{}", wrong.join("\n"));
}

#[test]
fn variables_around_a_late_function() {
    all_true(&[
        "function f(a) { let b = 2; function g(c) { return a + b + c; } return g(3); } f(1) === 6",
        // Written before and after the call that parses it.
        "function f() { var n = 0; function g() { return ++n; } n = 5; g(); n++; return g() + n; } f() === 16",
        "function f() { var x = 'body'; function g(a = x, b = () => a + x) { var x = 'g'; return b() + x; } return g(); }
         f() === 'bodybodyg'",
        "function f() { let r = []; for (let i = 0; i < 3; i++) r.push(function () { return i; }); return r.map(h => h()).join(); }
         f() === '0,1,2'",
        "function f() { try { throw 7 } catch (e) { var g = function () { return e; }; } return g(); } f() === 7",
        "function f(a, b) { switch (a) { case 1: let c = b; return (function () { return c; }); } } f(1, 2)() === 2",
        // Three deep, and the one in the middle uses nothing itself.
        "function f() { var a = 1; function g() { function h() { return a; } return h; } return g()(); } f() === 1",
        "var o = { a: 1 }; with (o) { var g = function () { return a; }; } o.a = 2; g() === 2",
        "function f(o) { var a = 1; with (o) { return function () { return a; }; } } f({})() === 1 && f({ a: 2 })() === 2",
        // A global that a later script or a later line declares.
        "function f() { return later; } let later = 3; f() === 3",
        "const f = function g() { return typeof g; }; f() === 'function'",
        "const f = function g(n) { return n ? n + g(n - 1) : 0; }; f(4) === 10",
        "(function g() { 'use strict'; let ok; const f = function () { try { g = 1; } catch (e) { ok = e instanceof TypeError; } }; f(); return ok; })()",
    ]);
}

#[test]
fn what_an_arrow_function_shares_with_the_function_around_it() {
    all_true(&[
        "function f() { return () => { return this.a; }; } f.call({ a: 1 })() === 1",
        "function f() { return () => { return () => { return this.a; }; }; } f.call({ a: 1 })()() === 1",
        "function f() { return () => { return arguments[0]; }; } f(4)(5) === 4",
        "function f() { return () => { return new.target; }; } const g = new f(); f()() === undefined",
        "function f() { this.g = () => { return new.target; }; } new f().g() === f",
        "class A { m() { return 1; } } class B extends A { m() { return () => { return super.m(); }; } } new B().m()() === 1",
        "class A { constructor() { this.a = 1; } }
         class B extends A { constructor() { const f = () => { super(); }; f(); this.b = 2; } } const b = new B(); b.a + b.b === 3",
        "const o = { __proto__: { v: 3 }, m() { return () => { return super.v; }; } }; o.m()() === 3",
        // Not shared.
        "function f() { return function () { return arguments[0]; }; } f(4)(5) === 5",
        "function f() { return { get a() { return this.b; }, b: 6 }; } f().a === 6",
        // `arguments` and the parameters are one, also when an arrow function writes them.
        "function f(a) { const g = () => { a = 9; }; g(); return arguments[0]; } f(1) === 9",
    ]);
}

#[test]
fn direct_eval_reaches_the_variables_around_a_function() {
    all_true(&[
        "(function () { var x = 1; function g() { return eval('x'); } return g(); })() === 1",
        "(function () { var x = 1; return { m() { return eval('x'); } }.m(); })() === 1",
        "(function () { var x = 1; class A { m() { return eval('x'); } } return new A().m(); })() === 1",
        "(function () { var x = 1; class A { a = eval('x'); } return new A().a; })() === 1",
        "(function () { var x = 1; class A { static { A.a = eval('x'); } } return A.a; })() === 1",
        "(function () { var x = 1; function g() { return () => (eval)('x'); } return g()(); })() === 1",
        "(function () { var x = 1; class A { #m() { return eval('x'); } n() { return this.#m(); } } return new A().n(); })() === 1",
        "(function () { var x = 1; class A { static #a = eval('x'); static b() { return A.#a; } } return A.b(); })() === 1",
        "(function () { var x = 1; class A { constructor() { this.a = eval('x'); } } return new A().a; })() === 1",
        "(function () { var x = 1; return { get a() { return eval('x'); } }.a; })() === 1",
        "(function () { var x = 1; return { m(a = eval('x')) { return a; } }.m(); })() === 1",
        "(function () { var x = 1; class A { [eval('\"m\" + x')]() { return x; } } return new A().m1(); })() === 1",
        // The same, in a function that is itself inside another one.
        "function f() { var x = 1; function g() { return { m() { return eval('x'); } }; } return g().m(); } f() === 1",
        "function f() { var x = 1; function g() { return class { static a = () => eval('x'); }; } return g().a(); } f() === 1",
        // A function beside the one with the `eval`.
        "(function () { var x = 1; function g() { return x; } function h() { return eval('x = 2'); } h(); return g(); })() === 2",
        "function f() { eval('var x = 3'); function g() { return x; } return g(); } var x = 1; f() === 3",
        "var x = 1; function f() { var x = 2; return (0, eval)('x'); } f() === 1",
        "typeof (function f() { 'use strict'; return eval('() => f'); })()() === 'function'",
    ]);
}

/// `new eval(x)` is no direct `eval`, but the analysis of the scopes takes it for one, so the check
/// has to do the same. The arrow functions here wait: one that is called on the spot would be parsed at once.
#[test]
fn new_eval_counts_as_a_direct_eval() {
    all_true(&[
        "function f() { var y = 1; const g = () => { try { new eval('') } catch (e) { return e.name } }; return g(); } f() === 'TypeError'",
        "function f() { var y = 1; const g = () => { try { new eval } catch (e) { return e.name } }; return g(); } f() === 'TypeError'",
        "function f(eval) { var y = 1; const g = () => { return new eval(y).v }; return g(); } f(function (v) { this.v = v }) === 1",
        "function f(eval) { var y = 1; const g = () => { return new (eval)(y).v }; return g(); } f(function (v) { this.v = v }) === 1",
        "function f(eval) { var y = 1; const g = () => { return (new eval).v + y }; return g(); } f(function () { this.v = 1 }) === 2",
        "function f(eval) { var y = 1; const g = () => { return new eval.C(y).v }; return g(); } f({ C: function (v) { this.v = v } }) === 1",
        "function f(eval) { var y = 1; const g = () => { return new new eval(y)().v }; return g(); } f(function (v) { return function () { this.v = v } }) === 1",
    ]);
}

/// What a name means may not depend on whether an `eval` ran before the function was first called.
#[test]
fn a_variable_that_an_eval_adds_belongs_to_one_call() {
    let f = "var x = 'out'; function f(e) { if (e) eval('var x = 1'); return () => { return typeof x; }; }";
    let scripts = [
        "f(1)() + f(0)() === 'numberstring'",
        "f(0)() + f(1)() === 'stringnumber'",
        "const a = f(0), b = f(1); b() + a() === 'numberstring'",
        "const a = f(1), b = f(0); b() + a() === 'stringnumber'",
    ]
    .map(|calls| format!("{f} {calls}"));
    all_true(&scripts.each_ref().map(String::as_str));
}

#[test]
fn all_kinds_of_functions_can_be_late() {
    all_true(&[
        "function* f(a) { yield a; yield* [2, 3]; } [...f(1)].join() === '1,2,3'",
        "var r = 0; async function f(a) { await null; r = a; } f(1); typeof f(1).then === 'function'",
        "typeof (async function* () { yield 1; })().next().then === 'function'",
        "class A { #p = 1; m() { return this.#p; } static s() { return new A().m(); } #q() { return 2; } n() { return this.#q(); } }
         A.s() + new A().n() === 3",
        "class A { constructor(a) { this.a = a; } static make() { return new this(5); } } A.make().a === 5",
        "class A { f = function () { return 1; }; g = () => { return this.f(); }; } new A().g() === 1",
        "function F(a) { this.a = a; } F.prototype.g = function () { return this.a; }; new F(7).g() === 7",
        "const o = { get a() { return 1; }, set a(v) { this.b = v; }, async c() {}, *d() { yield 4; }, ['e']() { return 5; } };
         o.a = 3; o.a + o.b + o.d().next().value + o.e() === 13",
        "function f({ a, b: [c] }, ...d) { return a + c + d.length; } f({ a: 1, b: [2] }, 0, 0) === 5",
        "function f(a, b = 1, c) {} f.length === 1 && f.name === 'f' && 'prototype' in f && !('prototype' in (() => {}))",
        "function f() { 'use strict'; return this; } function g() { return this; } f() === undefined && g() === globalThis",
        "function f() { 'use strict'; return function () { return this; }; } f()() === undefined",
        "function t(s) { return s; } function f() { return t`a`; } f() === f()",
        "{ function f() { return 1; } } f() === 1",
        "function f() { { function g() { return 1; } } return g(); } f() === 1",
        "function f() { return /[}]\\/{/.test('}/{') && `}${ '{' }` === '}{'; } f()",
        "var f = () => { }; var g = function () {}; f() === undefined && g() === undefined",
    ]);
}

#[test]
fn a_late_function_has_the_text_that_was_written() {
    all_true(&[
        "function f ( a ) { /* } */ return a } /* after */ f(1); f.toString() === 'function f ( a ) { /* } */ return a }'",
        "function f() { function g ( ) { return 1 } return g } f().toString() === 'function g ( ) { return 1 }'",
        "function \u{e9}() { return '\u{1F600}}' } function g() { return h => { return h } }
         \u{e9}() === '\u{1F600}}' && g().toString() === 'h => { return h }'",
    ]);
}

#[test]
fn errors_come_when_the_script_is_parsed() {
    // Not here: `let a; let a;` in a function, which Boa's parser takes, with or without late functions.
    let mut wrong = Vec::new();
    for body in [
        "function f() { return 1 +; }",
        "function f() { break; }",
        "function f() { 'use strict'; with (a) b; }",
        "function f(a) { let a; }",
        "function f() { { let a; let a; } }",
        "class A { m() { return this.#p; } }",
        "function f() { super.a; }",
        "function f() { /(/; }",
        "function f() { return /a/gg; }",
    ] {
        let mut context = late_context();
        let script = format!("globalThis.ran = 1; {body}");
        match context.eval(Source::from_bytes(&script)) {
            Ok(value) => wrong.push(format!("{body}: ended with {}", value.display())),
            Err(error) => match error.try_native(&mut context) {
                Ok(error) if matches!(error.kind(), JsNativeErrorKind::Syntax) => {}
                _ => wrong.push(format!("{body}: not a SyntaxError")),
            },
        }
        let ran = context.eval(Source::from_bytes("typeof ran")).unwrap();
        if ran.to_string(&mut context).unwrap() != js_string!("undefined") {
            wrong.push(format!("{body}: the script ran"));
        }
    }
    assert!(wrong.is_empty(), "WRONG:\n{}", wrong.join("\n"));
}

#[test]
fn an_error_in_a_late_function_names_its_line() {
    let mut context = late_context();
    let script = "function f() {\n  return 1;\n}\nfunction g() {\n\n    null.x;\n}\nf(); g();";
    let error = context.eval(Source::from_bytes(script)).unwrap_err();
    let text = error.to_string();
    assert!(text.contains(":6:"), "{text}");
}

/// A host parses a script long before it runs it (`defer`). Its names are in the scope then, and a function
/// that is compiled in between must not see them. Once the script has run it does.
#[test]
fn a_late_function_and_a_script_that_is_parsed_and_has_not_run() {
    const READ: &str = "try { return y.name || y; } catch (e) { return e.name; }";
    let others = ["let y = 5", "const y = 5", "let a, b, c; class y {}; let d"];
    let bodies = [
        (
            "return typeof y;",
            "undefined",
            ["number", "number", "function"],
        ),
        (
            "return (() => { return typeof y; })();",
            "undefined",
            ["number", "number", "function"],
        ),
        (READ, "ReferenceError", ["5", "5", "y"]),
        (
            "'use strict'; try { y = 1; return y; } catch (e) { return e.name; }",
            "ReferenceError",
            ["1", "TypeError", "1"],
        ),
    ];
    let mut wrong = Vec::new();
    for (body, before, after) in bodies {
        for (other, after) in others.iter().zip(after) {
            // Called for the first time before the other script runs, or after it.
            for early in [true, false] {
                for late in [false, true] {
                    let mut context = Context::default();
                    context.set_late_functions(late);
                    let first = format!("function g() {{ {body} }}");
                    context.eval(Source::from_bytes(&first)).unwrap();
                    let g = context
                        .global_object()
                        .get(js_string!("g"), &mut context)
                        .unwrap();
                    let g = g.as_callable().unwrap();
                    let call = |context: &mut Context| {
                        let value = g.call(&JsValue::undefined(), &[], context).unwrap();
                        value.to_string(context).unwrap().to_std_string_escaped()
                    };
                    let script =
                        Script::parse(Source::from_bytes(other), None, &mut context).unwrap();
                    let mut seen = Vec::new();
                    let mut wanted = Vec::new();
                    if early {
                        seen.push(call(&mut context));
                        wanted.push(before);
                    }
                    script.evaluate(&mut context).unwrap();
                    for _ in 0..2 {
                        seen.push(call(&mut context));
                        wanted.push(after);
                    }
                    if seen != wanted {
                        wrong.push(format!(
                            "{body} | {other} | late {late}: {seen:?}, not {wanted:?}"
                        ));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "WRONG:\n{}", wrong.join("\n"));
}

/// A script that is read again in another realm, long enough to be kept: `read-before`.
fn read_again(script: &str, times: usize) -> (Context, Vec<JsValue>) {
    let mut context = late_context();
    let script = format!("{script}\n//{}", "-".repeat(1024));
    let values = (0..times)
        .map(|_| {
            let realm = context.create_realm().unwrap();
            realm.set_reader_group(NonZeroU64::MIN);
            let outer = context.enter_realm(realm);
            let value = context
                .eval(Source::from_bytes(&script))
                .and_then(|value| value.to_string(&mut context))
                .expect(&script);
            context.enter_realm(outer);
            value.into()
        })
        .collect();
    (context, values)
}

#[test]
fn a_script_read_again_does_the_same() {
    let script = "let outer = 'o';
        function f(a, b = a + 1) {
            const x = [a, b, outer, this === undefined];
            for (let i = 0; i < 2; i++) x.push(() => i + a);
            try { throw 1; } catch (e) { x.push(e); }
            class C { #p = a; static s = 2; get p() { return this.#p; } }
            x.push(new C().p, C.s);
            const o = { m() { return super.toString !== undefined; }, [a + 'k']: function g() { return typeof g; } };
            x.push(o.m(), o[a + 'k']());
            { function inner() { return arguments.length; } x.push(inner(1, 2)); }
            return x.map(v => typeof v === 'function' ? v() : v).join();
        }
        function* g(n) { yield n; yield* [n + 1]; }
        f(1) + [...g(5)]";
    let (context, values) = read_again(script, 4);
    for value in &values {
        assert_eq!(value, &values[0]);
    }
    assert!(context.read_before.kept_codes() >= 2);
}

#[test]
fn each_realm_has_its_own_code_of_a_script_read_again() {
    let script = "function f() { return 1; } f()";
    let before = COMPILED.get();
    assert_eq!(read_again(script, 3).0.read_before.kept_codes(), 1);
    assert_eq!(COMPILED.get() - before, 3);
}

/// Each reading of a tagged template is a site of its own.
#[test]
fn a_function_with_a_tagged_template_is_not_kept() {
    let script = format!(
        "function f() {{ const t = s => s; return t`a`; }}
        var v = f(), same = v === globalThis.last && v === f(); globalThis.last = v; same\n//{}",
        "-".repeat(1024)
    );
    let mut context = late_context();
    for _ in 0..4 {
        let value = context.eval(Source::from_bytes(&script)).unwrap();
        assert_eq!(value.as_boolean(), Some(false));
    }
    assert_eq!(context.read_before.kept_codes(), 0);
}

/// The script that was not used for the longest time goes, and only that one.
#[test]
fn the_oldest_script_is_dropped_when_there_is_no_room() {
    let mut context = late_context();
    // Reads a script whose page leaves at once, and gives how many are kept then.
    let mut read = |n: i32| {
        let script = format!("function f() {{ return {n}; }}\n//{}", "-".repeat(2048));
        Script::parse(Source::from_bytes(&script), None, &mut context).unwrap();
        boa_gc::force_collect();
        context.tidy_read_scripts();
        (context.read_before.scripts(), kept_bytes::get())
    };
    // The first reading is only noted.
    assert_eq!(read(0).0, 0);
    let (scripts, bytes) = read(0);
    assert_eq!(scripts, 1);
    // The text counts, which is most of it.
    assert!(bytes >= 2 * 1024, "{bytes}");
    // A context keeps as much as it leaves free.
    kept_bytes::set_limit(2 * (3 * bytes + bytes * 3 / 4));
    for n in 1..8 {
        let wanted = 3.min(usize::try_from(n).unwrap() + 1);
        read(n);
        let (scripts, bytes) = read(n);
        assert_eq!(scripts, wanted, "{n}");
        // Used again each time, so it is never the oldest: it is there and is not kept anew.
        assert_eq!(read(0), (wanted, bytes), "{n}");
    }
}

/// What is kept holds the source of the script and is found by the text that was read. That needs a
/// parser that collects each text as it stands.
#[test]
fn a_script_is_found_by_the_text_that_it_was_read_from() {
    for script in [
        "function f() { return 1; }\nf()",
        "#!x\r\nfunction f() {\r\n return `a\r\nb`; }\r\nf() + f.toString()\r",
        "function f() { return '\u{1F600}\u{2028}'; } // \u{1F600}\r\r\nf()",
    ] {
        let (context, values) = read_again(script, 3);
        assert_eq!(values[0], values[2]);
        // Read three times and kept once: it was found again.
        assert_eq!(context.read_before.scripts(), 1, "{script:?}");
    }
}

#[test]
fn a_source_that_is_not_the_text_is_not_kept() {
    let mut kept = ReadBefore::default();
    let units: Vec<u16> = format!("//{}", "-".repeat(1024)).encode_utf16().collect();
    let (table, reading) = kept
        .table(
            ReaderGroup::OneRealm(0),
            &units,
            Goal::Script { strict: false },
        )
        .unwrap();
    let mut other = boa_ast::SourceText::with_capacity(0);
    other.collect_code_units(&units[1..]);
    let Reading::New(key) = reading else {
        panic!("{reading:?}");
    };
    kept.keep(key, table, &units, &SourceText::new(other));
    assert_eq!((kept.scripts(), kept.noted_scripts()), (0, 0));
}

/// The check of a sloppy text takes it for right. A strict context must not take its word.
#[test]
fn a_strict_context_does_not_take_what_a_sloppy_one_read() {
    let mut context = late_context();
    let script = format!(
        "function f() {{ with ({{}}) {{}} }} 1\n//{}",
        "-".repeat(1024)
    );
    for strict in [false, false, true, true, false] {
        context.strict(strict);
        let result = context.eval(Source::from_bytes(&script));
        assert_eq!(result.is_err(), strict, "{result:?}");
    }
}

/// Runs a module and gives what it left in `globalThis.r`, and how many functions were compiled late.
fn run_module(context: &mut Context, source: &str) -> (String, usize) {
    let before = COMPILED.get();
    let module = Module::parse(Source::from_bytes(source), None, context).expect(source);
    let promise = module.load_link_evaluate(context);
    context.run_jobs().expect(source);
    assert_eq!(
        promise.state(),
        PromiseState::Fulfilled(JsValue::undefined()),
        "{source}"
    );
    let value = context.eval(Source::from_bytes("String(r)")).unwrap();
    (value.display().to_string(), COMPILED.get() - before)
}

#[test]
fn the_functions_of_a_module_wait() {
    for (script, wanted, count) in [
        (
            "function f() { return 1; } function g() { return 2; } globalThis.r = f() + f();",
            "2",
            1,
        ),
        (
            "export default function () { return 1; } globalThis.r = 3;",
            "3",
            0,
        ),
        (
            "export function f() { return h(); } const h = () => { return 4; }; globalThis.r = f();",
            "4",
            2,
        ),
        // Strict, without `this`, and with names of the module that change.
        (
            "function f() { return this === undefined; } globalThis.r = f();",
            "true",
            1,
        ),
        (
            "globalThis.r = (() => { const f = () => { return this; }; return f(); })() === undefined;",
            "true",
            1,
        ),
        (
            "let n = 1; const f = () => { return n++; }; f(); n = 5; f(); globalThis.r = n;",
            "6",
            1,
        ),
        (
            "function f() { try { return n; } catch (e) { return e.name; } } globalThis.r = f(); let n;",
            "ReferenceError",
            1,
        ),
        (
            "const c = 1; function f() { try { c = 2; } catch (e) { return e.name; } } globalThis.r = f();",
            "TypeError",
            1,
        ),
        // What only a module has.
        (
            "function f() { return typeof import.meta; } globalThis.r = f();",
            "object",
            1,
        ),
        (
            "const n = await 7; function f() { return n; } globalThis.r = f();",
            "7",
            1,
        ),
        (
            "function f(a) { return a<!--a
                ; } globalThis.r = f(1);",
            "false",
            1,
        ),
        (
            "class A { #p = 1; m() { return this.#p; } static s() { return new A().m(); } } globalThis.r = A.s();",
            "1",
            2,
        ),
        (
            "async function f() { await null; globalThis.r = 9; } await f();",
            "9",
            1,
        ),
        // A direct `eval` in the module itself is strict and adds nothing.
        (
            "eval('var a = 1'); function f() { return typeof a; } globalThis.r = f();",
            "undefined",
            1,
        ),
        (
            "function f() { return eval('1'); } globalThis.r = f();",
            "1",
            0,
        ),
        (
            "function f ( ) { return 1 } globalThis.r = f.toString();",
            "function f ( ) { return 1 }",
            0,
        ),
    ] {
        let mut context = late_context();
        assert_eq!(
            run_module(&mut context, script),
            (format!("{wanted:?}"), count),
            "{script}"
        );
        context.set_late_functions(false);
        assert_eq!(
            run_module(&mut context, script),
            (format!("{wanted:?}"), 0),
            "{script}"
        );
    }
}

/// Its error comes when the module is parsed, also where the text is a right script.
#[test]
fn errors_come_when_the_module_is_parsed() {
    for source in [
        "function f() { with (a) b; }",
        "function f() { await 1; }",
        "function f() { var await; }",
        "function f() { return 010; }",
        "function f() { let a; let a; }",
        "function f() { export var a; }",
        "function f() { new.target.#a; }",
    ] {
        let mut context = late_context();
        let result = Module::parse(Source::from_bytes(source), None, &mut context);
        assert!(result.is_err(), "{source}");
    }
}

/// The same text as a script and as a module are two texts.
#[test]
fn a_module_does_not_take_what_a_script_read() {
    let mut context = late_context();
    let source = format!(
        "function f() {{ with ({{}}) {{}} }} globalThis.r = 1;\n//{}",
        "-".repeat(1024)
    );
    for _ in 0..3 {
        assert!(context.eval(Source::from_bytes(&source)).is_ok());
        assert!(Module::parse(Source::from_bytes(&source), None, &mut context).is_err());
    }
}

#[test]
fn a_module_read_again_does_the_same() {
    let mut context = late_context();
    let source = format!(
        "let n = 1; export function f() {{ return () => {{ return n++; }}; }} f()(); globalThis.r = f()();\n//{}",
        "-".repeat(1024)
    );
    for round in 0..3 {
        let realm = context.create_realm().unwrap();
        realm.set_reader_group(NonZeroU64::MIN);
        let outer = context.enter_realm(realm);
        assert_eq!(run_module(&mut context, &source).0, "\"2\"", "{round}");
        context.enter_realm(outer);
    }
    assert_eq!(context.read_before.scripts(), 1);
    assert_eq!(context.read_before.kept_codes(), 2);
}

#[test]
fn the_functions_of_an_indirect_eval_and_of_function_wait() {
    for (script, wanted) in [
        (
            "(0, eval)('function f() { return 1; } function g() {} f() + f()')",
            1,
        ),
        (
            "(0, eval)('let n = 1; var f = () => { return ++n; }; f() + f()')",
            1,
        ),
        (
            "(0, eval)('\"use strict\"; var n = 1; function f() { return n; } f()')",
            1,
        ),
        (
            "Function('a', 'function g() { return a; } function h() {} return g() + g()')(1)",
            1,
        ),
        ("Function('return function () { return 1; }')()()", 1),
        // The function itself is parsed when it is made.
        ("Function('return 1')()", 0),
        // A direct one can be run beside others that add variables.
        ("eval('function f() { return 1; } f()')", 0),
        // An `eval` in the body of the function.
        (
            "Function('eval(\"var a\"); function g() { return 1; } return g()')()",
            0,
        ),
    ] {
        assert_eq!(compiled(script), wanted, "{script}");
    }
}

#[test]
fn a_late_function_of_a_string_sees_what_is_around_it() {
    all_true(&[
        "let x = 'out'; function f() { let x = 'in'; return (0, eval)('(function () { return () => { return x; }; })')()(); } f() === 'out'",
        "(0, eval)('let hidden = 1; var f = function () { return hidden++; }'); f(); f() === 2 && typeof hidden === 'undefined'",
        "(0, eval)('\"use strict\"; let a = 2; globalThis.g = function () { return [a, this]; }'); g()[0] === 2 && (0, g)()[1] === undefined",
        "(0, eval)('{ let b = 3; var h = () => { return b; }; }'); h() === 3",
        "var made = Function('a', 'b = a + 1', '...c', 'let d = 4; return { m() { return [a, b, c.length, d++].join(); } }')(1, undefined, 0, 0);
         made.m(); made.m() === '1,2,2,5'",
        "Function('return () => { return arguments[0]; }')(7)() === 7",
        "const o = {}; Function('return () => { return this; }').call(o)() === o",
        "new (Function('this.f = () => { return new.target; }'))().f() !== undefined",
        "with ({ y: 1 }) { var k = Function('return () => { return typeof y; }')()() } k === 'undefined'",
        "with ({ y: 1 }) { var l = (0, eval)('(() => { return typeof y; })')(); } l === 'undefined'",
        "Function('return function f ( ) { return 1 }')().toString() === 'function f ( ) { return 1 }'",
        "var GF = Object.getPrototypeOf(function* () {}).constructor; [...GF('const f = () => { return 3; }; yield f(); yield 4')()].join() === '3,4'",
    ]);
}

/// The parameters and the body are two texts, and only one can be that of the functions in them.
#[test]
fn a_function_in_the_parameters_does_not_take_the_text_of_the_body() {
    let mut scripts = Vec::new();
    for (parameter, get) in [
        ("a = function f(){return 12345}", "a"),
        ("a = () => {return 12345}", "a"),
        ("a = () => 12345", "a"),
        ("a = class A {b(){return 12345}}", "a"),
        ("a = class A {b(){return 12345}}", "a.prototype.b"),
        ("a = {b(){return 12345}}", "a.b"),
        ("{a = () => 12345} = {}", "a"),
        ("...[a = () => 12345]", "a"),
    ] {
        // Shorter than the place of the function in the parameters, and longer; without and with a function.
        for rest in [
            String::new(),
            format!("/*{}*/", "x".repeat(300)),
            "; function g(){}".to_owned(),
            format!("; function g(){{}} /*{}*/", "x".repeat(300)),
        ] {
            scripts.push(format!(
                "var s = Function({parameter:?}, {:?})().toString(); s.includes('[native code]') && !s.includes('x')",
                format!("return {get}{rest}")
            ));
        }
        scripts.push(format!(
            "Function('n', {parameter:?}, 'function g() {{ return [typeof a, n].join(); }} return g')(7)().endsWith(',7')",
        ));
    }
    scripts.push(
        "Function('a = () => { return b; }', 'b', 'function g() { return a() + b; } return g()')(undefined, 2) === 4"
            .to_owned(),
    );
    all_true(&scripts.iter().map(String::as_str).collect::<Vec<_>>());
}

/// The text of a body is kept only if a function is in it, whether functions wait or not.
#[test]
fn the_text_of_a_body_is_not_kept_for_nothing() {
    for (body, kept) in [
        ("", false),
        ("return 1", false),
        ("if (a) { return {b: [`${1}`]} }", false),
        ("with (a) { eval('() => { }') }", false),
        ("return () => 1", true),
        ("return async () => 1", true),
        ("return {a: [1, function () {}]}", true),
        ("function* a() {}", true),
        ("async function a() {}", true),
        ("return {a() {}}", true),
        ("return {get a() { return 1 }}", true),
        ("return class {}", true),
        ("class A {}", true),
        ("for (;;) { try {} catch ([a = () => 1]) {} }", true),
    ] {
        for late in [false, true] {
            let mut context = late_context();
            context.set_late_functions(late);
            let script = format!("Function('a', {body:?})");
            let function = context.eval(Source::from_bytes(&script)).expect(body);
            let function = function.as_object().expect(body);
            let function = function
                .downcast_ref::<crate::builtins::function::OrdinaryFunction>()
                .expect(body);
            let text = function
                .codeblock()
                .source_info()
                .text_spanned()
                .source_text();
            assert_eq!(!text.units().is_empty(), kept, "{body} {late}");
        }
    }
}

/// `toString` of a function in the body gives the same, whether functions wait or not.
#[test]
fn the_text_of_a_function_in_a_body_is_the_same_early_and_late() {
    for (script, wanted) in [
        ("Function('return () => 1')()", "() => 1"),
        (
            "Function('return function f ( ) { }')()",
            "function f ( ) { }",
        ),
        ("Function('return class { }')()", "class { }"),
        ("Function('a = 1', 'return {b ( ) { }}')().b", "b ( ) { }"),
    ] {
        for late in [false, true] {
            let mut context = late_context();
            context.set_late_functions(late);
            let script = format!("{script}.toString() === '{wanted}'");
            let same = context.eval(Source::from_bytes(&script)).expect(&script);
            assert_eq!(same.as_boolean(), Some(true), "{script} {late}");
        }
    }
}

#[test]
fn a_text_with_a_function_is_told_from_data() {
    let answer = |text: &str| {
        let units: Vec<_> = text.encode_utf16().collect();
        crate::read_before::may_have_a_function(&units)
    };
    // Wherever the search is cut into blocks, also between the two signs.
    for length in 0..70 {
        let data = "a".repeat(length);
        for space in ["", " ", "\n\t \r", &" ".repeat(40)] {
            for (text, wanted) in [
                (format!("{data}){space}{{"), true),
                (format!("{data}=>{space}{{}}{data}"), true),
                (format!("{{{data}{{){space}{{"), true),
                (format!("{data}{space}{{"), false),
                (format!("{data}){space}a{{"), false),
                (format!("{data}){space}{data}"), false),
            ] {
                assert_eq!(answer(&text), wanted, "{text:?}");
            }
        }
    }
    assert!(!answer(""));
}

/// Errors in a function that waits come from `eval` and `Function`, not from the call.
#[test]
fn errors_come_when_the_string_is_compiled() {
    let wrong = [
        "() => { return 1 +; }",
        "function f() { let a; let a; }",
        "() => { super.a; }",
        "function f() { this.#a; }",
        "function f() { 'use strict'; with (a) b; }",
        "() => { import.meta; }",
    ];
    for body in wrong {
        for make in ["(0, eval)", "Function", "eval"] {
            let script = format!(
                "let e; try {{ {make}({body:?}); }} catch (error) {{ e = error; }} e instanceof SyntaxError"
            );
            let value = late_context().eval(Source::from_bytes(&script)).unwrap();
            assert_eq!(value.as_boolean(), Some(true), "{make} {body}");
        }
    }
}

/// Drops what did not run since the last call of this, which the engine also does by itself.
fn drop_twice(context: &mut Context) {
    context.drop_unrun_code();
    context.drop_unrun_code();
}

/// What `source` gives, and how many functions were compiled for it.
fn run_in(context: &mut Context, source: &str) -> (String, usize) {
    let before = COMPILED.get();
    let value = context
        .eval(Source::from_bytes(source))
        .expect("the script runs");
    (value.display().to_string(), COMPILED.get() - before)
}

#[test]
fn code_that_did_not_run_is_made_again() {
    let context = &mut late_context();
    run_in(
        context,
        "function twice(a) { return a * 2 } function other() { return 1 }",
    );
    assert_eq!(run_in(context, "twice(4) + other()"), ("9".into(), 2));

    // The first time only forgets that they ran.
    context.drop_unrun_code();
    assert_eq!(run_in(context, "twice(5)"), ("10".into(), 0));
    // `twice` ran since, `other` did not.
    context.drop_unrun_code();
    assert_eq!(run_in(context, "twice(6)"), ("12".into(), 0));
    assert_eq!(run_in(context, "other()"), ("1".into(), 1));

    drop_twice(context);
    assert_eq!(run_in(context, "twice(7) + other()"), ("15".into(), 2));
}

#[test]
fn a_full_collection_and_new_code_drop_what_did_not_run() {
    let context = &mut late_context();
    run_in(
        context,
        "function one() { return 1 } function two() { return 2 } function three() { return 3 }",
    );
    assert_eq!(run_in(context, "one()"), ("1".into(), 1));
    boa_gc::force_collect();
    // Compiling `two` looks: `one` ran since it was made.
    assert_eq!(run_in(context, "two()"), ("2".into(), 1));
    boa_gc::force_collect();
    assert_eq!(run_in(context, "three()"), ("3".into(), 1));
    assert_eq!(run_in(context, "one()"), ("1".into(), 1));
}

#[test]
fn closures_and_constructors_work_after_their_code_was_dropped() {
    let context = &mut late_context();
    run_in(
        context,
        "function outer(start) { let n = start; return { up() { n += 1; return n }, get() { return n } } }
         function Made(x) { this.x = x }
         var a = outer(10), b = outer(20);
         a.up(); new Made(1);",
    );
    drop_twice(context);
    let (value, compiled) = run_in(
        context,
        "[a.up(), b.up(), a.get(), outer(30).up(), new Made(2).x, Made.prototype.constructor === Made].join()",
    );
    assert_eq!(value, "\"12,21,12,31,2,true\"");
    // The two functions in the new `outer` are new ones.
    assert_eq!(compiled, 5);
}

#[test]
fn code_that_runs_stays_until_it_is_done() {
    let context = &mut late_context();
    context
        .register_global_callable(
            js_string!("drop"),
            0,
            NativeFunction::from_fn_ptr(|_, _, context| {
                drop_twice(context);
                boa_gc::force_collect();
                Ok(JsValue::undefined())
            }),
        )
        .expect("the function is registered");
    let (value, _) = run_in(
        context,
        "function running(a) { let b = a + 1; drop(); return [a, b, 'kept'].join() }
         function* steps() { yield 1; yield 2 }
         var s = steps();
         var first = s.next().value;
         var r = running(1);
         drop();
         [r, first, s.next().value, steps().next().value, running(5)].join(';')",
    );
    assert_eq!(value, "\"1,2,kept;1;2;1;5,6,kept\"");
}

#[test]
fn code_with_a_template_stays() {
    let context = &mut late_context();
    run_in(
        context,
        "function tag(s) { return s }
         function site() { return tag`x` }
         function around() { function inner() { return tag`y` } return inner }
         var first = site(), inner = around(), second = inner();",
    );
    drop_twice(context);
    let (value, _) = run_in(context, "[site() === first, around()() === second].join()");
    assert_eq!(value, "\"true,true\"");
}

#[test]
fn code_inside_with_or_below_eval_stays() {
    let context = &mut late_context();
    run_in(
        context,
        "var o = { v: 1 }; var f, g;
         with (o) { f = function () { return v } }
         (function () { var w = 2; eval(''); g = function () { return w } })();
         f(); g();",
    );
    drop_twice(context);
    assert_eq!(run_in(context, "f() + g()"), ("3".into(), 0));

    // A strict `eval` adds no variables, so a function beside it waits for its first call.
    let (_, compiled) = run_in(
        context,
        "var h; (function () { 'use strict'; var w = 4; eval(''); h = function () { return w } })(); h();",
    );
    // The outer function has the `eval` and does not wait; `h` does.
    assert_eq!(compiled, 1);
    drop_twice(context);
    assert_eq!(run_in(context, "h()"), ("4".into(), 0));
}
