//! Environments that stay off the heap until something keeps them (topic `open-environments`, see
//! `PRECK.md`).

use crate::{Context, Source, environments::CLOSED};

/// Runs each script in a context of its own. Each has to end with `true`. Names all that do not.
fn all_true(scripts: &[&str]) {
    let wrong: Vec<_> = scripts
        .iter()
        .filter_map(|script| {
            let end = std::panic::catch_unwind(|| {
                let mut context = Context::default();
                let value = context.eval(Source::from_bytes(script));
                let jobs = context.run_jobs();
                match (value, jobs) {
                    (Ok(value), Ok(())) if value.as_boolean() == Some(true) => None,
                    // A script with jobs says at the end of them whether it is right.
                    (Ok(value), Ok(())) if value.is_undefined() => {
                        let done = context.eval(Source::from_bytes("done")).ok()?;
                        (done.as_boolean() != Some(true)).then(|| done.display().to_string())
                    }
                    (Ok(value), Ok(())) => Some(value.display().to_string()),
                    (Err(error), _) | (_, Err(error)) => Some(error.to_string()),
                }
            });
            end.unwrap_or_else(|_| Some("a panic".into()))
                .map(|end| format!("{script}\n    ended with {end}"))
        })
        .collect();
    assert!(wrong.is_empty(), "WRONG:\n{}", wrong.join("\n"));
}

/// How many environments moved to the heap while the script ran.
fn closed(script: &str) -> usize {
    let before = CLOSED.get();
    Context::default()
        .eval(Source::from_bytes(script))
        .expect(script);
    CLOSED.get() - before
}

#[test]
fn only_environments_that_something_keeps_move_to_the_heap() {
    for (script, wanted) in [
        // `a` is a variable of an environment, because a function in `f` uses it. That one is never made.
        (
            "function f(a, b) { if (b) return () => a; return a; } for (let i = 0; i < 100; i++) f(i, false);",
            0,
        ),
        (
            "function f(a, b) { if (b) return () => a; return a; } for (let i = 0; i < 100; i++) f(i, i < 10);",
            10,
        ),
        // Two function objects of one call keep the same environment.
        ("function f(a) { return [() => a, () => a]; } f(1);", 1),
        // The block is around the function that uses it, and the function `f` is around the block.
        (
            "function f(a) { { let b = a; return () => a + b; } } f(1);",
            2,
        ),
        // The block ended before the function object was made.
        (
            "function f(a, c) { { let b = a; if (c) (() => b)(); } return () => a; } f(1, false);",
            1,
        ),
        // `new.target` and `super` need an environment for the call, and nothing keeps it.
        ("function F() { this.a = new.target; } new F(); new F();", 0),
        // A mapped `arguments` object writes the parameters.
        ("function f(a) { return arguments; } f(1);", 1),
        ("function f(a) { 'use strict'; return arguments; } f(1);", 0),
    ] {
        assert_eq!(closed(script), wanted, "{script}");
    }

    // Making a class keeps the environment of its name. Its constructor and a method with `super` need one
    // for each call, and nothing keeps those.
    let classes = "class A { m() { return 1; } } class B extends A { m() { return super.m(); } }";
    let calls = format!("{classes} for (let i = 0; i < 100; i++) new B().m();");
    assert_eq!(closed(&calls), closed(classes));
}

#[test]
fn a_variable_is_one_before_and_after_its_environment_moves() {
    all_true(&[
        "function f(a) { a++; const g = () => a++; a++; g(); return a * 10 + g(); } f(1) === 44",
        "function f(a) { const g = () => a; { let b = 1; const h = () => b; b = a = 5; return g() + h(); } } f(1) === 10",
        "function f() { let r = []; for (let i = 0; i < 3; i++) { if (i !== 1) r.push(() => i++); i += 0; } return r.map(g => g() + g()).join(); }
         f() === '1,5'",
        "function f() { let r = []; for (const k of [1, 2]) { let s = k; { let t = s; r.push(() => [k, s, t]); s = 7; } } return r.map(g => g()).join(); }
         f() === '1,7,1,2,7,2'",
        // Two levels, moved at different times.
        "function f() { let a = 1; const g = () => a; { let b = 2; a = 3; const h = () => a + b; b = 4; return g() + h(); } } f() === 10",
        // Moved, then another one is opened on it, and ends.
        "function f() { let a = 1; const g = () => a; { let b = 2; if (!b) (() => b); a += b; } { let c = 3; if (!c) (() => c); a += c; } return g(); } f() === 6",
        "function f(n) { let a = n; const g = n ? f(n - 1) : () => 0; const h = () => a + g(); a *= 2; return h; } f(5)() === 30",
        "function f(a) { arguments[0] = 7; const g = () => a; a++; return g() + arguments[0]; } f(1) === 16",
        "function f(a) { const g = () => a; arguments[0] = 7; return g() + a; } f(1) === 14",
        "const f = function g(n) { if (n) return () => g; return typeof g; }; f(0) + typeof f(1)() === 'functionfunction'",
        "function f() { try { (() => a)(); } catch (e) { return e instanceof ReferenceError && (() => e)() === e; } let a; } f()",
    ]);
}

#[test]
fn an_exception_leaves_the_environments_of_the_handler() {
    all_true(&[
        "function f(a) { let r = 0; for (let i = 0; i < 4; i++) { try { let b = i; if (i === 9) (() => a + b + i); { let c = b; if (c === 9) (() => c); if (i % 2) throw c; } r += b; } catch (e) { r += e * 10; } } return r + a; }
         f(100) === 142",
        // The first is on the heap when the exception comes, the second is not.
        "function f(a) { const g = () => a; try { let b = 1; if (!a) (() => b); throw b; } catch (e) { a += e; } return g(); } f(1) === 2",
        "function f(a) { try { let b = 1; const g = () => b; { let c = 2; if (!a) (() => c); throw g; } } catch (e) { a += e(); } if (!a) (() => a); return a; } f(1) === 2",
        "function t(n) { let a = n; if (n < 0) (() => a); if (n === 0) throw a; t(n - 1); }
         function f(b) { try { t(5); } catch (e) { b += e; } if (b < 0) (() => b); return b; } f(3) === 3",
        "function f(a) { a: { let b = 1; if (!a) (() => b); break a; } for (const x of [1, 2]) { let c = x; if (!a) (() => c); if (x === 1) continue; return a + c; } } f(1) === 3",
        // Variables are found by their index. If the environment of the `try` stayed, both calls of `g` would have
        // their `x` in it, and so the same one.
        "function f(a) { try { let b = 1; if (!a) (() => b); throw b; } catch (e) { a += e; } const g = x => () => x; const p = g(1), q = g(2); return p() * 10 + q() + a; } f(1) === 14",
    ]);
}

#[test]
fn eval_and_with_see_open_environments() {
    all_true(&[
        "function f(a) { let b = 2; return eval('a + b'); } f(1) === 3",
        "function f(a) { eval('var b = a + 1; a = 5'); const g = () => a + b; b++; return g(); } f(1) === 8",
        "function f(a) { eval('var b = 1'); const r = delete b; return r && typeof b === 'undefined' && !delete a; } f(1)",
        "function f(a) { eval('var b = 1'); eval('var c = 2'); delete b; eval('var b = 3'); return b + c + (delete c) + typeof c; } f(1) === '6undefined'",
        // A variable that is declared again after it was deleted has no value.
        "function f(a) { eval('var b = 1'); delete b; eval('var b'); return b === undefined; } f(1)",
        // Two open environments inside the one where the `eval` added its variable.
        "var x = 'global'; function f(a) { eval('var x = 1'); { let b = 2; if (!a) (() => b); { let c = 3; if (!a) (() => c); return x + b + c; } } } f(1) === 6",
        "var x = 'global'; function f(x) { if (!x) (() => x); return (0, eval)('x') + x; } f('own') === 'globalown'",
        "function f(a, o) { if (!a) (() => a); with (o) { let c = a; if (!a) (() => c); return () => a + c; } } f(1, { a: 5 })() === 10",
        "function f(a, o) { let r; with (o) { r = a; } if (!a) (() => a); return r + a; } f(1, { a: 5 }) === 6",
        "function f(a) { if (!a) (() => a); return JSON.parse('[1, 2]').length + a; } f(1) === 3",
        "function f(a) { if (!a) (() => a); return new Function('return typeof a')() + a; } f(1) === 'undefined1'",
    ]);
}

// The direct way to a variable is only for one that is where the compiler put it (topic `name-access`).
#[test]
fn a_variable_that_is_not_where_the_compiler_put_it() {
    all_true(&[
        // An `eval` puts another `x` between the variable and its user.
        "function f(s) { let x = 1; return (function () { eval(s); return (() => x)(); })(); } f('var x = 2') === 2",
        "function f(s) { let x = 1; (function () { eval(s); (() => { x = 5; })(); })(); return x; } f('var x = 2') === 1",
        "function f(s) { let x = 1; (function () { eval(s); (() => { x = 5; })(); })(); return x; } f('') === 5",
        "function f(s) { let x = 1; return (function () { eval(s); { let y = 3; if (!s) (() => y); return x + y; } })(); } f('var x = 2') === 5",
        // It is taken away again.
        "function f(s) { let x = 1; return (function () { eval(s); const g = () => x; const r = g(); delete x; return r * 10 + g(); })(); } f('var x = 2') === 21",
        "function f() { eval('var v = 1; var g = () => v'); const r = g(); delete v; let e; try { g(); } catch (x) { e = x; } return r === 1 && e instanceof ReferenceError; } f()",
        // A variable without a value is not written and not read.
        "function f() { const g = () => { x = 1; }; let e; try { g(); } catch (y) { e = y; } let x; const u = x; g(); return e instanceof ReferenceError && u === undefined && x === 1; } f()",
        "function f() { const g = () => { x += 1; }; let e; try { g(); } catch (y) { e = y; } let x = 1; g(); return e instanceof ReferenceError && x === 2; } f()",
        "function f() { const g = () => x; let e; try { g(); } catch (y) { e = y; } let x = 1; return e instanceof ReferenceError && g() === 1; } f()",
        "function f() { const g = () => { [x] = [1]; }; try { g(); } catch (y) { return y instanceof ReferenceError; } let x; } f()",
    ]);
}

#[test]
fn this_and_super_in_open_environments() {
    all_true(&[
        "class A { constructor(a) { this.a = a; } } class B extends A { constructor() { super(3); this.b = new.target === B; } } const b = new B(); b.b && b.a === 3",
        "class A {} class B extends A { constructor(c) { const f = () => this; if (c) super(); this.d = f() === this; } } let e; try { new B(false); } catch (x) { e = x; } new B(true).d && e instanceof ReferenceError",
        "class A {} class B extends A { constructor() { try { this; } catch (e) { super(); this.e = e instanceof ReferenceError; } try { super(); } catch (e) { this.f = e instanceof ReferenceError; } } } const b = new B(); b.e && b.f",
        "class A { m() { return this.x; } } class B extends A { x = 4; m() { return super.m() + (() => super.m())(); } } new B().m() === 8",
        "function F() { return () => new.target; } new F()() === F && F()() === undefined",
    ]);
}

#[test]
fn a_call_that_is_suspended_keeps_its_environments() {
    all_true(&[
        "function* f(a) { for (let i = 0; i < 2; i++) { let b = i; if (a < 0) (() => a + b + i); a += yield a + b; } return a; }
         const g = f(1), h = f(10); [g.next().value, h.next().value, g.next(5).value, h.next(6).value, g.next(1).value, h.next(1).value].join() === '1,10,7,17,7,17'",
        "function* f(a) { let r = () => a; { let b = 1; if (!a) (() => b); a = yield b; } yield r(); } const g = f(1); g.next(); g.next(9).value === 9",
        "function* f() { let a = 1; if (!a) (() => a); try { yield a; } finally { a++; done = a; } } var done; const g = f(); g.next(); g.return(5).value === 5 && done === 2",
        "var done; async function f(a) { let r = 0; for (let i = 0; i < 3; i++) { let b = a; if (r < 0) (() => a + b + i); r += await b + i; a++; } return r; }
         Promise.all([f(1), f(10)]).then(([a, b]) => { done = a + b === 9 + 36; }); undefined",
        "var done; async function* f(a) { for (let i = 0; i < 2; i++) { let b = a + i; if (a < 0) (() => b); yield await b; } }
         (async () => { let r = 0; for await (const x of f(3)) { let y = x; if (r < 0) (() => y); r += y; } done = r === 7; })(); undefined",
    ]);
}

/// The collector runs while environments are open: what only they hold has to stay.
#[test]
fn a_collection_leaves_what_an_open_environment_holds() {
    let mut context = Context::default();
    context
        .register_global_callable(
            crate::js_string!("gc"),
            0,
            crate::NativeFunction::from_fn_ptr(|_, _, _| {
                boa_gc::force_collect();
                Ok(crate::JsValue::undefined())
            }),
        )
        .expect("the function is registered");
    let script = "function f(n) { let o = { n, p: [n] }; if (n < 0) return () => o; gc(); if (n) f(n - 1);
             { let q = { o }; if (n === 2) { const g = () => q; o = null; gc(); return g().o.p[0]; } }
             gc(); return o.p[0]; }
         function* h() { let o = { a: 1 }; if (!o) (() => o); yield 0; gc(); yield o.a; }
         const g = h(); g.next(); gc(); [f(4), f(2), g.next().value].join()";
    let value = context
        .eval(Source::from_bytes(script))
        .expect("the script");
    assert_eq!(value.display().to_string(), "\"4,2,1\"");
}

/// A suspended generator is on the heap and can still have open environments. The collector has to follow them, or
/// a circle through one is never freed.
#[test]
fn a_circle_through_an_open_environment_is_freed() {
    let mut context = Context::default();
    let mut run = |script: &str| {
        context
            .eval(Source::from_bytes(script))
            .expect("the script");
    };
    run(
        "function* h(b) { { let x = b; if (!x) (() => x); yield 1; yield 2; } }
         function mk() { const b = {}; b.g = h(b); b.g.next(); }",
    );
    let counts = [0; 4].map(|_| {
        run("for (let i = 0; i < 200; i++) mk();");
        for _ in 0..3 {
            boa_gc::force_collect();
        }
        boa_gc::control::live_allocations()
    });
    // A round that leaks keeps at least one allocation for each of its 200 circles.
    assert!(counts[3] < counts[0] + 200, "{counts:?}");
}
