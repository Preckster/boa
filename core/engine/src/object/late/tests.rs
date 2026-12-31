use boa_gc::{Finalize, Trace};
use indoc::indoc;

use super::{LateProperties, defer, object};
use crate::{
    Context, JsObject, JsValue, Source, js_string,
    property::{Attribute, PropertyDescriptor},
};

#[derive(Trace, Finalize)]
struct Members;

impl LateProperties for Members {
    fn make(&self, object: &JsObject) {
        for (name, value) in [("first", 1), ("second", 2)] {
            object.insert_property(
                js_string!(name),
                PropertyDescriptor::builder()
                    .value(value)
                    .writable(true)
                    .enumerable(true)
                    .configurable(true),
            );
        }
    }
}

/// A context with the globals `late` and `eager`, which script must not be able to tell apart, and `count()`
/// that says how many properties `late` has made.
fn context() -> (Context, JsObject) {
    let mut context = Context::default();
    let prototype = context.intrinsics().constructors().object().prototype();
    let late = object(Some(prototype.clone()));
    let eager = object(Some(prototype));
    Members.make(&eager);
    for target in [&late, &eager] {
        target.insert_property(
            js_string!("there"),
            PropertyDescriptor::builder()
                .value(3)
                .writable(false)
                .enumerable(true)
                .configurable(true),
        );
    }
    defer(&late, Box::new(Members));
    for (name, value) in [("late", &late), ("eager", &eager)] {
        context
            .register_global_property(js_string!(name), value.clone(), Attribute::all())
            .expect("a new global");
    }
    (context, late)
}

fn made(object: &JsObject) -> bool {
    object
        .borrow()
        .properties()
        .contains_key(&js_string!("first").into())
}

/// Runs `script` with `o` as each of the two objects, on an object of its own, and compares.
fn same(script: &str) {
    let results: Vec<String> = ["late", "eager"]
        .into_iter()
        .map(|name| {
            let (mut context, _) = context();
            let source = format!("var o = {name};\n{script}");
            let value: JsValue = context
                .eval(Source::from_bytes(&source))
                .expect("the script runs");
            value
                .to_string(&mut context)
                .expect("a string")
                .to_std_string_escaped()
        })
        .collect();
    assert_eq!(results[0], results[1], "{script}");
}

#[test]
fn nothing_is_made_before_it_is_asked_for() {
    let (mut context, late) = context();
    context
        .eval(Source::from_bytes(
            "Object.getPrototypeOf(late); Object.isExtensible(late); var below = Object.create(late);",
        ))
        .expect("the script runs");
    assert!(!made(&late));
    context
        .eval(Source::from_bytes("below.first"))
        .expect("the script runs");
    assert!(made(&late));
}

#[test]
fn every_way_in_finds_the_properties() {
    for script in [
        "o.first",
        "o.missing",
        "'second' in o",
        "Object.keys(o).join()",
        "Object.getOwnPropertyNames(o).join()",
        "Reflect.ownKeys(o).join()",
        "JSON.stringify(o)",
        "JSON.stringify(Object.getOwnPropertyDescriptor(o, 'second'))",
        "o.first = 9; o.first + ':' + Object.keys(o).join()",
        "o.added = 9; Object.keys(o).join()",
        "Object.defineProperty(o, 'added', { value: 1, enumerable: true }); Object.keys(o).join()",
        "delete o.first; Object.keys(o).join()",
        "Object.freeze(o); Object.isFrozen(o) + ':' + Object.keys(o).join()",
        "Object.preventExtensions(o); Object.keys(o).join()",
        "var keys = []; for (var k in o) keys.push(k); keys.join()",
        "var keys = []; for (var k in Object.create(o)) keys.push(k); keys.join()",
        "Object.create(o).second",
        "var below = Object.create(o); below.first = 7; below.first + ':' + Object.keys(o).join()",
        "Reflect.get(o, 'first', {})",
        "Object.setPrototypeOf(o, null); Object.keys(o).join()",
    ] {
        same(script);
    }
}

#[test]
fn reads_and_writes_that_are_repeated_find_them() {
    same(indoc! {r"
        var below = Object.create(o);
        function read(x) { return x.second; }
        function write(x) { x.fresh = 1; return x.first; }
        var out = [];
        for (var i = 0; i < 10; i++) out.push(read(below), read(o), write(Object.create(below)));
        out.join()
    "});
}

#[test]
fn an_ordinary_object_to_the_host() {
    let (_context, late) = context();
    assert!(late.is_ordinary());
    // Listing without the internal methods, as the display of a value does.
    late.complete_properties();
    assert!(made(&late));
}

#[test]
fn survives_a_collection() {
    let (mut context, late) = context();
    boa_gc::force_collect();
    let value = context
        .eval(Source::from_bytes("late.first + late.there"))
        .expect("the script runs");
    assert_eq!(value, JsValue::from(4));
    assert!(made(&late));
}
