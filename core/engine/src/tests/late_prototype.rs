//! The `prototype` object of an ordinary function is made when it is first asked for
//! (`builtins/function/late_prototype.rs`, topic `late-prototype`). All values are those of V8.

use boa_parser::Source;

use crate::{
    Context, JsObject, JsValue,
    builtins::function::late_prototype::LATE_PROTOTYPE_METHODS,
    js_string,
    object::PROTOTYPE,
    property::{Attribute, PropertyDescriptor, PropertyKey},
    vm::SWITCHED_OFF,
};

fn value_of(context: &mut Context, program: &str) -> JsValue {
    context
        .eval(Source::from_bytes(program))
        .unwrap_or_else(|error| panic!("{program}: {error}"))
}

/// Every script ends with a comparison that is true.
fn all_hold(scripts: &[&str]) {
    let wrong: Vec<_> = scripts
        .iter()
        .filter_map(|script| {
            let context = &mut Context::default();
            match context.eval(Source::from_bytes(&format!("{{ {script} }}"))) {
                Ok(value) if value == JsValue::new(true) => None,
                Ok(value) => Some(format!("{script}\n    gives {}", value.display())),
                Err(error) => Some(format!("{script}\n    throws {error}")),
            }
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn is_late(function: &JsObject) -> bool {
    std::ptr::eq(function.vtable(), &raw const LATE_PROTOTYPE_METHODS)
}

/// Whether the function `f` of the program has no `prototype` object after it.
fn late_after(program: &str) -> bool {
    let context = &mut Context::default();
    value_of(context, program);
    let function = value_of(context, "f").as_object().expect("a function");
    is_late(&function)
}

#[test]
fn it_is_not_made_before_it_is_asked_for() {
    for program in [
        "function f() {}",
        "var f = function () {};",
        "var f = new Function('a', 'return a');",
        "function f(a) { return a; } f(1); f.call(null, 1); f.apply(null, [1]); f.bind(null)(1); [1].map(f);",
        "function f(a) {} f.name; f.length; f.nothing; f['na' + 'me']; 'name' in f; f.hasOwnProperty('name');",
        "function f() {} Object.getPrototypeOf(f); Object.isExtensible(f); typeof f; String(f); f === f;",
        "function f() {} Object.defineProperty(f, 'name', { value: 'g', configurable: true });",
        "var o = { ['a' + 'b']: function () {} }, f = o.ab;",
        "function f() {} f.name = 1; delete f.nothing;",
    ] {
        assert!(late_after(program), "{program}");
    }
}

#[test]
fn it_is_made_by_what_can_show_it() {
    for program in [
        "function f() {} f.prototype;",
        "function f() {} f['proto' + 'type'];",
        "function f() {} f.prototype = 1;",
        "function f() {} new f;",
        "function f() {} ({}) instanceof f;",
        "function f() {} 'prototype' in f;",
        "function f() {} Object.keys(f);",
        "function f() {} f.a = 1;",
        "function f() {} f[0] = 1;",
        "function f() {} f[Symbol()] = 1;",
        "function f() {} Object.freeze(f);",
        "function f() {} class C extends f {}",
        "class f {}",
    ] {
        assert!(!late_after(program), "{program}");
    }
    // These have none, or one of another kind.
    for program in [
        "var f = () => {};",
        "var f = { m() {} }.m;",
        "function* f() {}",
        "async function f() {}",
        "var f = Object;",
    ] {
        assert!(!late_after(program), "{program}");
    }
}

#[test]
fn the_object_and_its_attributes() {
    all_hold(&[
        "function f() {} const p = f.prototype; p === f.prototype && p.constructor === f \
         && Object.getPrototypeOf(p) === Object.prototype && Reflect.ownKeys(p).join() === 'constructor'",
        "function f() {} const d = Object.getOwnPropertyDescriptor(f, 'prototype'); \
         d.writable && !d.enumerable && !d.configurable && d.value === f.prototype && d.value.constructor === f",
        // Made after another change of the function.
        "function f() {} delete f.name; const d = Object.getOwnPropertyDescriptor(f, 'prototype'); \
         d.writable && !d.enumerable && !d.configurable && d.value.constructor === f",
        "function f() {} const d = Object.getOwnPropertyDescriptor(f.prototype, 'constructor'); \
         d.writable && !d.enumerable && d.configurable && d.value === f",
        "function f() {} const d = Object.getOwnPropertyDescriptors(f); d.prototype.value === f.prototype",
        "function f() {} 'prototype' in f && f.hasOwnProperty('prototype') && Object.hasOwn(f, 'prototype') \
         && Reflect.has(f, 'prototype') && !f.propertyIsEnumerable('prototype')",
        "function f() {} const g = Object.create(f); g.prototype === f.prototype && 'prototype' in g \
         && !g.hasOwnProperty('prototype')",
        "const f = new Function('a', 'this.a = a'); new f(3).a === 3 && f.prototype.constructor === f",
        "const f = Reflect.construct(Function, ['this.a = 1'], class A extends Function {}); \
         new f().a === 1 && Reflect.ownKeys(f).at(-1) === 'prototype'",
        // Two functions of the same place in the program.
        "const make = () => function () {}; const a = make(), b = make(); \
         a.prototype !== b.prototype && a.prototype.constructor === a && b.prototype.constructor === b",
    ]);
}

#[test]
fn the_order_of_the_keys() {
    all_hold(&[
        "function f() {} f.a = 1; const k = Reflect.ownKeys(f); k.indexOf('prototype') + 1 === k.indexOf('a')",
        "function f() {} f.a = 1; f[2] = 1; const s = Symbol(); f[s] = 1; f.b = 1; \
         const k = Reflect.ownKeys(f); k[0] === '2' && k.at(-1) === s && k.at(-2) === 'b' && k.at(-3) === 'a' \
         && k.at(-4) === 'prototype'",
        "function f() {} Object.defineProperty(f, 'a', { value: 1 }); \
         const k = Reflect.ownKeys(f); k.indexOf('prototype') < k.indexOf('a')",
        "function f() {} Object.defineProperty(f, 'name', { value: 'g' }); f.a = 1; \
         Reflect.ownKeys(f).filter(k => k !== 'arguments' && k !== 'caller').join() === 'length,name,prototype,a'",
        // `name` is deleted and comes again behind `prototype`.
        "function f() {} delete f.name; f.name = 1; f.x = 1; delete f.x; \
         !Object.hasOwn(f, 'name') || Reflect.ownKeys(f).indexOf('prototype') < Reflect.ownKeys(f).indexOf('name')",
        "function f() {} delete f.name; Object.defineProperty(f, 'name', { value: 1 }); \
         const k = Reflect.ownKeys(f); k.indexOf('prototype') < k.indexOf('name') && f.prototype.constructor === f",
        "function f() {} Object.assign(f, { a: 1, b: 2 }); Object.keys(f).join() === 'a,b' \
         && Reflect.ownKeys(f).slice(-3).join() === 'prototype,a,b'",
    ]);
}

#[test]
fn writes_and_deletes() {
    all_hold(&[
        "function f() {} f.prototype = 1; f.prototype === 1 \
         && Object.getPrototypeOf(new f) === Object.prototype",
        "function f() {} const p = { a: 1 }; f.prototype = p; new f().a === 1 && f.prototype === p",
        "function f() {} delete f.prototype === false && f.prototype.constructor === f",
        "'use strict'; function f() {} let e; try { (function () { 'use strict'; delete f.prototype; })(); } \
         catch (x) { e = x; } e instanceof TypeError",
        "function f() {} let e; try { Object.defineProperty(f, 'prototype', { get() {} }); } catch (x) { e = x; } \
         e instanceof TypeError && f.prototype.constructor === f",
        "function f() {} Object.defineProperty(f, 'prototype', { writable: false }); const p = f.prototype; \
         f.prototype = 1; p === f.prototype && p.constructor === f",
        "function f() {} const g = Object.create(f); g.prototype = 1; \
         g.prototype === 1 && f.prototype.constructor === f",
        "function f() {} Reflect.set(f, 'prototype', 5) && f.prototype === 5",
        "function f() {} const o = {}; Reflect.set(f, 'prototype', 5, o); o.prototype === 5 && f.prototype !== 5",
    ]);
}

#[test]
fn integrity_and_other_prototypes() {
    all_hold(&[
        "function f() {} Object.preventExtensions(f); f.a = 1; !('a' in f) && f.prototype.constructor === f \
         && Reflect.ownKeys(f).includes('prototype') && !Object.isFrozen(f)",
        "function f() {} Object.freeze(f); const p = f.prototype; f.prototype = 1; f.prototype === p \
         && Object.isFrozen(f) && !Object.isFrozen(p) && p.constructor === f",
        "function f() {} Object.seal(f); f.prototype = 1; f.prototype === 1 && Object.isSealed(f)",
        "function f() {} Object.isFrozen(f) === false && Object.isSealed(f) === false",
        "function f() {} Object.setPrototypeOf(f, null); f.prototype.constructor === f && f.call === undefined",
        "function f() {} function g() {} Object.setPrototypeOf(f, g); g.prototype.a = 1; \
         f.prototype !== g.prototype && f.prototype.a === undefined && new g().a === 1",
        "const p = new Proxy(function f() {}, {}); p.prototype.constructor !== p && new p() instanceof p \
         && Reflect.ownKeys(p).includes('prototype')",
    ]);
}

#[test]
fn classes_generators_and_instances() {
    all_hold(&[
        "function A() { this.a = 1; } class B extends A {} const b = new B; b.a === 1 && b instanceof A \
         && Object.getPrototypeOf(B.prototype) === A.prototype && Object.getPrototypeOf(B) === A",
        "class A {} const d = Object.getOwnPropertyDescriptor(A, 'prototype'); \
         !d.writable && !d.enumerable && !d.configurable && A.prototype.constructor === A",
        "class A { static x = 1; static m() {} } Reflect.ownKeys(A).join() === 'length,name,prototype,m,x'",
        "class A { static [Symbol.hasInstance]() { return true; } } 1 instanceof A",
        "function* g() {} !Object.hasOwn(g.prototype, 'constructor') && g() instanceof g",
        "const o = { m() {}, get a() { return 1; } }; !('prototype' in o.m) && !('prototype' in (() => 1)) \
         && !('prototype' in (async function () {}))",
        "function f() {} const a = new f, b = new f; Object.getPrototypeOf(a) === Object.getPrototypeOf(b) \
         && a.constructor === f && a instanceof f && !({} instanceof f)",
        "function f() { return new.target.prototype; } function g() {} \
         Reflect.construct(f, [], g) === g.prototype",
    ]);
}

/// An arrow function has the shape of a function without its `prototype`.
#[test]
fn a_place_that_has_seen_both_kinds() {
    let rows = [
        "const get = o => o.prototype, a = () => 1; let ok = true; \
         for (let i = 0; i < 9; i++) { const f = function () {}; \
         ok &&= get(a) === undefined && get(f).constructor === f && get(f) === f.prototype; } ok",
        "const get = (o, k) => o[k], a = () => 1, k = ['proto', 'type'].join(''); let ok = true; \
         for (let i = 0; i < 9; i++) { const f = function () {}; \
         ok &&= get(a, k) === undefined && get(f, k).constructor === f && get(a, k) === undefined; } ok",
        "const put = (o, v) => { o.prototype = v; }, a = () => 1; let ok = true; \
         for (let i = 0; i < 9; i++) { const f = function () {}, b = () => 1; put(b, i); put(f, i); \
         ok &&= f.prototype === i && b.prototype === i && Reflect.ownKeys(f).length > Reflect.ownKeys(a).length; } ok",
        "const put = (o, v) => { o.x = v; }; let ok = true; \
         for (let i = 0; i < 9; i++) { const f = function () {}, b = () => 1; put(b, i); put(f, i); put(f, i + 1); \
         ok &&= f.x === i + 1 && b.x === i && f.prototype.constructor === f; } ok",
        "const has = o => 'prototype' in o, a = () => 1; let ok = true; \
         for (let i = 0; i < 9; i++) { ok &&= !has(a) && has(function () {}) && !has(a); } ok",
        // `name` and what `Function.prototype` has, before and after the object is made.
        "const name = o => o.name, call = o => o.call; let ok = true; \
         for (let i = 0; i < 9; i++) { const f = function () {}, a = () => 1; \
         ok &&= name(f) === 'f' && call(f) === Function.prototype.call && name(a) === 'a'; f.prototype; \
         ok &&= name(f) === 'f' && call(f) === Function.prototype.call; } ok",
        // Through an object whose prototype the function is.
        "const get = o => o.prototype; let ok = true; \
         for (let i = 0; i < 9; i++) { const f = function () {}, o = Object.create(f), p = Object.create(() => 1); \
         ok &&= get(p) === undefined && get(o).constructor === f && get(o) === f.prototype; } ok",
    ];
    all_hold(&rows);
    SWITCHED_OFF.set(true);
    all_hold(&rows);
    SWITCHED_OFF.set(false);
}

/// The object belongs to the realm of the function, whoever asks for it.
#[test]
fn a_function_of_another_realm() {
    let context = &mut Context::default();
    let other = context.create_realm().expect("a realm");
    let old = context.enter_realm(other.clone());
    let function = value_of(context, "(function () {})");
    context.enter_realm(old);

    context
        .register_global_property(js_string!("f"), function, Attribute::all())
        .expect("a new property");
    let prototype = value_of(context, "Object.getPrototypeOf(f.prototype)");
    let objects = other.intrinsics().constructors().object().prototype();
    assert_eq!(prototype, objects.into());
}

/// What the host does without the internal methods.
#[test]
fn the_host_sees_it_too() {
    let context = &mut Context::default();
    let late = |context: &mut Context| {
        let function = value_of(context, "(function g() {})")
            .as_object()
            .expect("a function");
        assert!(is_late(&function));
        function
    };

    let function = late(context);
    function.insert_property(
        js_string!("own"),
        PropertyDescriptor::builder()
            .value(1)
            .writable(true)
            .enumerable(true)
            .configurable(true)
            .build(),
    );
    let keys = function.own_property_keys(context).expect("the keys");
    let last = [PROTOTYPE, js_string!("own")].map(PropertyKey::from);
    assert_eq!(keys[2..], last);

    let function = JsValue::from(late(context));
    let text = function.display_obj(false);
    assert!(text.contains("prototype"), "{text}");

    // The function is the `constructor` of the object: a circle, which JSON does not have.
    let function = JsValue::from(late(context));
    let error = function.to_json(context).expect_err("a circle");
    assert!(error.to_string().contains("cyclic"), "{error}");

    // Another `[[Prototype]]` changes the shape and makes nothing.
    let function = late(context);
    function.set_prototype(None);
    assert!(is_late(&function));
    let keys = function.own_property_keys(context).expect("the keys");
    assert_eq!(keys.len(), 3);
    let prototype = function.get(PROTOTYPE, context).expect("no getter");
    let constructor = prototype
        .as_object()
        .expect("an object")
        .get(js_string!("constructor"), context)
        .expect("no getter");
    assert_eq!(constructor, function.into());
}
