//! An inline cache finds what it keeps by the shape of an object, and objects of several kinds can have one shape: a
//! place that has seen an object of one kind does not answer for one of another kind. The rule is in
//! `vm/inline_cache/mod.rs`, the host's own objects are in `core/engine/tests/host_objects.rs`. All values are those
//! of V8.

use boa_parser::Source;
use cow_utils::CowUtils;

use crate::{
    Context, Module, TestAction, js_string, property::Attribute, run_test_actions, vm::SWITCHED_OFF,
};

/// Every script makes its own objects and functions, and ends with a comparison that is true.
fn all_hold(scripts: &[&str]) {
    let wrong: Vec<_> = scripts
        .iter()
        .filter(|script| value_of(&format!("{{ {script} }}")) != "true")
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

fn value_of(program: &str) -> String {
    let context = &mut Context::default();
    match context.eval(Source::from_bytes(program)) {
        Ok(value) => value.display().to_string(),
        Err(error) => error.to_string(),
    }
}

/// The handler and the target of a proxy answer.
#[test]
fn a_proxy_among_ordinary_objects() {
    all_hold(&[
        // Read, call and write of what `{}` inherits.
        "const get = o => o.toString; get({}); get({}); \
         get(new Proxy({ toString: 1 }, {})) === 1 && get(new Proxy({}, { get: () => 2 })) === 2",
        "let n = 0; const call = o => o.hasOwnProperty('k'); call({}); call({}); \
         const p = new Proxy({ k: 1 }, { get(t, k, r) { n++; return Reflect.get(t, k, r); } }); \
         call(p) && call(p) && n === 2",
        "let n = 0; Object.defineProperty(Object.prototype, 'x', { set(v) { n += v; }, configurable: true }); \
         const put = (o, v) => { o.x = v; }; put({}, 1); put({}, 1); \
         const t = Object.create(null); put(new Proxy(t, {}), 5); delete Object.prototype.x; n === 2 && t.x === 5",
        // `super`, whose lookup starts at the home object's prototype.
        "const h = { get() { return super.toString; } }; h.get(); h.get(); \
         Object.setPrototypeOf(h, new Proxy({ toString: 1 }, {})); h.get() === 1",
        // `in` and `delete` ask the handler too.
        "const has = o => 'toString' in o; has({}); has({}); has(new Proxy({}, { has: () => false })) === false",
        "let n = 0; const cut = o => delete o.toString; cut({}); cut({}); \
         cut(new Proxy({}, { deleteProperty() { n++; return true; } })) && n === 1",
        // The proxy comes first.
        "const get = o => o.toString, p = new Proxy({ toString: 1 }, {}); get(p); get(p); \
         get({}) === Object.prototype.toString && get(p) === 1",
    ]);
}

/// Every use of a revoked proxy is an error.
#[test]
fn a_revoked_proxy_among_ordinary_objects() {
    all_hold(&["const { proxy, revoke } = Proxy.revocable({}, {}); \
         const uses = [o => o.toString, o => o.toString(), o => { o.__proto__ = null; }, \
                       o => 'toString' in o, o => delete o.toString]; \
         for (const use of uses) { use({}); use({}); use(proxy); use({}); } \
         revoke(); \
         uses.every(use => { try { use(proxy); return false; } catch (e) { return e instanceof TypeError; } })"]);
}

/// A new `length` takes elements from an array, and is refused if it is none.
#[test]
fn an_array_among_ordinary_objects() {
    const LIKE: &str = "class Own extends Array {} const put = (o, v) => { o.length = v; }; \
         const like = () => Object.defineProperty(Object.create(Own.prototype), 'length', { value: 0, writable: true });";
    let scripts = [
        "put(like(), 1); put(like(), 1); const a = Own.from([1, 2, 3]); put(a, 1); \
         a.length === 1 && Object.keys(a).join() === '0'",
        "put(like(), 1); put(like(), 1); const a = Own.from([1, 2, 3]); let thrown = false; \
         try { put(a, 'x'); } catch (e) { thrown = e instanceof RangeError; } thrown && a.length === 3",
        "const h = { __proto__: like(), set(v) { super.length = v; } }; h.set.call(like(), 1); h.set.call(like(), 1); \
         const a = Own.from([1, 2, 3]); h.set.call(a, 1); a.length === 1 && Object.keys(a).join() === '0'",
        // The array comes first.
        "const a = Own.from([1, 2, 3]); put(a, 2); put(a, 1); const o = like(); put(o, 'x'); o.length === 'x'",
        "const get = o => o.length; get(like()); get(like()); get(Own.from([1, 2, 3])) === 3",
        "const cut = o => delete o.length; cut(like()); cut(like()); \
         cut(Own.from([1, 2, 3])) === false && cut(like()) === false",
    ]
    .map(|script| format!("{LIKE} {script}"));
    all_hold(&scripts.each_ref().map(String::as_str));
}

/// `Infinity`, `NaN` and `-0` are numbers to a typed array: it never has such a property, and does not look further.
#[test]
fn a_typed_array_among_ordinary_objects() {
    const MAKE: &str = "const P = Uint8Array.prototype, other = () => Object.create(P), typed = () => new Uint8Array(2);";
    let scripts = [
        "P.Infinity = 1; const get = o => o.Infinity; get(other()); get(other()); get(typed()) === undefined",
        "P.NaN = () => 1; const call = o => o.NaN(); call(other()); call(other()); let thrown = false; \
         try { call(typed()); } catch (e) { thrown = e instanceof TypeError; } thrown",
        "P['-0'] = 1; const get = o => o['-0']; get(other()); get(other()); get(typed()) === undefined",
        "let n = 0; Object.defineProperty(P, 'NaN', { set(v) { n += v; } }); const put = (o, v) => { o.NaN = v; }; \
         put(other(), 1); put(other(), 1); put(typed(), 5); n === 2",
        "P.NaN = 1; const has = o => 'NaN' in o; has(other()); has(other()); has(typed()) === false && has(other())",
        "const cut = o => delete o.NaN; cut(other()); cut(other()); cut(typed()) && cut(other())",
        // The typed array comes first.
        "P.NaN = 7; const get = o => o.NaN; get(typed()); get(typed()); get(other()) === 7 && get(typed()) === undefined",
        // What is no number is found as in any object.
        "P.x = 7; const get = o => o.x; get(typed()); get(other()); get(typed()) === 7 && get(other()) === 7",
    ]
    .map(|script| format!("{MAKE} {script}"));
    all_hold(&scripts.each_ref().map(String::as_str));
}

/// Strings and `arguments` have methods of their own for indices only, but have a `length`.
#[test]
fn a_string_and_arguments_among_ordinary_objects() {
    all_hold(&[
        "const like = Object.defineProperty(Object.create(String.prototype), 'length', { value: 9 }); \
         const get = o => o.length, put = o => { 'use strict'; o.length = 1; }; get(like); get(like); \
         let thrown = 0; for (const o of [like, like, new String('abc')]) try { put(o); } catch (e) { thrown++; } \
         thrown === 3 && get(new String('abc')) === 3 && get(like) === 9",
        "const mapped = (function (a, b) { return arguments; })(1, 2); \
         const like = Object.defineProperty({}, 'length', { value: 9, writable: true, configurable: true }); \
         const get = o => o.length, put = (o, v) => { o.length = v; }; get(like); get(like); put(like, 8); put(like, 8); \
         const before = get(mapped); put(mapped, 1); before === 2 && get(mapped) === 1 && get(like) === 8",
        "const args = (function (a) { return [arguments, v => { a = v; }]; })(1); const get = o => o['0']; \
         get({ 0: 5 }); get({ 0: 5 }); const before = get(args[0]); args[1](2); before === 1 && get(args[0]) === 2",
    ]);
}

/// The namespace of a module gives what the module exports now, and refuses writes.
#[test]
fn a_module_namespace_among_ordinary_objects() {
    let context = &mut Context::default();
    let module = Module::parse(
        Source::from_bytes("export let x = 1; export const next = () => { x++; };"),
        None,
        context,
    )
    .expect("it is right");
    module.load_link_evaluate(context);
    context.run_jobs().expect("the jobs run");
    let namespace = module.namespace(context);
    context
        .register_global_property(js_string!("ns"), namespace, Attribute::all())
        .expect("the name is free");
    let value = context
        .eval(Source::from_bytes(
            "const like = () => Object.defineProperty(Object.create(null), Symbol.toStringTag, { value: 'Module' });
             const get = o => o.x, put = o => { 'use strict'; o.x = 5; }, has = o => 'x' in o, cut = o => delete o.x;
             const log = [];
             const use = o => {
                 for (const f of [get, has, put, get, cut, has])
                     try { log.push(String(f(o))); } catch (e) { log.push(e.constructor.name); }
             };
             use(like()); use(like()); use(ns); ns.next(); use(ns); use(like());
             const other = 'undefined,false,undefined,5,true,false';
             log.join() === [other, other, '1,true,TypeError,1,false,true', '2,true,TypeError,2,false,true', other].join()",
        ))
        .expect("the script runs");
    assert_eq!(value.as_boolean(), Some(true));
}

/// Two kinds with one shape have an entry each: a place that sees both still answers for both.
#[test]
fn each_kind_has_an_entry() {
    run_test_actions([
        TestAction::run(
            "class Own extends Array {} function get(o) { return o.length; } \
             const other = Object.defineProperty(Object.create(Own.prototype), 'length', { value: 7, writable: true }); \
             const array = Own.from([1, 2, 3]); function name(o) { return o.x; } Own.prototype.x = 1; \
             for (let i = 0; i < 5; i++) { get(other); get(array); name(other); name(array); }",
        ),
        TestAction::inspect_context(|context| {
            let name = context
                .eval(Source::from_bytes("name"))
                .expect("name is there")
                .as_object()
                .expect("name is a function");
            let code = name
                .downcast_ref::<crate::builtins::function::OrdinaryFunction>()
                .expect("name is an ordinary function")
                .code
                .clone();
            let entries = code.ic[0].entries.borrow();
            assert_eq!(entries.len(), 2);
            assert_eq!(
                entries[0].shape.to_addr_usize(),
                entries[1].shape.to_addr_usize()
            );
        }),
    ]);
}

/// Few kinds of objects with the same prototype at one place, in any order: the caches change nothing that a program
/// can see. Programs of this kind found the fault.
#[test]
fn random_places_give_the_same_values_without_the_caches() {
    // `PRECK_PROGRAMS` is the number of programs.
    let count = std::env::var("PRECK_PROGRAMS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(60);
    let mut wrong = Vec::new();
    for seed in 0..count {
        let program = include_str!("kinds_in_caches.js").cow_replace("SEED", &format!("{seed}"));
        let with_caches = value_of(&program);
        SWITCHED_OFF.set(true);
        let without = value_of(&program);
        SWITCHED_OFF.set(false);
        assert!(without.len() > 10_000, "seed {seed} did not run: {without}");
        if with_caches != without {
            let place = with_caches
                .split('|')
                .zip(without.split('|'))
                .find(|(with, without)| with != without);
            wrong.push(format!("seed {seed}: {place:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
