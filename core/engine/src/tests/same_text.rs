//! The code of a function that is taken for another function with the same text: `same-text`.
//!
//! These tests run with debug assertions, so each copy is also held against what the compiler makes.

use crate::{
    Context, JsValue, Module, Source,
    bytecompiler::{COMPILED, COPIED},
    forget_read_scripts, js_string,
    object::JsObject,
    read_before::kept_bytes,
    realm::Realm,
    script::Script,
};
use cow_utils::CowUtils;
use indoc::indoc;
use std::num::NonZeroU64;

fn context() -> Context {
    let mut context = Context::default();
    context.set_late_functions(true);
    context
}

/// Runs a script as a text, and gives the text and how many functions took the code of another.
fn run(context: &mut Context, script: &str) -> (String, usize) {
    let before = COPIED.get();
    let value = context
        .eval(Source::from_bytes(script))
        .and_then(|value| value.to_string(context))
        .map_or_else(
            |error| error.to_string(),
            |value| value.to_std_string_escaped(),
        );
    (value, COPIED.get() - before)
}

/// The same in a realm of its own.
fn run_in_new_realm(context: &mut Context, script: &str) -> (String, usize) {
    let realm = context.create_realm().unwrap();
    realm.set_reader_group(NonZeroU64::MIN);
    let outer = context.enter_realm(realm);
    let result = run(context, script);
    context.enter_realm(outer);
    result
}

/// What a script gives without anything kept and without late functions.
fn alone(script: &str) -> String {
    let mut context = Context::default();
    context.set_late_functions(false);
    run(&mut context, script).0
}

/// Each function, `F`, is called in several scripts, whose places and names differ.
const FUNCTIONS: &[&str] = &[
    "function (a, b) { return [a, b, arguments.length].join(); }",
    "function (a) { let x = a; return () => { return x += 1; }; }",
    "function (a) { for (let i = 0; i < 3; i++) { if (i === a) return (() => { return i + a; })(); } return -1; }",
    "function (a) { try { throw a; } catch (e) { return ((x) => { return x + e; })(1); } finally { a = 0; } }",
    "function named(a) { return a > 0 ? named(a - 1) + 1 : typeof named; }",
    "function (a) { function inner(b) { return b ? inner(b - 1) : a; } return inner(2); }",
    "function (a) { class C { #p = a; static s = 4; get p() { return this.#p; } static { this.t = () => { return C.s; }; } } return [new C().p, C.t()].join(); }",
    "function (a) { return ((x) => { return () => { return x + a; }; })(5)(); }",
    "function (a) { switch (a) { case 1: let q = 7; return (() => { return q; })(); default: return 'd'; } }",
    "function (a) { const [p, { q }] = [a, { q: 2 }]; return ((...r) => { return r.concat(p, q).join(); })(9); }",
    "function (a) { 'use strict'; return this === undefined; }",
    "function (a) { return this === globalThis; }",
    "(a) => { return typeof this + a; }",
    "function (a) { return /x+/g.exec('axx')[0] + 12345678901234567890n + a; }",
    "function (a) { arguments[0] = 8; return a; }",
    "function (a, b = a + 1) { return a + b; }",
    "function ({ a } = { a: 3 }, ...rest) { return a + rest.length; }",
    "function (a) { return function (b, c = () => { return a; }) { return c() + b; }(1); }",
    "function (a) { var o = { m(x) { return x + a; }, get g() { return a; }, ['k' + a]: 1, *i() { yield a; } }; return o.m(1) + o.g + [...o.i()] + Object.keys(o); }",
    "function (a, b) { const o = { a, b: outer, c() { return this.b + a; } }; return Object.entries(o).join() + o.c(); }",
    "function (a) { outer = a; return outer + (typeof missing) + known; }",
    "function (a) { return `${a}-${outer}`; }",
    "function (a) { return a\n  + (() => {\n    return a;\n  })(); }",
    "function (a,\n  b) { return (() => { return a; })() + b; }",
    "function (a) { return new Error('e').message + (() => { return a.b.c; }); }",
    "function (a) { with ({ a: 4, b: 1 }) { return ((c) => { return a + b + c; })(1); } }",
    "function (a) { label: { if (a) break label; return 0; } return ((b) => { return b * a; })(3); }",
];

/// The code around `F`: how deep it is, what it is after, and what the names mean that it uses.
const PLACES: &[&str] = &[
    "var outer = 1, known = 2; var f = F; var r = f(1, 2); typeof r === 'function' ? r() + r() : r",
    "\n\n   var outer = 1, known = 2;\n var f = F; var r = f(1, 2); typeof r === 'function' ? r() + r() : r",
    "let outer = 1; const known = 2; const f = F; var r = f(1, 2); typeof r === 'function' ? r() + r() : r",
    "var r = (function () { let outer = 1; const known = 3; const f = F; const r = f(1, 2); return typeof r === 'function' ? r() + r() : r; })(); r",
    "var r = (function () { let pad = 0; var up = () => { return pad; }; let outer = 'o', known = 'k'; { let more = 1; var see = () => { return more; }; const f = F; const r = f(1, 2); return typeof r === 'function' ? r() + r() : r; } })(); r",
    "'use strict'; let outer = 1, known = 2; let f = F; var r = f(1, 2); typeof r === 'function' ? r() + r() : r",
    "'use strict'; var r = (function () { let outer = 1, known = 2; const f = F; const r = f(1, 2); return typeof r === 'function' ? r() + r() : r; })(); r",
    "'use strict'; var r = (function () { let outer = 1, known = 2; eval('var known = 9'); const f = F; const r = f(1, 2); return typeof r === 'function' ? r() + r() : r; })(); r",
    "var outer = 1, known = 2; with ({ known: 5 }) { var f = F; } var r = f(1, 2); typeof r === 'function' ? r() + r() : r",
    "var r = (function () { var outer = 1, known = 2; eval('var known = 9'); var f = F; var r = f(1, 2); return typeof r === 'function' ? r() + r() : r; })(); r",
    "var outer = 1, known = 2; var f = [0, F][1]; var g = F; var r = [f(1, 2), g(1, 2)]; r.map((r) => { return typeof r === 'function' ? r() + r() : r; }).join('|')",
];

#[test]
fn a_function_does_the_same_wherever_its_code_is_from() {
    let mut all_copies = 0;
    for function in FUNCTIONS {
        // One context for all places, so each can take what one before it made, in both directions.
        for backwards in [false, true] {
            let mut context = context();
            for round in 0..3 {
                for index in 0..PLACES.len() {
                    let index = if backwards {
                        PLACES.len() - 1 - index
                    } else {
                        index
                    };
                    let script = PLACES[index].cow_replace("F", function);
                    let (value, copies) = run_in_new_realm(&mut context, &script);
                    assert_eq!(value, alone(&script), "round {round}: {script}");
                    all_copies += copies;
                }
            }
        }
    }
    assert!(all_copies > 1000, "{all_copies}");
}

/// The first two are read twice, the third time its code is that of the first.
#[test]
fn the_code_is_taken_from_the_first_call_on() {
    let mut context = context();
    let script = "function f(a) { return a + 1; } f(1) + f(2)";
    assert_eq!(run_in_new_realm(&mut context, script), ("5".into(), 0));
    assert_eq!(run_in_new_realm(&mut context, script), ("5".into(), 1));
    let before = COMPILED.get();
    assert_eq!(
        run_in_new_realm(&mut context, &format!("let other = 1; {script}")),
        ("5".into(), 1)
    );
    // Each realm has a code block of its own: the caches in it belong to one realm.
    assert_eq!(COMPILED.get() - before, 1);
    assert_eq!(
        run(&mut context, "function f(a) { return a + 2; } f(1)"),
        ("3".into(), 0)
    );
}

/// What a name means that is taken from outside decides whether the code can be taken.
#[test]
fn a_name_that_means_something_else_is_compiled_again() {
    let f = "var f = function () { return n; };";
    for (first, second, copies) in [
        // A name of the global object, and a `let` of a script. Then a `let`, where the place differs.
        (
            format!("var n = 1; {f} f()"),
            format!("let n = 2; {f} f()"),
            0,
        ),
        (
            format!("let n = 1; {f} f()"),
            format!("let a, b, n = 2; {f} f()"),
            1,
        ),
        // A variable of a function, and one at another depth and place.
        (
            format!("(function () {{ let n = 1; {f} return f(); }})()"),
            format!(
                "(function () {{ let a = 1, n = 2; {{ let b; var g = () => {{ return a + b; }}; {f} return f(); }} }})()"
            ),
            1,
        ),
        (
            format!("(function () {{ let n = 1; {f} return f(); }})()"),
            format!("(function () {{ const n = 2; {f} return f(); }})()"),
            0,
        ),
        // The value of a `const` is in the code.
        (
            format!("(function () {{ const n = 1; {f} return f(); }})()"),
            format!("(function () {{ const n = 2; {f} return f(); }})()"),
            0,
        ),
    ] {
        let mut context = context();
        assert_eq!(run_in_new_realm(&mut context, &first).0, "1", "{first}");
        assert_eq!(
            run_in_new_realm(&mut context, &second),
            ("2".into(), copies),
            "{first} | {second}"
        );
    }
}

#[test]
fn a_text_that_is_read_in_another_way_is_compiled_again() {
    let f = "function () { return typeof this; }";
    let mut context = context();
    assert_eq!(
        run(&mut context, &format!("({f})(); var f = {f}; f()")).0,
        "object"
    );
    assert_eq!(
        run(&mut context, &format!("'use strict'; var f = {f}; f()")),
        ("undefined".into(), 0)
    );
    // `yield` is a name in the first and an operator in none: the arrow function is not in a generator.
    let g = "(x) => { return typeof await; }";
    assert_eq!(
        run(&mut context, &format!("var g = {g}; g()")).0,
        "undefined"
    );
}

/// The places in errors, the text of functions and their names are those of the function that runs.
#[test]
fn places_texts_and_names_are_those_of_the_new_place() {
    let body = indoc! {"
        function (a) {
            const inner = function (b) {
                return b.c.d; };
            return [inner, () => { null.x; }][a];
        }"};
    let show = "
        function at(f) { try { f({}); } catch (e) { return e.stack; } }
        [at(v(0)), at(v(1)), v.name, v(0).name, v.toString(), v(0).toString(), v(1).toString()].join('\\n')";
    let first = format!("var v = {body};{show}");
    for second in [
        format!("var v = {body};{show}"),
        format!("\n\n      var v = {body};{show}"),
        format!("var o = {{ other: {body} }}, v = o.other;{show}"),
        // The functions have other numbers.
        format!("var x = function () {{}}, y = () => {{}}; var v = {body};{show}"),
        format!("/* {} */ var v = [{body}][0];{show}", "-".repeat(3000)),
    ] {
        let mut context = context();
        run_in_new_realm(&mut context, &first);
        let (value, copies) = run_in_new_realm(&mut context, &second);
        assert_eq!(value, alone(&second), "{second}");
        // `at`, `v` and the two functions in it.
        assert_eq!(copies, 4, "{second}");
    }
}

/// How far a place in a line before the `{` has moved cannot be told.
#[test]
fn a_place_in_a_line_before_the_body_is_not_moved() {
    // Only a long script that is read again is known to be the same place.
    let script = format!(
        "var f = function (a = null.x,
        b = 1) {{ return a; }};
        try {{ f(); }} catch (e) {{ e.stack; }} //{}",
        "-".repeat(1024)
    );
    let mut context = context();
    run_in_new_realm(&mut context, &script);
    assert_eq!(run_in_new_realm(&mut context, &script), (alone(&script), 1));
    let moved = format!("   {script}");
    assert_eq!(run_in_new_realm(&mut context, &moved), (alone(&moved), 0));
}

/// A function in the parameters of a function that waits stays as it is, so only the same place can take it.
#[test]
fn a_tree_in_the_parameters_is_not_moved() {
    let script =
        "var f = function (a) { return function (b = () => { return a.x.y; }) { return b(); }; };
        try { f({})(); } catch (e) { e.stack; }";
    let mut context = context();
    let long = format!("{script}\n//{}", "-".repeat(1024));
    run_in_new_realm(&mut context, &long);
    let (value, copies) = run_in_new_realm(&mut context, &long);
    assert_eq!((value, copies), (alone(&long), 3));
    let moved = format!("\n   {script}");
    let (value, _) = run_in_new_realm(&mut context, &moved);
    assert_eq!(value, alone(&moved));
}

/// The same twice in one script, at two places.
#[test]
fn a_tree_in_the_parameters_stays_at_its_place_in_one_script() {
    let f = "function (a) { return function (b = () => { return a.x.y; }) { return b(); }; }";
    let script = format!(
        "function at(f) {{ try {{ f({{}})(); }} catch (e) {{ return e.stack; }} }}
        var f = {f};
          var g = {f}; at(f) + at(g)"
    );
    assert_eq!(run(&mut context(), &script).0, alone(&script));
}

/// The code of a write depends on what is written.
#[test]
fn a_write_to_a_constant_is_other_code_than_one_to_a_variable() {
    let f = "var f = function () { try { n = 'b'; } catch (e) { return e.name; } return n; };";
    let variable = format!("(function () {{ let n = 'a'; {f} return f(); }})()");
    let constant = format!("(function () {{ const n = 'a'; {f} return f(); }})()");
    let mut context = context();
    for _ in 0..2 {
        assert_eq!(run_in_new_realm(&mut context, &variable), ("b".into(), 0));
        assert_eq!(
            run_in_new_realm(&mut context, &constant),
            ("TypeError".into(), 0)
        );
    }
}

/// Each place of a tagged template is a site of its own.
#[test]
fn a_tagged_template_is_not_shared() {
    for script in [
        "function () { return ((s) => { return s; })`a`; }",
        "function (s = ((s) => { return s; })`a`) { return s; }",
    ] {
        let mut context = context();
        let script = format!(
            "var f = {script}, g = {script}; var same = f() === f() && f() !== g() && f() !== globalThis.last;
            globalThis.last = f(); same"
        );
        for _ in 0..3 {
            assert_eq!(run(&mut context, &script).0, "true", "{script}");
        }
    }
}

/// The caches of a function are those of its own realm.
#[test]
fn objects_of_another_realm_are_not_seen() {
    let mut context = context();
    let script = "function f(o) { return o.valueOf === Object.prototype.valueOf && [].map === Array.prototype.map; }
        var all = true; for (let i = 0; i < 20; i++) all = all && f({ i }); all";
    for _ in 0..3 {
        assert_eq!(run_in_new_realm(&mut context, script).0, "true");
    }
}

/// What is kept has an end in bytes, and what is used stays.
#[test]
fn code_that_nobody_takes_is_dropped() {
    let mut context = context();
    let one = "function one() { return 'one'; } one()";
    run(&mut context, one);
    assert_eq!(run(&mut context, one).1, 1);
    let limit = 64 << 10;
    kept_bytes::set_limit(limit);
    let (mut most, mut before) = (0, 0);
    for n in 0..100 {
        let filler = "-".repeat(2000);
        let script = format!("function f{n}() {{ return '{filler}'.length + {n}; }} f{n}()");
        assert_eq!(run(&mut context, &script), ((2000 + n).to_string(), 0));
        assert_eq!(run(&mut context, &script), ((2000 + n).to_string(), 1));
        // As much as is left free.
        assert!(kept_bytes::get() <= limit / 2, "{n}");
        most = most.max(context.read_before.kept_codes());
        if n % 2 == 0 {
            assert_eq!(run(&mut context, one), ("one".into(), 1), "{n}");
        }
        // One goes for one that comes, and now and then one more for the notes: the rest is not dropped with it.
        assert!(context.read_before.kept_codes() + 1 >= before, "{n}");
        before = context.read_before.kept_codes();
    }
    assert!((4..=20).contains(&most), "{most}");
    let first = format!(
        "function f0() {{ return '{}'.length + 0; }} f0()",
        "-".repeat(2000)
    );
    // Its page is there, but the function is not: another one has its name.
    run(&mut context, "f0 = 0");
    boa_gc::force_collect();
    context.tidy_read_scripts();
    assert_eq!(run(&mut context, &first), ("2000".into(), 0));
}

/// The first reading keeps nothing: what it made is found for as long as its page is there, and else made again.
#[test]
fn a_text_that_is_read_once_is_only_noted() {
    let script = format!(
        "var f = function () {{ return () => {{ return 'f'; }}; }}; f()() //{}",
        "-".repeat(100 << 10)
    );
    for page_is_there in [true, false] {
        let mut context = context();
        let copies = |context: &mut Context| run_in_new_realm(context, &script).1;
        let state = |context: &Context| {
            let kept = &context.read_before;
            (
                kept.kept_codes(),
                kept.scripts(),
                kept.noted_codes(),
                kept.noted_scripts(),
            )
        };
        assert_eq!(copies(&mut context), 0);
        assert_eq!(state(&context), (0, 0, 2, 1));
        if !page_is_there {
            boa_gc::force_collect();
            context.tidy_read_scripts();
        }
        // Neither the text nor the code counts, and nothing holds them.
        assert!(kept_bytes::get() <= 3 * 128, "{}", kept_bytes::get());
        assert_eq!(context.read_before.sources(), 0);

        // The code of the first page is taken without compiling again.
        assert_eq!(copies(&mut context), if page_is_there { 2 } else { 0 });
        assert_eq!(state(&context), (2, 1, 2, 1));
        boa_gc::force_collect();
        context.tidy_read_scripts();
        assert!(kept_bytes::get() > 200 << 10);
        assert_eq!(copies(&mut context), 2);
        assert_eq!(state(&context), (2, 1, 2, 1));
    }
}

/// What was compiled in the page that is there still is that of the function, whatever ran since.
#[test]
fn code_that_ran_can_be_taken() {
    let script = "var n = 0; function f(o) { const g = (x) => { return x.a + o.a; }; n += g({ a: 1 }) + g({ b: 1, a: 2 }); return [n, { p: o, q: 1 }.q].join(); }
        for (let i = 0; i < 20; i++) f({ a: i }); f({ a: 1 })";
    let mut context = context();
    let wanted = alone(script);
    assert_eq!(run_in_new_realm(&mut context, script), (wanted.clone(), 0));
    for _ in 0..2 {
        assert_eq!(run_in_new_realm(&mut context, script), (wanted.clone(), 2));
    }
}

/// What had to go for others is not compiled again while the page is there that has it.
#[test]
fn what_was_dropped_is_taken_from_its_page() {
    let mut context = context();
    let script = |n: usize| {
        let filler = "-".repeat(4000);
        format!("var f{n} = function () {{ return '{filler}'.length + {n}; }}; f{n}()")
    };
    let page = realm(&mut context, Some(1));
    let outer = context.enter_realm(page.clone());
    for n in 0..40 {
        assert_eq!(run(&mut context, &script(n)).1, 0, "{n}");
    }
    context.enter_realm(outer);
    // Room for a few of them. The one that is needed next is always one that went.
    kept_bytes::set_limit(100 << 10);
    for _ in 0..3 {
        for n in 0..40 {
            assert_eq!(run_in_new_realm(&mut context, &script(n)).1, 1, "{n}");
            assert!(context.read_before.kept_codes() < 20, "{n}");
        }
    }
    drop(page);
}

/// Pages that read more functions than there is room for, always in the same order, find those that are kept. When
/// other pages come, theirs take the places.
#[test]
fn a_circle_that_is_too_large_is_kept_in_part() {
    const ALL: usize = 60;
    let filler = "-".repeat(4000);
    let script = |kind: &str, n: usize| {
        format!("var f = function () {{ return '{filler}{kind}'.length + {n}; }}; f()")
    };
    let round = |context: &mut Context, kind: &str| -> usize {
        (0..ALL)
            .map(|n| {
                let copies = run_in_new_realm(context, &script(kind, n)).1;
                // The page leaves.
                boa_gc::force_collect();
                context.tidy_read_scripts();
                copies
            })
            .sum()
    };
    // Room for about half of them, and for a tenth: then many more are turned away than are kept.
    for part in [2, 10] {
        let mut context = context();
        kept_bytes::set_limit(32 << 20);
        assert_eq!(round(&mut context, "a"), 0);
        kept_bytes::set_limit(2 * ALL * (14 << 10) / part);
        assert_eq!(round(&mut context, "a"), 0);
        let kept = context.read_before.kept_codes();
        assert!((3..ALL * 3 / 4).contains(&kept), "{part}: {kept}");
        for _ in 0..4 {
            let copies = round(&mut context, "a");
            assert!(copies + 1 >= kept, "{part}: {copies} of {kept}");
        }
        round(&mut context, "b");
        round(&mut context, "b");
        let copies = round(&mut context, "b");
        assert!(copies + 2 >= kept, "{part}: {copies} of {kept}");
    }
}

/// A script that is read again and again stays, also if none of its functions is ever called.
#[test]
fn a_script_that_is_used_stays() {
    let mut context = context();
    let filler = "-".repeat(4000);
    let script = |n: usize| format!("function f{n}() {{ return {n}; }} //{filler}");
    let used = script(1000);
    for _ in 0..2 {
        run_in_new_realm(&mut context, &used);
    }
    assert!(context.read_before.holds(&used));
    // Room for a few of them.
    kept_bytes::set_limit(100 << 10);
    for n in 0..40 {
        run_in_new_realm(&mut context, &used);
        for _ in 0..2 {
            run_in_new_realm(&mut context, &script(n));
        }
        assert!(context.read_before.holds(&script(n)), "{n}");
        assert!(context.read_before.holds(&used), "{n}");
    }
    assert_eq!(context.read_before.kept_codes(), 0);
    assert!((3..12).contains(&context.read_before.scripts()));
}

/// However much is read only once, the notes of it do not push out what is kept.
#[test]
fn notes_leave_what_is_kept() {
    const ALL: usize = 1000;
    let mut context = context();
    let one = "function one() { return 'one'; } one()";
    for copies in [0, 1] {
        assert_eq!(run(&mut context, one), ("one".into(), copies));
    }
    // Room for about 250 notes.
    kept_bytes::set_limit(64 << 10);
    for n in 0..ALL {
        run(&mut context, &format!("function f() {{ return {n}; }} f()"));
        assert_eq!(context.read_before.kept_codes(), 1, "{n}");
    }
    assert!(context.read_before.noted_codes() < ALL / 2);
}

/// A short function of a long script needs room for the whole text. If there is none, it does not push out what
/// was used since.
#[test]
fn a_function_asks_for_the_room_of_its_text() {
    let script = |name: &str, length: usize| {
        let padding = "-".repeat(length);
        format!("var f = function () {{ return '{name}'; }}; f(); /*{padding}*/")
    };
    let (one, two) = (script("one", 0), script("two", 8 << 10));
    let long = script("long", 20 << 10);
    for page_is_there in [true, false] {
        let mut context = context();
        kept_bytes::set_limit(100 << 10);
        for script in [&one, &one, &two, &two, &long, &one, &two] {
            run_in_new_realm(&mut context, script);
        }
        assert_eq!(context.read_before.kept_codes(), 2);
        if !page_is_there {
            boa_gc::force_collect();
            context.tidy_read_scripts();
        }
        run_in_new_realm(&mut context, &long);
        assert_eq!(context.read_before.kept_codes(), 2, "{page_is_there}");
        assert!(context.read_before.holds(&one) && context.read_before.holds(&two));
        assert!(!context.read_before.holds(&long));
    }
}

/// All who read a text hold it once, also if what they keep of it was compiled in different pages.
#[test]
fn a_text_is_held_once() {
    let script = format!(
        "var f = function () {{ return 'f'; }}, g = function () {{ return 'g'; }}; f(); if (globalThis.more) g(); //{}",
        "-".repeat(50 << 10)
    );
    let mut context = context();
    for (page, copies) in [(1, 0), (2, 1), (3, 2), (4, 2)] {
        let realm = realm(&mut context, Some(1));
        let outer = context.enter_realm(realm);
        if page > 1 {
            run(&mut context, "globalThis.more = true");
        }
        assert_eq!(run(&mut context, &script).1, copies, "{page}");
        context.enter_realm(outer);
    }
    assert_eq!(context.read_before.kept_codes(), 2);
    assert_eq!(context.read_before.sources(), 1);
    boa_gc::force_collect();
    context.tidy_read_scripts();
    assert!((100 << 10..150 << 10).contains(&kept_bytes::get()));
}

/// A script that ran since can have added a name that the code takes from outside. What counts is what the
/// compiler knew.
#[test]
fn what_a_name_meant_is_noted_when_it_is_compiled() {
    let f = "var f = function () { return typeof late; }; f()";
    let mut context = context();
    let realm = realm(&mut context, Some(1));
    let outer = context.enter_realm(realm);
    assert_eq!(run(&mut context, f), ("undefined".into(), 0));
    assert_eq!(run(&mut context, "let late = 1; late").0, "1");
    assert_eq!(run(&mut context, f), ("number".into(), 0));
    context.enter_realm(outer);
}

/// A context that filled the room, and does nothing more, leaves enough for the next ones.
#[test]
fn every_context_finds_room() {
    let limit = 1 << 20;
    kept_bytes::set_limit(limit);
    let filler = "-".repeat(4000);
    let script = |context: usize, n: usize| {
        format!("function f() {{ return '{filler}'.length + {context} * 1000 + {n}; }} f()")
    };
    let mut contexts: Vec<Context> = Vec::new();
    for number in 0..3 {
        let mut context = context();
        for n in 0..200 {
            let script = script(number, n);
            assert_eq!(run(&mut context, &script).1, 0, "{number} {n}");
            assert_eq!(run(&mut context, &script).1, 1, "{number} {n}");
        }
        assert!(kept_bytes::get() <= limit, "{number}");
        contexts.push(context);
    }
    // The first two have not run since. When they do, they make room for the others.
    let kept = |contexts: &[Context]| -> Vec<usize> {
        contexts
            .iter()
            .map(|context| context.read_before.kept_codes())
            .collect()
    };
    let idle = kept(&contexts);
    assert!(
        idle[0] > idle[1] && idle[1] > idle[2] && idle[2] > 1,
        "{idle:?}"
    );
    for n in 0..200 {
        for (number, context) in contexts.iter_mut().enumerate() {
            let script = script(number, 1000 + n);
            assert_eq!(run(context, &script).1, 0, "{number} {n}");
            assert_eq!(run(context, &script).1, 1, "{number} {n}");
        }
        assert!(kept_bytes::get() <= limit, "{n}");
    }
    let busy = kept(&contexts);
    let (least, most) = (busy.iter().min().unwrap(), busy.iter().max().unwrap());
    assert!(most - least <= 3, "{busy:?}");
    drop(contexts);
    assert_eq!(kept_bytes::get(), 0);
}

/// A kept function holds the whole text of its script, however short it is itself. The text counts
/// when its page is gone.
#[test]
fn long_scripts_with_a_short_function_are_dropped() {
    let mut context = context();
    let padding = "-".repeat(8 << 10);
    let limit = 110 << 10;
    kept_bytes::set_limit(limit);
    let one = "function one() { return 'one'; } one()";
    run(&mut context, one);
    let mut stayed = 0;
    for n in 0..50 {
        let script = format!("var f = function () {{ return {n}; }}; f(); /*{padding}*/");
        for copies in [0, 1] {
            assert_eq!(
                run_in_new_realm(&mut context, &script),
                (n.to_string(), copies)
            );
        }
        boa_gc::force_collect();
        context.tidy_read_scripts();
        assert!(kept_bytes::get() >= 2 * padding.len(), "{n}");
        assert!(kept_bytes::get() <= limit / 2, "{n}");
        assert!(context.read_before.sources() <= 1 + limit / (2 * padding.len()));
        // What is used stays.
        assert_eq!(run(&mut context, one), ("one".into(), 1), "{n}");
        let (result, copies) = run_in_new_realm(&mut context, &script);
        assert_eq!(result, n.to_string());
        stayed += copies;
    }
    // Each was wanted twice since the oldest one was used, so it gets its place.
    assert!((45..=50).contains(&stayed), "{stayed}");
    // One that is too long by itself is not kept, and takes no room from the others.
    context.tidy_read_scripts();
    let before = context.read_before.kept_codes();
    let script = format!(
        "var f = function () {{ return 'long'; }}; f(); /*{}*/",
        "-".repeat(limit / 2)
    );
    for _ in 0..3 {
        run(&mut context, &script);
    }
    assert_eq!(context.read_before.kept_codes(), before);
}

/// The functions of one script hold one text.
#[test]
fn a_long_script_counts_once_for_all_its_functions() {
    let mut context = context();
    let calls = (0..20)
        .map(|n| format!("var f = function () {{ return {n}; }}; all += f();"))
        .collect::<Vec<_>>()
        .concat();
    let script = format!("var all = 0; {calls} all /*{}*/", "-".repeat(200 << 10));
    assert_eq!(run_in_new_realm(&mut context, &script), ("190".into(), 0));
    assert_eq!(context.read_before.kept_codes(), 0);
    assert_eq!(run_in_new_realm(&mut context, &script), ("190".into(), 20));
    assert_eq!(context.read_before.kept_codes(), 20);
    boa_gc::force_collect();
    context.tidy_read_scripts();
    let bytes = kept_bytes::get();
    assert!((400 << 10..900 << 10).contains(&bytes), "{bytes}");
    assert_eq!(run_in_new_realm(&mut context, &script), ("190".into(), 20));
}

/// A function that takes the place of another gives back the room of the other and of its script.
#[test]
fn the_room_of_a_replaced_function_is_free_again() {
    let mut context = context();
    // Too short to be kept as a script, so only the function is.
    let (padding, inner) = ("-".repeat(300), "-".repeat(500));
    let mut bytes = Vec::new();
    for n in 0..20 {
        // `n` is a constant every second time, so none can take the code of the one before.
        let kind = ["let", "const"][n % 2];
        let n = n + 10;
        let script = format!(
            "{{ {kind} n = {n}; let f = function () {{ return n; /*{inner}*/ }}; f(); }} /*{padding}*/"
        );
        assert_eq!(run_in_new_realm(&mut context, &script), (n.to_string(), 0));
        // The first is only noted.
        assert_eq!(context.read_before.kept_codes(), usize::from(n > 10), "{n}");
        boa_gc::force_collect();
        context.tidy_read_scripts();
        bytes.push((n % 2, kept_bytes::get()));
    }
    for at in 3..bytes.len() {
        assert_eq!(bytes[at], bytes[1 + (at - 1) % 2]);
    }
}

/// Nothing is counted any more when all is dropped, in whatever order things go.
#[test]
fn what_is_dropped_is_not_counted() {
    let script = "var f = function (a = () => { return 1; }) { let b = a(); return () => { return b; }; }; f()()";
    // The page goes first, or what is kept.
    for page_first in [true, false] {
        let mut context = context();
        assert_eq!(kept_bytes::get(), 0);
        assert_eq!(run_in_new_realm(&mut context, script).0, "1");
        assert!(kept_bytes::get() > 0);
        assert_eq!(context.read_before.kept_codes(), 0);
        assert_eq!(run_in_new_realm(&mut context, script).0, "1");
        assert!(context.read_before.kept_codes() > 0);
        if page_first {
            boa_gc::force_collect();
        }
        context.forget_read_scripts();
        assert_eq!(kept_bytes::get(), 0);
        assert_eq!(context.read_before.kept_codes(), 0);
        assert_eq!(context.read_before.noted_codes(), 0);
        assert_eq!(context.read_before.sources(), 0);
        boa_gc::force_collect();
        assert_eq!(kept_bytes::get(), 0);
        assert_eq!(run_in_new_realm(&mut context, script).0, "1");
        drop(context);
        assert_eq!(kept_bytes::get(), 0);
        boa_gc::force_collect();
        assert_eq!(kept_bytes::get(), 0);
    }
}

/// The host can empty every context, also one that does nothing until later.
#[test]
fn what_was_read_is_forgotten() {
    let script = format!(
        "function f() {{ return 'f'; }} f() //{}",
        "-".repeat(1 << 10)
    );
    for how in 0..3 {
        let mut context = context();
        run(&mut context, &script);
        assert_eq!(run(&mut context, &script), ("f".into(), 1));
        assert_eq!(context.read_before.scripts(), 1);
        match how {
            0 => context.forget_read_scripts(),
            1 => {
                forget_read_scripts();
                context.run_jobs().unwrap();
            }
            // Nobody comes by: it is not taken all the same.
            _ => forget_read_scripts(),
        }
        if how < 2 {
            assert_eq!(context.read_before.scripts(), 0);
            assert_eq!(context.read_before.kept_codes(), 0);
        }
        assert_eq!(run(&mut context, &script), ("f".into(), 0), "{how}");
        assert_eq!(run(&mut context, &script), ("f".into(), 1), "{how}");
    }
}

/// A realm with this number, or without one.
fn realm(context: &mut Context, group: Option<u64>) -> Realm {
    let realm = context.create_realm().unwrap();
    if let Some(group) = group {
        realm.set_reader_group(NonZeroU64::new(group).unwrap());
    }
    realm
}

/// How many functions are known, kept or not.
fn known_codes(context: &Context) -> usize {
    context.read_before.noted_codes()
}

/// How many scripts are known, kept or not.
fn known_scripts(context: &Context) -> usize {
    context.read_before.noted_scripts()
}

/// Realms that the host did not put together learn nothing of each other.
#[test]
fn only_realms_of_one_group_share() {
    let script = format!(
        "function f() {{ return 'f'; }} f() //{}",
        "-".repeat(1 << 10)
    );
    let mut context = context();
    let mut kept = 0;
    for (group, is_there) in [
        (Some(1), false),
        (Some(1), true),
        (Some(2), false),
        (None, false),
        (None, false),
        (Some(2), true),
        (Some(1), true),
    ] {
        let realm = realm(&mut context, group);
        let outer = context.enter_realm(realm);
        let copied = usize::from(is_there);
        assert_eq!(
            run(&mut context, &script),
            ("f".into(), copied),
            "{group:?}"
        );
        kept += usize::from(!is_there);
        assert_eq!(known_scripts(&context), kept, "{group:?}");
        assert_eq!(known_codes(&context), kept, "{group:?}");
        // It finds its own.
        assert_eq!(run(&mut context, &script), ("f".into(), 1), "{group:?}");
        context.enter_realm(outer);
    }
}

/// The same for a script and a module that are read for another realm than the one that reads them.
#[test]
fn a_text_is_of_the_group_of_the_realm_that_it_is_read_for() {
    let source = format!("let a = 1; //{}", "-".repeat(1 << 10));
    let mut context = context();
    // How many are kept after the script, and after the module.
    for (group, script, module) in [
        (Some(1), 1, 2),
        (Some(1), 2, 2),
        (Some(2), 3, 4),
        (None, 5, 6),
        (None, 7, 8),
        (Some(2), 8, 8),
    ] {
        let realm = realm(&mut context, group);
        let text = Source::from_bytes(&source);
        Script::parse(text, Some(realm.clone()), &mut context).unwrap();
        assert_eq!(known_scripts(&context), script, "{group:?}");
        let text = Source::from_bytes(&source);
        Module::parse(text, Some(realm), &mut context).unwrap();
        assert_eq!(known_scripts(&context), module, "{group:?}");
    }
}

/// The group is that of the script and of the function, and not of who reads or calls it.
#[test]
fn the_group_is_that_of_the_realm_of_the_code() {
    let mut context = context();
    let script = format!("function f() {{ return 'f'; }} //{}", "-".repeat(1 << 10));
    let (ours, theirs) = (realm(&mut context, Some(1)), realm(&mut context, Some(2)));
    let outer = context.enter_realm(ours.clone());
    Script::parse(
        Source::from_bytes(&script),
        Some(theirs.clone()),
        &mut context,
    )
    .unwrap()
    .evaluate(&mut context)
    .unwrap();
    let f = theirs
        .global_object()
        .get(js_string!("f"), &mut context)
        .unwrap();
    let call = |f: &JsObject, context: &mut Context| {
        let before = COPIED.get();
        f.call(&JsValue::undefined(), &[], context).unwrap();
        COPIED.get() - before
    };
    assert_eq!(call(&f.as_object().unwrap(), &mut context), 0);
    assert_eq!(known_scripts(&context), 1);
    assert_eq!(known_codes(&context), 1);

    // The realm that called has nothing of it, and the other one has.
    let more = format!("{script}\nf()");
    assert_eq!(run(&mut context, &more), ("f".into(), 0));
    context.enter_realm(theirs);
    assert_eq!(run(&mut context, &more), ("f".into(), 1));
    context.enter_realm(outer);
}

/// A function that failed to compile, or whose options differ, takes nothing.
#[test]
fn other_options_of_the_optimizer_are_other_code() {
    use crate::optimizer::OptimizerOptions;
    let mut context = context();
    let script = "function f() { return 1 + 2; } f()";
    run(&mut context, script);
    context.set_optimizer_options(OptimizerOptions::empty());
    assert_eq!(run(&mut context, script), ("3".into(), 0));
    assert_eq!(run(&mut context, script), ("3".into(), 1));
    let value: JsValue = context.eval(Source::from_bytes(script)).unwrap();
    assert_eq!(value.as_i32(), Some(3));
}
