//! Functions that are parsed when they are first called (topic `late-parse`, see `PRECK.md`).

use crate::{
    Context, JsNativeErrorKind, JsValue, Script, Source, bytecompiler::COMPILED, js_string,
    property::Attribute,
};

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
    let before = COMPILED.get();
    let mut context = Context::default();
    assert!(!context.late_functions());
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

/// Boa's parser refuses some scripts that are right, and the check takes them. Without late functions the
/// whole script fails; here the call does, each time, and the rest runs. When the parser takes this one,
/// another one of `PARSER_REFUSES` in `boa_parser::check` has to stand here.
const ONLY_THE_PARSER_REFUSES: &str = "switch (1) { case b => 1: let b; } return 2;";

#[test]
fn what_only_the_parser_refuses_fails_at_the_call() {
    const BODY: &str = ONLY_THE_PARSER_REFUSES;
    let script = format!("function f() {{ {BODY} }}");
    assert!(
        Context::default()
            .eval(Source::from_bytes(&script))
            .is_err(),
        "the parser takes it now"
    );
    all_true(&[&format!(
        "let seen = [];
         function f() {{ {BODY} }}
         const o = {{ m() {{ {BODY} }} }};
         function* g() {{ {BODY} }}
         function right() {{ return 'right'; }}
         function around() {{ try {{ f(); }} finally {{ seen.push('finally'); }} }}
         for (const call of [f, f, () => new f(), () => o.m(), g, around])
             try {{ call(); seen.push('no error'); }}
             catch (e) {{ seen.push(e instanceof SyntaxError); }}
         const message = () => {{ try {{ f(); }} catch (e) {{ return e.message; }} }};
         seen.push(right(), typeof f, f.length, message() === message());
         seen.join() === 'true,true,true,true,true,finally,true,right,function,0,true'
             || seen.join()"
    )]);
}

#[test]
fn an_error_in_a_late_function_names_its_line() {
    let mut context = late_context();
    let script = "function f() {\n  return 1;\n}\nfunction g() {\n\n    null.x;\n}\nf(); g();";
    let error = context.eval(Source::from_bytes(script)).unwrap_err();
    let text = error.to_string();
    assert!(text.contains(":6:"), "{text}");
}

/// The error of a late parse is one of the function's realm, like every other error of a call.
#[test]
fn the_error_at_the_call_belongs_to_the_realm_of_the_function() {
    let mut context = late_context();
    let other = context.create_realm().unwrap();
    let old = context.enter_realm(other);
    let script = format!(
        "var bad = function () {{ {ONLY_THE_PARSER_REFUSES} }}; var S = SyntaxError; globalThis"
    );
    let global = context.eval(Source::from_bytes(&script)).unwrap();
    context.enter_realm(old);
    context
        .register_global_property(js_string!("other"), global, Attribute::all())
        .unwrap();
    let script = "const seen = [];
        for (const call of [() => other.bad(), () => new other.bad(), () => [1].map(other.bad)])
            try { call(); seen.push('no error'); }
            catch (e) { seen.push(e instanceof other.S, e instanceof SyntaxError); }
        seen.join()";
    let seen = context.eval(Source::from_bytes(script)).unwrap();
    assert_eq!(
        seen.to_string(&mut context).unwrap(),
        js_string!("true,false,true,false,true,false")
    );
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
