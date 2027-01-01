//! The finished top level of a script or module that is read again: `whole-scripts`.
//!
//! These tests run with debug assertions, so each copy is also held against what the compiler makes.

use crate::{
    Context, JsValue, Module, Source, builtins::promise::PromiseState, bytecompiler::TAKEN,
    js_string, module::MapModuleLoader, object::builtins::JsPromise, optimizer::OptimizerOptions,
    read_before::kept_bytes, realm::Realm, script::Script,
};
use std::{num::NonZeroU64, path::Path, rc::Rc};

fn context(keeps_once: bool) -> Context {
    let mut context = Context::builder()
        .module_loader(Rc::new(MapModuleLoader::default()))
        .build()
        .unwrap();
    context.set_late_functions(true);
    context.set_keep_what_is_read_once(keeps_once);
    context
}

/// Long enough to be kept, and with a function that is there as long as the page: the code of a script goes when
/// nothing of the script is left.
fn long(script: &str) -> String {
    let filler = "-".repeat(1 << 10);
    format!("{script}\nvar page = globalThis.page = () => {{}};//{filler}")
}

fn new_realm(context: &mut Context) -> Realm {
    let realm = context.create_realm().unwrap();
    realm.set_reader_group(NonZeroU64::MIN);
    realm
}

/// Runs a script in the realm as a text, and gives the text and whether it took the code of an earlier reading.
fn run(context: &mut Context, realm: &Realm, script: &str) -> (String, bool) {
    let outer = context.enter_realm(realm.clone());
    let before = TAKEN.get();
    let value = context
        .eval(Source::from_bytes(script))
        .and_then(|value| value.to_string(context))
        .map_or_else(
            |error| error.to_string(),
            |value| value.to_std_string_escaped(),
        );
    context.enter_realm(outer);
    (value, TAKEN.get() > before)
}

/// The same in a realm of its own.
fn visit(context: &mut Context, script: &str) -> (String, bool) {
    let realm = new_realm(context);
    let result = run(context, &realm, script);
    context.keep_code_of(&realm);
    result
}

const SCRIPTS: &[&str] = &[
    "var a = 1; let b = 2; const c = 3; class D { static e = 4; } [a, b, c, D.e].join()",
    "function f(x) { return x + g; } var g = 2; f(1) + f(2)",
    "(function () { var n = 0; function up() { return ++n; } up(); return up(); })()",
    "var o = { m(x) { return x + 1; }, get p() { return 5; }, q: (a = 1) => { return a; } }; [o.m(1), o.p, o.q()].join()",
    "let all = []; for (let i = 0; i < 3; i++) { all.push(() => { return i; }); } all.map((f) => { return f(); }).join()",
    "{ function inBlock() { return 'b'; } } typeof inBlock + inBlock()",
    "{ function twice() { return 1; } } { function twice() { return 2; } } var plain = twice(); plain",
    "'use strict'; { function own() { return 1; } } typeof own",
    "with ({ w: 1 }) { var seen = w; var f = () => { return w; }; } seen + f()",
    "try { missing; } catch ({ name }) { var caught = name; } caught + typeof missing",
    "label: { switch (3) { case 3: let q = 7; var h = () => { return q; }; break label; } } h()",
    "var r = /a+/g.exec('xaa')[0] + 12345678901234567890n; `${r}!`",
    "class A { #p = 1; get p() { return this.#p; } static { this.s = new A().p; } } class B extends A { constructor() { super(); } } new B().p + A.s",
    "const { x, y: [z] } = { x: 1, y: [2] }; var s = 0; for (const v of [x, z]) { s += v; } s",
    "const LIMIT = 10; var sum = 0; for (let i = 0; i < LIMIT; i++) { sum += i; } sum",
    "var gen = (function* () { yield 1; yield* [2, 3]; })(); [...gen].join()",
    "new Error('e', { cause: 1 }).message + (() => { try { null.x; } catch (e) { return e.constructor === TypeError; } })()",
];

#[test]
fn a_script_does_the_same_when_it_takes_its_code() {
    for script in SCRIPTS {
        let script = long(script);
        let wanted = {
            let mut context = Context::default();
            context.set_late_functions(false);
            let realm = new_realm(&mut context);
            run(&mut context, &realm, &script).0
        };
        // Kept when the first page leaves, or at the second reading.
        for keeps_once in [true, false] {
            let mut context = context(keeps_once);
            for round in 0..4 {
                let (value, taken) = visit(&mut context, &script);
                assert_eq!(value, wanted, "{script}");
                assert_eq!(taken, round > usize::from(!keeps_once), "{round}: {script}");
                boa_gc::force_collect();
            }
        }
    }
}

/// Errors have the address of the script that runs, and the place in its text.
#[test]
fn a_script_has_a_path_and_places_of_its_own() {
    let mut context = context(true);
    let script = long("var a = 1;\n  function f() {\n return new Error('x').stack; }\n f()");
    for name in ["one.js", "two.js"] {
        let realm = new_realm(&mut context);
        let source = Source::from_bytes(&script).with_path(Path::new(name));
        let script = Script::parse(source, Some(realm), &mut context).unwrap();
        assert_eq!(script.path(), Some(Path::new(name)));
        let code = script.codeblock(&mut context).unwrap();
        assert!(format!("{:?}", code.path()).contains(name));
    }
    assert_eq!(TAKEN.get(), 1);
}

/// What the realm has when the script runs decides, and not what it had when the code was made.
#[test]
fn what_a_name_means_now_decides() {
    // `known` is read, written, and declared in a block.
    for script in [
        "var r; try { known = 5; r = 'set'; } catch (e) { r = e.name; } r + typeof known",
        "{ function known() {} } typeof known",
        "var s = 0; for (let i = 0; i < 2; i++) { if (i < known) s++; } s",
    ] {
        let script = long(script);
        let before = [
            "0",
            "let known = 1;",
            "const known = 1;",
            "var known = 1;",
            "Object.defineProperty(globalThis, 'known', { value: 1, configurable: false, writable: false });",
        ];
        let mut context = context(true);
        for _ in 0..2 {
            for before in before {
                let realm = new_realm(&mut context);
                run(&mut context, &realm, before);
                let (value, _) = run(&mut context, &realm, &script);
                let mut alone = Context::default();
                alone.set_late_functions(false);
                let realm = new_realm(&mut alone);
                run(&mut alone, &realm, before);
                assert_eq!(
                    value,
                    run(&mut alone, &realm, &script).0,
                    "{before} {script}"
                );
            }
        }
    }
}

/// A script can be read, then another declares a name, and then the first one runs.
#[test]
fn a_name_that_comes_between_reading_and_running_counts() {
    let text = long("typeof late === 'undefined' ? 'none' : late + 1");
    let mut context = context(true);
    assert_eq!(visit(&mut context, &text), ("none".into(), false));
    assert_eq!(visit(&mut context, &text), ("none".into(), true));
    let realm = new_realm(&mut context);
    let outer = context.enter_realm(realm.clone());
    let script = Script::parse(Source::from_bytes(&text), None, &mut context).unwrap();
    context
        .eval(Source::from_bytes("const late = 1; late"))
        .unwrap();
    let before = TAKEN.get();
    assert_eq!(script.evaluate(&mut context).unwrap(), JsValue::from(2));
    assert_eq!(TAKEN.get(), before);
    context.enter_realm(outer);
}

/// The names of a script are in the global scope from its reading on, as if it had been parsed.
#[test]
fn the_names_of_a_script_that_was_not_parsed_are_declared() {
    let text = long("let one = 1; const two = 2; class Three {} one + two");
    let mut context = context(true);
    assert_eq!(visit(&mut context, &text), ("3".into(), false));
    let realm = new_realm(&mut context);
    let script =
        Script::parse(Source::from_bytes(&text), Some(realm.clone()), &mut context).unwrap();
    for (name, mutable) in [("one", true), ("two", false), ("Three", true)] {
        assert_eq!(
            realm.scope().is_binding_mutable(&name.into()),
            Some(mutable)
        );
        assert!(!realm.scope().has_lex_binding(&name.into()));
    }
    let outer = context.enter_realm(realm.clone());
    assert_eq!(script.evaluate(&mut context).unwrap(), JsValue::from(3));
    assert!(realm.scope().has_lex_binding(&"two".into()));
    // A second time it is refused, taken or not.
    let again = Script::parse(Source::from_bytes(&text), None, &mut context).unwrap();
    let error = again.evaluate(&mut context).unwrap_err();
    assert!(
        error.to_string().contains("redeclaration of one"),
        "{error}"
    );
    context.enter_realm(outer);
}

/// These are compiled each time.
#[test]
fn some_texts_are_not_kept() {
    for script in [
        "var t = ((s) => { return s; })`a`; t === globalThis.last ? 'same' : t[0]",
        "eval('var made = 1'); made",
        "(function () { var x = 3; return eval('x'); })()",
    ] {
        let script = long(script);
        let mut context = context(true);
        let wanted = visit(&mut context, &script).0;
        for _ in 0..3 {
            assert_eq!(
                visit(&mut context, &script),
                (wanted.clone(), false),
                "{script}"
            );
        }
        assert_eq!(context.read_before.wholes(), 0);
    }
    // In a function that waits neither matters: it is compiled by itself.
    let script = long("var f = function (s) { return ((t) => { return t[0]; })`b` + s; }; f(1)");
    let mut context = context(true);
    assert_eq!(visit(&mut context, &script), ("b1".into(), false));
    assert_eq!(visit(&mut context, &script), ("b1".into(), true));
}

#[test]
fn strict_scripts_other_options_and_other_groups_take_nothing() {
    let script = long("var a = 1 + 2; a");
    let mut context = context(true);
    assert!(!visit(&mut context, &script).1);
    assert!(visit(&mut context, &script).1);

    context.strict(true);
    assert!(!visit(&mut context, &script).1);
    assert!(visit(&mut context, &script).1);
    context.strict(false);

    context.set_optimizer_options(OptimizerOptions::empty());
    assert!(!visit(&mut context, &script).1);
    assert!(visit(&mut context, &script).1);
    context.set_optimizer_options(OptimizerOptions::OPTIMIZE_ALL);
    assert!(!visit(&mut context, &script).1);

    for _ in 0..2 {
        let realm = context.create_realm().unwrap();
        assert!(!run(&mut context, &realm, &script).1);
    }
    let realm = context.create_realm().unwrap();
    realm.set_reader_group(NonZeroU64::new(2).unwrap());
    assert!(!run(&mut context, &realm, &script).1);
    assert!(visit(&mut context, &script).1);
    context.forget_read_scripts();
    assert!(!visit(&mut context, &script).1);
}

/// What is kept lets the realm go that it was made in.
#[test]
fn nothing_of_the_first_realm_is_held() {
    let script = long(
        "let a = 1; var f = () => { return a; }; { let b = 2; var g = () => { return b; }; } f() + g()",
    );
    let mut context = context(true);
    let realm = new_realm(&mut context);
    let global = boa_gc::WeakGc::new(realm.global_object().clone().inner());
    run(&mut context, &realm, &script);
    assert_eq!(context.read_before.wholes(), 0);
    context.keep_code_of(&realm);
    assert_eq!(context.read_before.wholes(), 1);
    drop(realm);
    for _ in 0..3 {
        boa_gc::force_collect();
    }
    assert!(!global.is_upgradable());
    assert_eq!(visit(&mut context, &script), ("3".into(), true));
}

/// Loads, links and runs a module in a new realm. Gives whether it took code and the text of `globalThis.out`.
fn run_module(context: &mut Context, loader: &Rc<MapModuleLoader>, text: &str) -> (String, bool) {
    let realm = new_realm(context);
    let outer = context.enter_realm(realm.clone());
    let before = TAKEN.get();
    let other = Module::parse(
        Source::from_bytes("export let n = 1; export function up() { n++; } export default 'd';"),
        None,
        context,
    )
    .unwrap();
    loader.clear();
    loader.insert("other", other);
    let module = Module::parse(Source::from_bytes(text), None, context).unwrap();
    let promise: JsPromise = module.load_link_evaluate(context);
    context.run_jobs().unwrap();
    let state = match promise.state() {
        PromiseState::Fulfilled(_) => String::new(),
        PromiseState::Rejected(error) => error.display().to_string(),
        PromiseState::Pending => "pending".into(),
    };
    let out = context
        .global_object()
        .get(js_string!("out"), context)
        .unwrap()
        .to_string(context)
        .unwrap()
        .to_std_string_escaped();
    context.keep_code_of(&realm);
    context.enter_realm(outer);
    (out + &state, TAKEN.get() > before)
}

#[test]
fn a_module_does_the_same_when_it_takes_its_code() {
    for (module, wanted) in [
        (
            "import d, { n, up } from 'other'; import * as all from 'other';
            export var v = 1; export let l = f(); const c = 3; export { c as see }; export class K {}
            export function f() { return n; } export * from 'other'; export { n as again } from 'other';
            up(); globalThis.out = [d, n, all.n, v, l, c, f(), typeof K].join();",
            "d,2,2,1,1,3,2,function",
        ),
        (
            "var a = await Promise.resolve(4); async function g() { return a; } globalThis.out = a + await g();",
            "8",
        ),
        (
            "export default function () { return typeof missing; } for (let i = 0; i < 2; i++) { globalThis.out = (() => { return i; })(); }",
            "1",
        ),
        ("import { nothing } from 'other';", "undefinedSyntaxError"),
    ] {
        let text = long(module);
        for keeps_once in [true, false] {
            let loader = Rc::new(MapModuleLoader::default());
            let mut context = Context::builder()
                .module_loader(loader.clone())
                .build()
                .unwrap();
            context.set_late_functions(true);
            context.set_keep_what_is_read_once(keeps_once);
            for round in 0..4 {
                let (out, taken) = run_module(&mut context, &loader, &text);
                assert!(out.starts_with(wanted), "{round} {out}: {module}");
                // One that cannot be linked is never compiled.
                let can_be_taken = !wanted.contains("Error");
                assert_eq!(
                    taken,
                    can_be_taken && round > usize::from(!keeps_once),
                    "{round}: {module}"
                );
                boa_gc::force_collect();
            }
        }
    }
}

/// An arrow function in an arrow function marks the scope of the outer one when it is compiled, and that is after the
/// outer one was. The copy of the outer one is right all the same.
#[test]
fn arrows_in_arrows_with_this_are_taken() {
    use crate::bytecompiler::COPIED;
    let nest = "const nest = () => { return () => { return typeof this; }; };";
    let script = long(&format!("{nest} nest()()"));
    let module = long(&format!("{nest} globalThis.out = nest()();"));
    // The first page is there, or it is gone.
    for leaves in [false, true] {
        // The functions have one text in both. So each has a context of its own, or neither finds its own again.
        for is_module in [false, true] {
            let loader = Rc::new(MapModuleLoader::default());
            let mut context = Context::builder()
                .module_loader(loader.clone())
                .build()
                .unwrap();
            context.set_late_functions(true);
            context.set_keep_what_is_read_once(true);
            for round in 0..4 {
                let copied = COPIED.get();
                let (value, taken) = if is_module {
                    run_module(&mut context, &loader, &module)
                } else {
                    visit(&mut context, &script)
                };
                assert_eq!(value, if is_module { "undefined" } else { "object" });
                assert_eq!(taken, round > 0, "{round}");
                assert_eq!(COPIED.get() - copied, if round > 0 { 2 } else { 0 });
                if leaves {
                    boa_gc::force_collect();
                }
            }
        }
    }
}

/// A module is compiled when it is linked. The scopes of all that was read since its parse are not its own, or each
/// page would use up more unique IDs than the one before.
#[test]
fn a_copy_takes_no_more_ids_than_its_text_needs() {
    // The compiler makes scopes of its own for a class.
    let text = long(
        "class K { #p = 1; static s = 2; get p() { return this.#p; } } { let a = 1; var f = () => { return a; }; }
        globalThis.out = new K().p + K.s + f();",
    );
    let between =
        "for (let i = 0; i < 1; i++) { let j = i; (() => { let k = j; { let l = k; } })(); }";
    let ids = |others: usize| {
        let mut context = context(true);
        let mut used = Vec::new();
        for page in 0..4 {
            let realm = new_realm(&mut context);
            let outer = context.enter_realm(realm.clone());
            let module = Module::parse(Source::from_bytes(&text), None, &mut context).unwrap();
            if page == 0 {
                for _ in 0..others {
                    context.eval(Source::from_bytes(between)).unwrap();
                }
            }
            let (before, taken) = (realm.scope().last_unique_id(), TAKEN.get());
            drop(module.load_link_evaluate(&mut context));
            context.run_jobs().unwrap();
            used.push(realm.scope().last_unique_id() - before);
            assert_eq!(TAKEN.get() > taken, page > 0);
            context.enter_realm(outer);
            assert_eq!(run(&mut context, &realm, "out").0, "4");
            context.keep_code_of(&realm);
        }
        used
    };
    let alone = ids(0);
    assert_eq!(alone[1], alone[3]);
    assert_eq!(ids(50), alone);
}

/// What the global scope has when a module is linked decides, as for a script.
#[test]
fn a_module_that_would_be_compiled_otherwise_is() {
    let text = long("globalThis.out = typeof late === 'undefined' ? 0 : late;");
    let mut context = context(true);
    for (before, wanted, taken) in [
        ("0", "0", false),
        ("0", "0", true),
        ("const late = 7;", "7", false),
        ("const late = 7;", "7", true),
        ("0", "0", false),
    ] {
        let realm = new_realm(&mut context);
        run(&mut context, &realm, before);
        let outer = context.enter_realm(realm.clone());
        let module = Module::parse(Source::from_bytes(&text), None, &mut context).unwrap();
        let count = TAKEN.get();
        drop(module.load_link_evaluate(&mut context));
        context.run_jobs().unwrap();
        assert_eq!(TAKEN.get() > count, taken, "{before}");
        context.enter_realm(outer);
        assert_eq!(run(&mut context, &realm, "out").0, wanted, "{before}");
    }
}

/// What was read once is kept while there is room, and goes before anything that was read twice.
#[test]
fn what_was_read_once_gives_way() {
    let script = |n: usize| {
        let filler = "-".repeat(4000);
        long(&format!(
            "var f{n} = () => {{ return {n}; }}; f{n}() /*{filler}*/"
        ))
    };
    let mut context = context(true);
    let limit = 200 << 10;
    kept_bytes::set_limit(limit);
    let leave = |context: &mut Context, n: usize| {
        let (value, taken) = visit(context, &script(n));
        assert_eq!(value, n.to_string());
        boa_gc::force_collect();
        context.tidy_read_scripts();
        assert!(kept_bytes::get() <= limit / 2, "{n}");
        taken
    };
    for n in 0..30 {
        assert!(!leave(&mut context, n));
    }
    let once = context.read_before.scripts();
    assert!((4..12).contains(&once), "{once}");
    assert!(context.read_before.holds(&script(29)));
    assert!(!context.read_before.holds(&script(0)));
    // Two that are read again find a place, though the room is full, and stay however many come once.
    for n in [0, 1] {
        assert!(!leave(&mut context, n));
        assert!(leave(&mut context, n));
    }
    for n in 30..60 {
        assert!(!leave(&mut context, n));
        assert!(context.read_before.holds(&script(0)), "{n}");
        assert!(context.read_before.holds(&script(1)), "{n}");
    }
    assert!(leave(&mut context, 0));
}

/// The text of a script is there anyway while a page holds it. It counts when the last one is gone.
#[test]
fn a_text_counts_when_its_page_is_gone() {
    let text = 100 << 10;
    let script = format!("var a = () => {{}}; a //{}", "-".repeat(100 << 10));
    let mut context = context(true);
    let (one, two) = (new_realm(&mut context), new_realm(&mut context));
    run(&mut context, &one, &script);
    assert!(run(&mut context, &two, &script).1);
    assert_eq!(context.read_before.wholes(), 1);
    assert!(kept_bytes::get() < text / 10);
    let mut after = |realm: Realm| {
        // The script is not held by its realm, only by a function of it.
        drop(realm);
        boa_gc::force_collect();
        context.tidy_read_scripts();
        kept_bytes::get()
    };
    after(one);
    assert!(after(two) > text);
    // Whoever reads it again holds it.
    let realm = new_realm(&mut context);
    let outer = context.enter_realm(realm);
    let script = Script::parse(Source::from_bytes(&script), None, &mut context).unwrap();
    assert!(kept_bytes::get() < text / 10);
    drop(script);
    context.enter_realm(outer);
    boa_gc::force_collect();
    context.tidy_read_scripts();
    assert!(kept_bytes::get() > text);
    context.forget_read_scripts();
    assert_eq!(kept_bytes::get(), 0);
}

/// Pages come and leave while there is too little room, with functions kept as they leave. Each entry can still be
/// found when all is forgotten.
#[test]
fn nothing_stays_when_all_is_forgotten() {
    let script = |n: usize| {
        let filler = "-".repeat(2000);
        long(&format!(
            "var f = () => {{ return {n}; }}, g = () => {{ return f() + 1; }}; g() /*{filler}*/"
        ))
    };
    let mut context = context(true);
    kept_bytes::set_limit(100 << 10);
    let mut number = 7_usize;
    for _ in 0..300 {
        // Some come often and some hardly ever, always in the same order.
        number = (number * 31 + 11) % 1009;
        let n = if number.is_multiple_of(3) {
            number % 4
        } else {
            number % 40
        };
        let realm = new_realm(&mut context);
        assert_eq!(run(&mut context, &realm, &script(n)).0, (n + 1).to_string());
        if number.is_multiple_of(2) {
            context.keep_code_of(&realm);
        }
        drop(realm);
        if number.is_multiple_of(5) {
            boa_gc::force_collect();
        }
        context.tidy_read_scripts();
    }
    assert!(context.read_before.kept_codes() > 0);
    context.forget_read_scripts();
    assert_eq!(context.read_before.kept_codes(), 0);
    assert_eq!(context.read_before.scripts(), 0);
    assert_eq!(context.read_before.sources(), 0);
    assert_eq!(context.read_before.held_by_pages(), 0);
    assert_eq!(kept_bytes::get(), 0);
}

/// The code of a page that leaves is kept if the host asks for it, and only that of its group.
#[test]
fn code_is_kept_when_its_page_leaves() {
    use crate::bytecompiler::COPIED;
    let script = long("var f = () => { return 1; }, g = () => { return 2; }; f() + g()");
    for (asks, copies) in [(false, 0), (true, 2)] {
        let mut context = context(true);
        let realm = new_realm(&mut context);
        run(&mut context, &realm, &script);
        assert_eq!(context.read_before.kept_codes(), 0);
        let other = context.create_realm().unwrap();
        context.keep_code_of(&other);
        assert_eq!(context.read_before.kept_codes(), 0);
        // One with a number that is not that of the page.
        other.set_reader_group(NonZeroU64::new(2).unwrap());
        context.keep_code_of(&other);
        assert_eq!(context.read_before.kept_codes(), 0);
        assert_eq!(context.read_before.wholes(), 0);
        if asks {
            context.keep_code_of(&realm);
            assert_eq!(context.read_before.kept_codes(), 2);
        }
        drop(realm);
        boa_gc::force_collect();
        let before = COPIED.get();
        assert_eq!(visit(&mut context, &script), ("3".into(), asks));
        assert_eq!(COPIED.get() - before, copies);
    }
    // Without the host's setting nothing is kept.
    let mut context = context(false);
    let realm = new_realm(&mut context);
    run(&mut context, &realm, &script);
    context.keep_code_of(&realm);
    assert_eq!(context.read_before.kept_codes(), 0);
    assert_eq!(context.read_before.wholes(), 0);
}

/// While a page is there its code is found without anything being kept, also when there is no room at all. It can
/// be the first page or the last one that took it.
#[test]
fn the_code_of_a_page_that_is_there_is_taken_from_it() {
    use crate::bytecompiler::COPIED;
    let script = long(
        "let n = 0; var up = () => { return ++n; }; { let b = 2; var g = () => { return b + n; }; } up(); up(); g()",
    );
    for leaves in [0, 1] {
        let mut context = context(false);
        kept_bytes::set_limit(2 << 10);
        let mut pages = vec![new_realm(&mut context)];
        assert_eq!(run(&mut context, &pages[0], &script), ("4".into(), false));
        for round in 0..5 {
            let realm = new_realm(&mut context);
            let copied = COPIED.get();
            assert_eq!(
                run(&mut context, &realm, &script),
                ("4".into(), true),
                "{round}"
            );
            assert_eq!(COPIED.get() - copied, 2, "{round}");
            assert_eq!(context.read_before.wholes(), 0);
            assert_eq!(context.read_before.kept_codes(), 0);
            pages.push(realm);
            // The pages here call their functions once. Without this the code of a page that stays would be
            // dropped, which is tested in `late`.
            context.code_to_drop.clear();
            // Only the last page has the code now, or only the first.
            drop(pages.remove(leaves));
            boa_gc::force_collect();
        }
    }
}

/// What goes to make room can share names with what comes. They stay, and count once as before.
#[test]
fn names_shared_with_what_goes_count_once() {
    let name = |n: usize| format!("a_name_that_both_pages_have_{n}");
    let mut context = context(true);
    let limit = 400 << 10;
    kept_bytes::set_limit(limit);
    let leave = |context: &mut Context, scripts: &[String]| {
        let realm = new_realm(context);
        for script in scripts {
            run(context, &realm, script);
        }
        context.keep_code_of(&realm);
        drop(realm);
        boa_gc::force_collect();
        context.tidy_read_scripts();
        assert!(kept_bytes::get() <= limit / 2);
    };
    let first: Vec<_> = (0..40)
        .map(|n| long(&format!("({{}}).{} /*{}*/", name(n), "-".repeat(4000))))
        .collect();
    leave(&mut context, &first);
    let kept = context.read_before.wholes();
    assert!((8..40).contains(&kept), "{kept}");
    // Its own names take much more than its text leaves free, so there is room to be made for them too.
    let names: Vec<_> = (0..40)
        .map(name)
        .chain((0..400).map(|n| format!("a_name_that_only_the_second_page_has_{n}")))
        .collect();
    let second = long(&format!("[({{}}).{}]", names.join(", ({}).")));
    leave(&mut context, std::slice::from_ref(&second));
    assert!(context.read_before.holds(&second));
    let left = context.read_before.wholes() - 1;
    assert!((1..kept).contains(&left), "{left} of {kept}");
    context.forget_read_scripts();
    assert_eq!(kept_bytes::get(), 0);
}

/// Runs the scripts in a page of their own, which then leaves.
fn come_and_leave(context: &mut Context, scripts: &[String]) {
    let realm = new_realm(context);
    for script in scripts {
        run(context, &realm, script);
    }
    context.keep_code_of(&realm);
    drop(realm);
    boa_gc::force_collect();
    context.tidy_read_scripts();
}

/// A script that takes `kib` times 1,024 bytes, nearly all of it for its text.
fn script_of(name: &str, kib: usize) -> String {
    long(&format!("var {name} = 1; /*{}*/", "-".repeat(kib << 10)))
}

/// What the pages before left is not dropped for something that has no room even then.
#[test]
fn nothing_goes_for_what_can_never_fit() {
    let limit = 400 << 10;
    let small: Vec<_> = (0..5).map(|n| script_of(&format!("small{n}"), 8)).collect();
    // The text and the code have room, but not with the names.
    let names: Vec<_> = (0..800)
        .map(|n| format!("a_name_that_only_this_page_has_{n:090}"))
        .collect();
    let with_names = long(&format!("[({{}}).{}]", names.join(", ({}).")));
    assert!(with_names.len() < limit / 2);
    let cases = [
        (vec![script_of("large", 300)], 0),
        (vec![with_names], 0),
        // The second one has room without the small ones, but not beside the first.
        (vec![script_of("one", 120), script_of("two", 100)], 1),
        // Here it helps that they go.
        (vec![script_of("one", 120), script_of("two", 60)], 2),
    ];
    for (number, (page, kept)) in cases.iter().enumerate() {
        let mut context = context(true);
        kept_bytes::set_limit(limit);
        come_and_leave(&mut context, &small);
        assert_eq!(context.read_before.wholes(), small.len());
        come_and_leave(&mut context, page);
        assert!(kept_bytes::get() <= limit / 2);
        for (n, script) in page.iter().enumerate() {
            assert_eq!(
                context.read_before.holds(script),
                n < *kept,
                "{number}, {n}"
            );
        }
        let left = small
            .iter()
            .filter(|script| context.read_before.holds(script))
            .count();
        if number < 3 {
            assert_eq!(left, small.len(), "{number}");
        } else {
            assert!(left < small.len(), "{number}");
        }
    }
}

/// What a script takes beside its text counts once when the room for it is looked for.
#[test]
fn what_has_room_is_kept_when_its_page_leaves() {
    let limit = 400 << 10;
    kept_bytes::set_limit(limit);
    // Much code and little text: counted twice it would be too much, counted once it has room.
    let script = (1..100)
        .map(|n| long(&format!("[{}]", "0.5,".repeat(n * 500))))
        .find(|script| {
            let mut context = context(true);
            come_and_leave(&mut context, std::slice::from_ref(script));
            kept_bytes::get() > 130 << 10 || script.len() > limit / 2
        })
        .unwrap();
    let mut context = context(true);
    come_and_leave(&mut context, std::slice::from_ref(&script));
    let alone = kept_bytes::get();
    assert!(
        alone < limit / 2 && 2 * alone - script.len() > limit / 2,
        "{alone}"
    );
    context.forget_read_scripts();

    // It has room only if some of these go.
    let small: Vec<_> = (0..8)
        .map(|n| script_of(&format!("small{n}"), 16))
        .collect();
    come_and_leave(&mut context, &small);
    assert_eq!(context.read_before.wholes(), small.len());
    come_and_leave(&mut context, std::slice::from_ref(&script));
    assert!(context.read_before.holds(&script));
    assert!(kept_bytes::get() <= limit / 2);
    let left = context.read_before.wholes() - 1;
    assert!((1..small.len()).contains(&left), "{left}");
}

/// One script may take more than half of what all share, if the context has more room.
#[test]
fn one_script_can_fill_the_room_of_its_context() {
    let (limit, more) = (200 << 10, 300 << 10);
    kept_bytes::set_limit(limit);
    let script = script_of("large", 250);
    for (more, is_kept) in [(0, false), (more, true)] {
        let mut context = context(true);
        context.set_more_for_read_scripts(more);
        come_and_leave(&mut context, std::slice::from_ref(&script));
        assert_eq!(context.read_before.holds(&script), is_kept, "{more}");
    }
}

/// The host gives one context more room. The others have as much as before, and it goes back at once.
#[test]
fn one_context_can_have_more_room() {
    let (limit, more) = (200 << 10, 300 << 10);
    let page = |name: &str| -> Vec<_> {
        (0..60)
            .map(|n| script_of(&format!("{name}{n}"), 10))
            .collect()
    };
    let (front, back) = (page("front"), page("back"));
    let kept = |context: &Context, scripts: &[String]| {
        scripts
            .iter()
            .filter(|script| context.read_before.holds(script))
            .count()
    };
    kept_bytes::set_limit(limit);
    let mut other = context(true);
    come_and_leave(&mut other, &back);
    let alone = (kept(&other, &back), kept_bytes::get());
    assert!((5..10).contains(&alone.0), "{alone:?}");
    drop(other);
    assert_eq!((kept_bytes::get(), kept_bytes::shared()), (0, 0));

    let mut context_in_front = context(true);
    context_in_front.set_more_for_read_scripts(more);
    come_and_leave(&mut context_in_front, &front);
    let bytes = kept_bytes::get();
    assert!((more..=more + limit / 2).contains(&bytes), "{bytes}");
    // It counts for as much among what all share as it would without the room.
    assert_eq!(kept_bytes::shared(), limit / 2);
    assert!(kept(&context_in_front, &front) >= 25);
    // What is read again has a place there, beyond what a context gets by itself.
    let realm = new_realm(&mut context_in_front);
    for script in &front[..25] {
        assert!(run(&mut context_in_front, &realm, script).1);
    }
    drop(realm);
    boa_gc::force_collect();
    context_in_front.tidy_read_scripts();
    assert_eq!(kept(&context_in_front, &front[..25]), 25);

    // Another context finds what it would find beside one that has no more than its half.
    let mut other = context(true);
    come_and_leave(&mut other, &back);
    let beside = kept_bytes::get() - bytes;
    assert!(beside > 0);
    assert!(kept_bytes::shared() <= limit);

    // The room is taken back: what filled it goes at once, and what counted before may stay.
    let shared = kept_bytes::shared();
    kept_bytes::most_shared();
    context_in_front.set_more_for_read_scripts(0);
    assert_eq!(kept_bytes::shared(), kept_bytes::get());
    assert!(kept_bytes::most_shared() <= shared);
    let left = kept_bytes::get() - beside;
    assert!((1..=shared - beside).contains(&left), "{left}");
    // The other one came meanwhile, so it is less than before.
    assert!(2 * left + beside <= limit, "{left}, {beside}");
    assert!(kept(&context_in_front, &front) > 0);

    // It can be given again, which the others do not notice, and all goes when the context goes.
    context_in_front.set_more_for_read_scripts(more);
    assert_eq!(kept_bytes::shared(), left + beside);
    drop(context_in_front);
    drop(other);
    assert_eq!((kept_bytes::get(), kept_bytes::shared()), (0, 0));
}

/// When the room of one context is taken back or gets smaller, no other context has to drop anything, neither
/// meanwhile nor later.
#[test]
fn room_that_is_taken_back_is_not_taken_from_others() {
    let (limit, more) = (400 << 10, 600 << 10);
    let page = |name: &str, count: usize| -> Vec<_> {
        (0..count)
            .map(|n| script_of(&format!("{name}{n}"), 10))
            .collect()
    };
    // The other one has room beside a context that takes all of its share.
    let (front, back) = (page("front", 40), page("back", 8));
    for (less, page_stays) in [(0, false), (0, true), (200 << 10, false), (200 << 10, true)] {
        kept_bytes::set_limit(limit);
        let mut other = context(true);
        come_and_leave(&mut other, &back);
        let alone = (other.read_before.wholes(), kept_bytes::get());
        assert_eq!(alone.0, back.len());

        let mut context_in_front = context(true);
        context_in_front.set_more_for_read_scripts(more);
        come_and_leave(&mut context_in_front, &front);
        // A page that is still there holds the texts, which do not count for so long.
        let realm = page_stays.then(|| {
            let realm = new_realm(&mut context_in_front);
            for script in &front {
                assert!(run(&mut context_in_front, &realm, script).1);
            }
            context_in_front.tidy_read_scripts();
            assert!(context_in_front.read_before.held_by_pages() > less);
            realm
        });
        assert_eq!(context_in_front.read_before.wholes(), front.len());
        // It is more than a context gets by itself.
        let before = kept_bytes::shared();
        let half = (limit - alone.1) / 2;
        assert!((1..=half).contains(&(before - alone.1)));
        assert!(page_stays || kept_bytes::get() - alone.1 > limit);

        kept_bytes::most_shared();
        context_in_front.set_more_for_read_scripts(less);
        assert!(kept_bytes::most_shared() <= before, "{less}, {page_stays}");
        assert!(kept_bytes::get() <= less + before);
        // What counted there still does, but for the rest of the last entry that went.
        assert!(
            kept_bytes::shared() + (16 << 10) > before,
            "{less}, {page_stays}"
        );
        let left = context_in_front.read_before.wholes();
        assert_eq!(
            left == front.len(),
            page_stays,
            "{less}, {page_stays}: {left}"
        );
        other.tidy_read_scripts();
        assert_eq!(other.read_before.wholes(), back.len());

        // The page leaves, and its texts count.
        drop(realm);
        boa_gc::force_collect();
        context_in_front.tidy_read_scripts();
        other.tidy_read_scripts();
        // What is too much then goes before the others see it.
        let left = context_in_front.read_before.wholes();
        assert!(
            (1..front.len()).contains(&left),
            "{less}, {page_stays}: {left}"
        );
        assert!(kept_bytes::get() - alone.1 <= less + half);
        assert!(
            kept_bytes::most_shared() <= alone.1 + half,
            "{less}, {page_stays}"
        );
        assert_eq!(other.read_before.wholes(), back.len());
        drop((context_in_front, other));
        assert_eq!((kept_bytes::get(), kept_bytes::shared()), (0, 0));
    }
}

/// The same if the context kept more than its room, so that a part counted among what all share, and a page still
/// holds some of the texts. The other one does not come to need more meanwhile, so that part stays, but for the rest
/// of the last entry that goes.
#[test]
fn what_counted_beside_the_room_does_not_grow_when_it_is_taken_back() {
    let (limit, more) = (400 << 10, 600 << 10);
    let page = |name: &str, count: usize| -> Vec<_> {
        (0..count)
            .map(|n| script_of(&format!("{name}{n}"), 10))
            .collect()
    };
    let (front, back) = (page("front", 90), page("back", 8));
    for less in [0, 300 << 10] {
        kept_bytes::set_limit(limit);
        let mut other = context(true);
        come_and_leave(&mut other, &back);
        let (others, alone) = (other.read_before.wholes(), kept_bytes::get());
        assert_eq!(others, back.len());

        let mut context_in_front = context(true);
        context_in_front.set_more_for_read_scripts(more);
        come_and_leave(&mut context_in_front, &front);
        let kept: Vec<_> = front
            .iter()
            .filter(|script| context_in_front.read_before.holds(script))
            .collect();
        assert!(kept.len() < front.len(), "the room is full");
        let realm = new_realm(&mut context_in_front);
        for script in &kept[..5] {
            assert!(run(&mut context_in_front, &realm, script).1);
        }
        context_in_front.tidy_read_scripts();
        let held = context_in_front.read_before.held_by_pages();
        let before = kept_bytes::shared();
        let part = before - alone;
        assert!(held > 0 && part > held, "{held}, {part}");

        kept_bytes::most_shared();
        context_in_front.set_more_for_read_scripts(less);
        assert!(kept_bytes::most_shared() <= before, "{less}");
        assert!(kept_bytes::get() <= less + before, "{less}");
        let after = kept_bytes::shared();
        assert!(after + (16 << 10) > before, "{less}: {after}");
        other.tidy_read_scripts();
        assert_eq!(other.read_before.wholes(), others);

        // The page leaves, and its texts count.
        drop(realm);
        boa_gc::force_collect();
        context_in_front.tidy_read_scripts();
        other.tidy_read_scripts();
        assert!(kept_bytes::most_shared() <= before, "{less}");
        assert!(kept_bytes::shared() > alone, "{less}");
        assert_eq!(other.read_before.wholes(), others);
        drop((context_in_front, other));
        assert_eq!((kept_bytes::get(), kept_bytes::shared()), (0, 0));
    }
}

/// A context that keeps no more than it could without the room loses nothing when the room is taken back, also if
/// a page still holds the texts, or has just left. The others notice nothing of it.
#[test]
fn a_context_that_keeps_little_loses_nothing_with_its_room() {
    let (limit, more) = (400 << 10, 600 << 10);
    let page = |name: &str, count: usize| -> Vec<_> {
        (0..count)
            .map(|n| script_of(&format!("{name}{n}"), 10))
            .collect()
    };
    let (front, back) = (page("front", 8), page("back", 8));
    // How many of the texts a page holds, and whether it leaves right before.
    for (held, has_left) in [(0, false), (4, false), (8, false), (8, true)] {
        kept_bytes::set_limit(limit);
        let mut other = context(true);
        come_and_leave(&mut other, &back);
        assert_eq!(other.read_before.wholes(), back.len());

        let mut small = context(true);
        small.set_more_for_read_scripts(more);
        come_and_leave(&mut small, &front);
        let mut realm = Some(new_realm(&mut small));
        for script in &front[..held] {
            assert!(run(&mut small, realm.as_ref().unwrap(), script).1);
        }
        small.tidy_read_scripts();
        assert_eq!(small.read_before.held_by_pages() > 0, held > 0);
        assert_eq!(kept_bytes::shared(), kept_bytes::get(), "the room is empty");
        if has_left {
            realm = None;
            boa_gc::force_collect();
        }

        let before = kept_bytes::shared();
        kept_bytes::most_shared();
        small.set_more_for_read_scripts(0);
        assert_eq!(kept_bytes::most_shared(), before, "{held}, {has_left}");
        assert_eq!(kept_bytes::shared(), before, "{held}, {has_left}");
        assert_eq!(small.read_before.wholes(), front.len(), "{held}");

        drop(realm);
        boa_gc::force_collect();
        small.tidy_read_scripts();
        other.tidy_read_scripts();
        assert_eq!(small.read_before.held_by_pages(), 0);
        assert_eq!(small.read_before.wholes(), front.len(), "{held}");
        assert_eq!(other.read_before.wholes(), back.len(), "{held}");
        drop((small, other));
        assert_eq!((kept_bytes::get(), kept_bytes::shared()), (0, 0));
    }
}

/// If another context comes to need more, what the one with the room keeps moves into the room, and none of it goes.
#[test]
fn what_others_need_moves_into_the_room() {
    let (limit, more) = (400 << 10, 600 << 10);
    let page = |name: &str, count: usize| -> Vec<_> {
        (0..count)
            .map(|n| script_of(&format!("{name}{n}"), 10))
            .collect()
    };
    let front = page("front", 40);
    kept_bytes::set_limit(limit);
    let mut context_in_front = context(true);
    context_in_front.set_more_for_read_scripts(more);
    come_and_leave(&mut context_in_front, &front);
    assert_eq!(kept_bytes::shared(), limit / 2);
    let bytes = kept_bytes::get();

    let mut other = context(true);
    come_and_leave(&mut other, &page("back", 6));
    let others = kept_bytes::get() - bytes;
    assert!(others > 0);
    context_in_front.tidy_read_scripts();
    assert_eq!(kept_bytes::shared(), others + (limit - others) / 2);
    assert_eq!(context_in_front.read_before.wholes(), front.len());

    // It does not move back when the other one goes. Only what is new counts there.
    let part = kept_bytes::shared() - others;
    drop(other);
    context_in_front.tidy_read_scripts();
    assert_eq!(kept_bytes::shared(), part);
    assert_eq!(kept_bytes::get(), bytes);
    come_and_leave(&mut context_in_front, &page("new", 1));
    let new = kept_bytes::get() - bytes;
    assert!(new > 10 << 10);
    assert_eq!(kept_bytes::shared(), part + new);
    drop(context_in_front);
    assert_eq!((kept_bytes::get(), kept_bytes::shared()), (0, 0));
}

/// The room can be taken back before this context has seen that another one came to need more. What counts among
/// what all share then only gets less, and nothing comes back from the room meanwhile.
#[test]
fn nothing_comes_back_from_the_room_while_it_is_taken_back() {
    let (limit, more) = (400 << 10, 600 << 10);
    let page = |name: &str, count: usize| -> Vec<_> {
        (0..count)
            .map(|n| script_of(&format!("{name}{n}"), 10))
            .collect()
    };
    let (front, back) = (page("front", 40), page("back", 6));
    for less in [0, 200 << 10] {
        kept_bytes::set_limit(limit);
        let mut context_in_front = context(true);
        context_in_front.set_more_for_read_scripts(more);
        come_and_leave(&mut context_in_front, &front);
        let bytes = kept_bytes::get();
        let mut other = context(true);
        come_and_leave(&mut other, &back);
        let others = kept_bytes::get() - bytes;
        let before = kept_bytes::shared();
        assert!(before > others + (limit - others) / 2, "it is not seen yet");

        let times = kept_bytes::times_more_shared();
        context_in_front.set_more_for_read_scripts(less);
        assert_eq!(kept_bytes::times_more_shared(), times, "{less}");
        let after = kept_bytes::shared();
        assert!(after <= others + (limit - others) / 2, "{less}: {after}");
        assert!(context_in_front.read_before.wholes() > 0);
        other.tidy_read_scripts();
        assert_eq!(other.read_before.wholes(), back.len());
        drop((context_in_front, other));
        assert_eq!((kept_bytes::get(), kept_bytes::shared()), (0, 0));
    }
}

/// The host can say the same again, or give more: nothing goes for that.
#[test]
fn nothing_goes_when_the_room_does_not_get_smaller() {
    let scripts: Vec<_> = (0..5).map(|n| script_of(&format!("small{n}"), 8)).collect();
    let mut context = context(true);
    come_and_leave(&mut context, &scripts);
    // The page that is there holds the texts.
    let realm = new_realm(&mut context);
    for script in &scripts {
        assert!(run(&mut context, &realm, script).1);
    }
    context.tidy_read_scripts();
    assert!(context.read_before.held_by_pages() > 0);
    for more in [0, 1 << 10, 1 << 10, 1 << 20] {
        context.set_more_for_read_scripts(more);
        assert_eq!(context.read_before.wholes(), scripts.len(), "{more}");
    }
}

/// The host sees whether what is kept is in use.
#[test]
fn a_reading_counts_as_a_use() {
    let mut context = context(true);
    let script = long("var f = () => { return 1; }; var again = () => { return f(); }; 1");
    let realm = new_realm(&mut context);
    let mut last = context.read_scripts_uses();
    run(&mut context, &realm, &script);
    assert!(context.read_scripts_uses() > last);
    last = context.read_scripts_uses();
    run(&mut context, &realm, "again()");
    assert!(context.read_scripts_uses() > last);
    last = context.read_scripts_uses();
    run(&mut context, &realm, "again()");
    context.tidy_read_scripts();
    assert_eq!(context.read_scripts_uses(), last);
}

/// What does not fit when the texts count is not kept: it would only push out what the page needs first.
#[test]
fn what_a_page_needs_first_is_kept_when_it_leaves() {
    let script = |n: usize| {
        let filler = "-".repeat(4000);
        long(&format!(
            "var f{n} = () => {{ return {n}; }}; f{n}() /*{filler}*/"
        ))
    };
    let mut context = context(true);
    let limit = 200 << 10;
    kept_bytes::set_limit(limit);
    for _ in 0..2 {
        let realm = new_realm(&mut context);
        let mut taken = Vec::new();
        for n in 0..30 {
            taken.push(run(&mut context, &realm, &script(n)).1);
        }
        context.keep_code_of(&realm);
        let kept = context.read_before.wholes();
        assert!((4..12).contains(&kept), "{kept}");
        drop(realm);
        boa_gc::force_collect();
        context.tidy_read_scripts();
        assert!(kept_bytes::get() <= limit / 2);
        assert_eq!(context.read_before.wholes(), kept);
        for n in 0..30 {
            assert_eq!(context.read_before.holds(&script(n)), n < kept, "{n}");
        }
        context.forget_read_scripts();
        assert!(taken.iter().all(|taken| !taken));
    }
}

/// The text of a script has room if what the pages before left goes, but not with its code. Then nothing goes.
#[test]
fn nothing_goes_for_a_text_whose_code_has_no_room() {
    let limit = 400 << 10;
    let small: Vec<_> = (0..5).map(|n| script_of(&format!("small{n}"), 8)).collect();
    let script = long(&format!(
        "[{}]; /*{}*/",
        "0.5,".repeat(12_000),
        "-".repeat(120 << 10)
    ));
    assert!(script.len() + 1024 < limit / 2);
    let mut context = context(true);
    kept_bytes::set_limit(limit);
    come_and_leave(&mut context, &small);
    assert_eq!(context.read_before.wholes(), small.len());
    let before = kept_bytes::get();
    assert!(before + script.len() > limit / 2);
    come_and_leave(&mut context, std::slice::from_ref(&script));
    let left = small
        .iter()
        .filter(|script| context.read_before.holds(script))
        .count();
    assert!(!context.read_before.holds(&script));
    assert_eq!(left, small.len());
}
