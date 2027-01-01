use std::cell::{Cell, RefCell};
use std::rc::Rc;

use boa_gc::{Finalize, Trace};

use super::{LateNames, defer};
use crate::{
    Context, JsData, JsObject, JsResult, JsString, JsValue, Source,
    context::{HostHooks, intrinsics::Intrinsics},
    js_string,
    object::host::{self, Exotic, HostExotic},
    property::{Attribute, PropertyDescriptor, PropertyKey},
};

/// What waits: `first` is 1, `second` is 2, `pair` is 3 and brings `other`, which is 4. `hidden` waits too, and the host
/// finds that the object is not to have it.
const NAMES: [(&str, i32); 5] = [
    ("first", 1),
    ("second", 2),
    ("pair", 3),
    ("other", 4),
    ("hidden", 0),
];

#[derive(Trace, Finalize, JsData)]
struct Names {
    #[unsafe_ignore_trace]
    waiting: RefCell<Vec<&'static str>>,
    /// How often the host was asked for a name.
    #[unsafe_ignore_trace]
    asked: Cell<usize>,
}

impl Names {
    fn new() -> Self {
        Self {
            waiting: RefCell::new(NAMES.iter().map(|(name, _)| *name).collect()),
            asked: Cell::new(0),
        }
    }

    fn take(object: &JsObject, name: &str) -> bool {
        let names = object.downcast_ref::<Self>().expect("the data");
        let mut waiting = names.waiting.borrow_mut();
        let place = waiting.iter().position(|waits| *waits == name);
        place.map(|place| waiting.remove(place)).is_some()
    }
}

fn hidden(value: i32) -> PropertyDescriptor {
    PropertyDescriptor::builder()
        .value(value)
        .writable(true)
        .enumerable(false)
        .configurable(true)
        .build()
}

impl LateNames for Names {
    fn is_waiting(object: &JsObject, name: &JsString) -> bool {
        let names = object.downcast_ref::<Self>().expect("the data");
        names.asked.set(names.asked.get() + 1);
        let waiting = names.waiting.borrow();
        waiting.iter().any(|waits| *name == **waits)
    }

    fn make(object: &JsObject, name: &JsString, context: &mut Context) {
        let name = name.to_std_string_escaped();
        let all: &[&str] = match name.as_str() {
            "pair" | "other" => &["pair", "other"],
            _ => &[&name],
        };
        for name in all {
            assert!(Self::take(object, name), "{name} is made once");
            let (_, value) = NAMES.iter().find(|row| row.0 == *name).expect("a name");
            if *name != "hidden" {
                object
                    .define_property_or_throw(js_string!(*name), hidden(*value), context)
                    .expect("the object takes the property");
            }
        }
    }

    fn waiting(object: &JsObject, _: &mut Context) -> Vec<JsString> {
        Self::take(object, "hidden");
        let names = object.downcast_ref::<Self>().expect("the data");
        let waiting = names.waiting.borrow();
        waiting.iter().map(|name| js_string!(*name)).collect()
    }
}

fn late_object(context: &Context) -> JsObject {
    let prototype = context.intrinsics().constructors().object().prototype();
    // With a shape that the objects share as long as `defer` lets them.
    JsObject::from_proto_and_data_with_shared_shape(
        context.root_shape(),
        prototype,
        Names::new(),
    )
    .upcast()
}

/// A context with the globals `late`, whose names wait, `again`, which is one more, and `eager`, which has them all.
fn context() -> (Context, JsObject) {
    let mut context = Context::default();
    let late = late_object(&context);
    let again = late_object(&context);
    let eager = late_object(&context);
    for object in [&late, &again, &eager] {
        let there = PropertyDescriptor::builder()
            .value(9)
            .writable(true)
            .enumerable(true)
            .configurable(true);
        object.insert_property(js_string!("there"), there);
    }
    for (name, value) in NAMES {
        if name != "hidden" {
            eager.insert_property(js_string!(name), hidden(value));
        }
    }
    defer::<Names>(&late);
    defer::<Names>(&again);
    for (name, value) in [("late", &late), ("again", &again), ("eager", &eager)] {
        context
            .register_global_property(js_string!(name), value.clone(), Attribute::all())
            .expect("a new global");
    }
    (context, late)
}

/// The names of `NAMES` that the object stores.
fn made(object: &JsObject) -> Vec<&'static str> {
    let object = object.borrow();
    NAMES
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| object.properties().contains_key(&js_string!(*name).into()))
        .collect()
}

fn run(context: &mut Context, script: &str) -> String {
    match context.eval(Source::from_bytes(script)) {
        Ok(value) => value
            .to_string(context)
            .expect("a text")
            .to_std_string_escaped(),
        Err(error) => format!("threw {error}"),
    }
}

/// Runs `script` with `o` as the object whose names wait and as the one that has them, and compares.
#[track_caller]
fn same(script: &str) {
    let [late, eager] = ["late", "eager"].map(|name| {
        run(
            &mut context().0,
            &format!(
                "var o = {name}; var all = (o) => Object.getOwnPropertyNames(o).sort().join();\n{script}"
            ),
        )
    });
    assert_eq!(late, eager, "{script}");
    assert!(!late.starts_with("threw SyntaxError"), "{script}: {late}");
}

#[test]
fn a_script_cannot_tell() {
    for script in [
        // `[[Get]]`, `[[HasProperty]]`, `[[GetOwnProperty]]`
        "o.first",
        "o['sec' + 'ond']",
        "o.missing",
        "o.hidden",
        "Reflect.get(o, 'first', {})",
        "'first' in o",
        "'hidden' in o",
        "'missing' in o",
        "Object.hasOwn(o, 'first')",
        "JSON.stringify(Object.getOwnPropertyDescriptor(o, 'first'))",
        "JSON.stringify(Object.getOwnPropertyDescriptors(o).other)",
        "o.propertyIsEnumerable('first')",
        "with (o) { first + second }",
        "with (o) { typeof hidden }",
        // `[[Set]]`
        "o.first = 7; JSON.stringify(Object.getOwnPropertyDescriptor(o, 'first')) + all(o)",
        "o.fresh = 7; JSON.stringify(Object.getOwnPropertyDescriptor(o, 'fresh')) + all(o)",
        "o.hidden = 7; JSON.stringify(Object.getOwnPropertyDescriptor(o, 'hidden')) + all(o)",
        "Reflect.set(o, 'first', 7, {}) + ':' + o.first",
        "var r = {}; Reflect.set(o, 'first', 7, r); r.first + ':' + o.first",
        "Reflect.set({}, 'first', 7, o) + JSON.stringify(Object.getOwnPropertyDescriptor(o, 'first'))",
        "o.first += 7; o.first",
        // `[[DefineOwnProperty]]`
        "Object.defineProperty(o, 'first', { value: 7 }); JSON.stringify(Object.getOwnPropertyDescriptor(o, 'first'))",
        "Object.defineProperty(o, 'fresh', { value: 7 }); JSON.stringify(Object.getOwnPropertyDescriptor(o, 'fresh'))",
        "Object.defineProperty(o, 'first', { get() { return 8 } }); o.first + all(o)",
        "Object.defineProperty(o, 'first', { enumerable: true }); Object.keys(o).join()",
        // `[[Delete]]`
        "delete o.first; ('first' in o) + all(o)",
        "delete o.first; o.first = 5; JSON.stringify(Object.getOwnPropertyDescriptor(o, 'first'))",
        "(delete o.missing) + all(o)",
        // `[[OwnPropertyKeys]]` and who uses it
        "all(o)",
        "Object.getOwnPropertyNames(o).join()",
        "o[Symbol.iterator] = 1; o[3] = 1; Reflect.ownKeys(o).map(String).join()",
        "o.first; all(o)",
        "Object.keys(o).join()",
        "Object.entries(o).join()",
        "JSON.stringify(o) + JSON.stringify({ ...o }) + JSON.stringify(Object.assign({}, o))",
        "var { there, ...rest } = o; JSON.stringify(rest)",
        "var n = []; for (var k in o) n.push(k); n.join()",
        "var n = []; for (var k in { a: 1, __proto__: o }) n.push(k); n.join()",
        "try { Object.defineProperties({}, o) } catch (e) { e.name }",
        // `[[PreventExtensions]]`
        "Object.preventExtensions(o); all(o) + o.first + o.other",
        "Object.freeze(o); o.first = 7; Object.isFrozen(o) + all(o) + o.first",
        "Object.seal(o); (delete o.first) + ':' + Object.isSealed(o) + o.first",
        "Object.isExtensible(o) + ':' + Object.isFrozen(o)",
        // The prototype
        "Object.setPrototypeOf(o, { first: 'p', deep: 'q' }); o.first + o.deep + o.second",
        "Object.getPrototypeOf(o) === Object.prototype",
        // Objects below it
        "var b = Object.create(o); b.first + ':' + ('second' in b) + Object.keys(b).join()",
        "var b = Object.create(o); b.first = 7; b.first + ':' + o.first + Object.keys(b).join()",
        "class A { m() { return super.first } n() { super.second = 5; return this.second + o.second } } \
         Object.setPrototypeOf(A.prototype, o); new A().m() + ':' + new A().n()",
        "new Proxy(o, {}).first + Object.keys(new Proxy(o, {})).join()",
    ] {
        same(script);
    }
}

#[test]
fn only_what_is_named_is_made() {
    for (script, expected) in [
        (
            "late.there; late.missing; late.there = 3; late.fresh = 3",
            &[][..],
        ),
        (
            "Object.getPrototypeOf(late); Object.isExtensible(late)",
            &[],
        ),
        ("late.first", &["first"]),
        ("late.first = 7", &["first"]),
        ("'second' in late", &["second"]),
        ("late.pair", &["pair", "other"]),
        ("late.hidden", &[]),
        ("delete late.first", &[]),
        ("Object.create(late).second", &["second"]),
        ("Object.getOwnPropertyNames(late)", &[]),
        ("Reflect.ownKeys(late)", &[]),
        (
            "Object.keys(late); Object.values(late); Object.entries(late)",
            &[],
        ),
        ("JSON.stringify(late)", &[]),
        ("({ ...late })", &[]),
        ("var { there, ...rest } = late;", &[]),
        ("Object.assign({}, late)", &[]),
        ("Object.defineProperties({}, { ...late, there: {} })", &[]),
        ("for (var k in late);", &[]),
        ("for (var k in Object.create(late));", &[]),
        (
            "Object.preventExtensions(late)",
            &["first", "second", "pair", "other"],
        ),
    ] {
        let (mut context, late) = context();
        let result = run(&mut context, script);
        assert!(!result.starts_with("threw"), "{script}: {result}");
        assert_eq!(made(&late), expected, "{script}");
    }
}

#[test]
fn properties_as_a_map_of_descriptors_are_not_made() {
    let (mut context, late) = context();
    run(
        &mut context,
        "late.there = {}; Object.defineProperties({}, late)",
    );
    assert_eq!(made(&late), [""; 0]);
}

/// A name that waits hides an enumerable one of a prototype, as the property would.
#[test]
fn a_waiting_name_hides_that_of_a_prototype() {
    for above in ["o", "Object.create(o)", "{ a: 1, __proto__: o }"] {
        same(&format!(
            "Object.setPrototypeOf(o, {{ first: 1, deep: 2, hidden: 3 }});
             var n = []; for (var k in {above}) n.push(k); n.join()"
        ));
    }
}

#[test]
fn what_an_inline_cache_saw_missing_is_found_when_it_waits() {
    // `late` has lost the name, so the place in the code learns that the prototype has it. `again` has the same
    // prototype and the same properties, and its name waits.
    let (mut context, _) = context();
    let result = run(
        &mut context,
        "var above = { first: 'above' };
         Object.setPrototypeOf(late, above);
         Object.setPrototypeOf(again, above);
         delete late.first;
         function read(o) { return o.first; }
         for (var i = 0; i < 20; i++) read(late);
         read(late) + ':' + read(again) + ':' + read(late)",
    );
    assert_eq!(result, "above:1:above");

    // The other way round, and the name comes back.
    same(
        "Object.setPrototypeOf(o, { first: 'above' });
         function read(o) { return o.first; }
         var out = [];
         for (var i = 0; i < 20; i++) {
             out.push(read(o));
             if (i == 5) delete o.first;
             if (i == 10) o.first = 'new';
         }
         out.join()",
    );

    // Writes and reads at one place, of names that are missing, waiting and there.
    same(
        "function read(o) { return [o.first, o.missing, o.hidden, o.there].join(); }
         function write(o, v) { o.second = v; o.missing = v; }
         var below = Object.create(o), out = [];
         for (var i = 0; i < 10; i++) { out.push(read(below), read(o)); write(below, i); write(o, i); }
         out.join()",
    );
}

/// With a text as the key another cache remembers the place.
#[test]
fn a_computed_name_is_found_when_it_waits() {
    same(
        "var out = [];
         for (var i = 0; i < 20; i++)
             for (var k of ['missing', 'first', 'there', 'hidden']) {
                 out.push(o[k], Object.create(o)[k]);
                 if (i == 7) o[k] = k;
             }
         out.join()",
    );
}

/// The answer of the host is the dear part of a look-up that finds nothing.
#[test]
fn the_host_is_asked_once_for_a_look_up() {
    for script in [
        "late.missing",
        "'missing' in late",
        "typeof late.valueOf",
        "Object.defineProperty(late, 'fresh', { value: 1 }); 0",
        "late.there = 4",
        "Object.hasOwn(late, 'missing')",
    ] {
        let (mut context, late) = context();
        run(&mut context, script);
        let names = late.downcast_ref::<Names>().expect("the data");
        assert_eq!(names.asked.get(), 1, "{script}");
    }
}

struct Hooks;

impl HostHooks for Hooks {
    fn create_global_object(&self, intrinsics: &Intrinsics) -> JsObject {
        JsObject::from_proto_and_data(intrinsics.constructors().object().prototype(), Names::new())
            .upcast()
    }
}

/// The names of a global object are those of variables too.
#[test]
fn names_of_the_global_object() {
    for (script, expected) in [
        ("first", "1"),
        ("typeof second", "number"),
        ("typeof hidden", "undefined"),
        ("hidden", "threw ReferenceError: hidden is not defined"),
        ("missing", "threw ReferenceError: missing is not defined"),
        ("first = 7; first + ':' + globalThis.first", "7:7"),
        ("'use strict'; first = 7; first", "7"),
        (
            "'use strict'; hidden = 7",
            "threw ReferenceError: cannot assign to uninitialized global property `hidden`",
        ),
        ("var first; first", "1"),
        (
            "var first = 7; first + ':' + Object.keys(globalThis).includes('first')",
            "7:false",
        ),
        (
            "function first() {} typeof first + ':' + Object.keys(globalThis).includes('first')",
            "function:true",
        ),
        ("let first = 8; first + ':' + globalThis.first", "8:1"),
        ("delete globalThis.first; typeof first", "undefined"),
        ("(0, eval)('var second; second')", "2"),
        ("pair + other", "7"),
        (
            "function read() { return typeof first } var out = []; \
             for (var i = 0; i < 9; i++) { out.push(read()); if (i == 4) delete globalThis.first; } out.join()",
            "number,number,number,number,number,undefined,undefined,undefined,undefined",
        ),
    ] {
        let mut context = Context::builder()
            .host_hooks(Rc::new(Hooks))
            .build()
            .expect("a context");
        defer::<Names>(&context.global_object());
        let result = run(&mut context, script);
        if let Some(name) = expected.strip_prefix("threw ") {
            let kind = name.split(':').next().expect("a kind");
            assert!(
                result.starts_with(&format!("threw {kind}")),
                "{script}: {result}"
            );
        } else {
            assert_eq!(result, expected, "{script}");
        }
    }
}

/// Stands in front of another object, as the proxy of a window does.
#[derive(Trace, Finalize)]
struct InFront(JsObject);

impl InFront {
    fn behind(object: &JsObject) -> JsObject {
        let data = object.downcast_ref::<Exotic<Self>>().expect("the data");
        data.host().0.clone()
    }
}

impl HostExotic for InFront {
    fn get_own_property(
        object: &JsObject,
        key: &PropertyKey,
        context: &mut Context,
    ) -> JsResult<Option<PropertyDescriptor>> {
        host::get_own_property(&Self::behind(object), key, context)
    }

    fn own_property_keys(object: &JsObject, context: &mut Context) -> JsResult<Vec<PropertyKey>> {
        host::own_property_keys(&Self::behind(object), context)
    }

    fn is_late_name(object: &JsObject, key: &PropertyKey) -> bool {
        host::is_late_name(&Self::behind(object), key)
    }
}

#[test]
fn an_object_in_front_passes_the_question_on() {
    let (mut context, late) = context();
    let front = Exotic::object(None, InFront(late.clone()));
    context
        .register_global_property(js_string!("front"), front, Attribute::all())
        .expect("a new global");
    let listed = run(
        &mut context,
        "var n = []; for (var k in front) n.push(k);
         [n, Object.keys(front), JSON.stringify(front), Object.getOwnPropertyNames(front)].join()",
    );
    assert_eq!(
        listed,
        "there,there,{\"there\":9},there,first,second,pair,other"
    );
    assert_eq!(made(&late), [""; 0]);
    assert_eq!(run(&mut context, "front.second"), "2");
    assert_eq!(made(&late), ["second"]);
}

#[test]
fn survives_a_collection() {
    let (mut context, late) = context();
    boa_gc::force_collect();
    assert_eq!(run(&mut context, "late.first + late.there"), "10");
    assert_eq!(made(&late), ["first"]);
}

#[test]
#[should_panic(expected = "the names can be defined")]
fn an_object_that_takes_no_property_is_refused() {
    let (mut context, _) = context();
    let object = late_object(&context);
    object
        .set_integrity_level(crate::object::IntegrityLevel::Frozen, &mut context)
        .expect("it is frozen");
    defer::<Names>(&object);
}

#[test]
#[should_panic(expected = "an object with late names is an ordinary one")]
fn an_object_with_other_methods_is_refused() {
    let (context, _) = context();
    defer::<Names>(&context.intrinsics().constructors().array().prototype());
}

#[test]
fn the_values_are_those_of_an_object_that_has_them() {
    let (mut context, late) = context();
    for (name, value) in NAMES.iter().filter(|(name, _)| *name != "hidden") {
        let got = late
            .get(js_string!(*name), &mut context)
            .expect("it is read");
        assert_eq!(got, JsValue::from(*value));
    }
}
