//! A realm that nothing uses any more is collected while its context lives.

use boa_gc::{WeakGc, force_collect};

use crate::{Context, JsValue, Source, js_string, object::ErasedVTableObject, property::Attribute};

/// Uses many kinds of objects, so that their prototypes get into the transitions of shapes.
const SCRIPT: &str = r"
    var object = { a: 1, b: 2 };
    Object.defineProperty(object, 'a', { enumerable: false });
    delete object.b;
    var list = [1, 2, 3].map(x => ({ x }));
    class Base { constructor() { this.base = 1; } method() { return this.base; } }
    class Derived extends Base { constructor() { super(); this.derived = 2; } }
    var derived = new Derived();
    derived.method();
    function Old() { this.old = 1; }
    var old = new Old();
    var child = Object.create(old);
    child.own = 1;
    var moved = { p: 1 };
    Object.setPrototypeOf(moved, Base.prototype);
    var bare = Object.create(null);
    bare.p = 1;
    function* generate() { yield 1; }
    var iterator = generate();
    iterator.next();
    async function later() { await 1; return object; }
    var promise = later().then(x => x);
    async function* stream() { yield 1; }
    stream().next();
    var map = new Map([[object, list]]);
    var weak = new WeakMap([[object, list]]);
    var ref = new WeakRef(object);
    var error = new RangeError('no');
    var regexp = /a(?<b>.)/g.exec('ab');
    var proxy = new Proxy({}, {});
    var bound = Old.bind(null);
    var typed = new Uint8Array(4);
    var evaluated = eval('({ e: 1 })');
    var made = new Function('return { f: 1 }')();
    var parsed = JSON.parse('{ \u0022j\u0022: [1] }');
    var tag = (s => s)`t`;
    var many = {};
    for (let i = 0; i < 1100; i++) many['p' + i] = i;
    var big = 1n.toString() + (1.5).toFixed(1) + 'x'.toUpperCase() + true.toString();
    (function () { return arguments; })(1);
";

/// Makes a realm, runs `script` in it and returns a weak pointer to its global object. When
/// `keep` is set, the realm that was current gets `object` of the new one as `name`.
fn frame(context: &mut Context, script: &str, keep: Option<&str>) -> WeakGc<ErasedVTableObject> {
    let realm = context.create_realm().unwrap();
    let outer = context.enter_realm(realm);
    context.eval(Source::from_bytes(script)).unwrap();
    context.run_jobs().unwrap();
    let global = context.realm().global_object().clone();
    let value = keep.map(|_| context.eval(Source::from_bytes("derived")).unwrap());
    context.enter_realm(outer);
    if let Some((name, value)) = keep.zip(value) {
        context
            .register_global_property(js_string!(name), value, Attribute::all())
            .unwrap();
    }
    WeakGc::new(global.inner())
}

fn alive(globals: &[WeakGc<ErasedVTableObject>]) -> usize {
    globals.iter().filter(|g| g.is_upgradable()).count()
}

fn collect(context: &mut Context) {
    context.clear_kept_objects();
    force_collect();
    force_collect();
}

#[test]
fn a_realm_that_nothing_uses_is_collected() {
    let context = &mut Context::default();
    let globals: Vec<_> = (0..300).map(|_| frame(context, "", None)).collect();
    collect(context);
    assert_eq!(alive(&globals), 0);
}

#[test]
fn a_realm_whose_objects_were_used_is_collected() {
    let context = &mut Context::default();
    let globals: Vec<_> = (0..20).map(|_| frame(context, SCRIPT, None)).collect();
    collect(context);
    assert_eq!(alive(&globals), 0);
}

/// Every service of `Intl` is used, and only the realm itself holds what it gave.
#[cfg(feature = "intl_bundled")]
#[test]
fn a_realm_that_used_intl_is_collected() {
    let context = &mut Context::default();
    for script in [
        "var f = new Intl.DateTimeFormat('en-US'); f.format(0);",
        "new Intl.DateTimeFormat('en-US').format(0);",
        "var f = new Intl.DateTimeFormat('en-US'); f.resolvedOptions();",
        "var f = new Intl.DateTimeFormat('en-US'); f.format(0); f.resolvedOptions();",
        "new Date(0).toLocaleDateString('en-US');",
        "var f = new Intl.NumberFormat('en-US'); f.format(1); f.resolvedOptions();",
        "var f = new Intl.Collator('en-US'); f.compare('a', 'b'); f.resolvedOptions();",
        "var f = new Intl.ListFormat('en-US'); f.format(['a', 'b']); f.resolvedOptions();",
        "var f = new Intl.PluralRules('en-US'); f.select(1); f.resolvedOptions();",
        "var f = new Intl.RelativeTimeFormat('en-US'); f.format(1, 'day'); f.resolvedOptions();",
        "var f = new Intl.DisplayNames('en-US', { type: 'region' }); f.of('US'); f.resolvedOptions();",
        "var f = new Intl.DurationFormat('en-US'); f.format({ hours: 1 }); f.resolvedOptions();",
        "var f = new Intl.Segmenter('en-US'); var s = [...f.segment('a b')]; f.resolvedOptions();",
    ] {
        let globals: Vec<_> = (0..5).map(|_| frame(context, script, None)).collect();
        collect(context);
        assert_eq!(alive(&globals), 0, "{script}");
    }
}

/// A date format that is alive keeps the function that it gave through a collection.
#[cfg(feature = "intl_bundled")]
#[test]
fn a_date_format_keeps_what_it_gave() {
    let context = &mut Context::default();
    context
        .eval(Source::from_bytes(
            "var f = new Intl.DateTimeFormat('en-US', { timeZone: 'UTC' });
             f.format.mark = 1;
             f.resolvedOptions();",
        ))
        .unwrap();
    collect(context);
    let kept = context
        .eval(Source::from_bytes(
            "f.format.mark === 1 && f.format(0) === '1/1/1970'
             && f.resolvedOptions().timeZone === 'UTC'",
        ))
        .unwrap();
    assert_eq!(kept, JsValue::new(true));
}

#[test]
fn a_realm_is_collected_after_another_let_go_of_its_object() {
    let context = &mut Context::default();
    let globals = [frame(context, SCRIPT, Some("theirs"))];
    let used = context
        .eval(Source::from_bytes(
            "var mine = Object.create(theirs); mine.q = 1; theirs.method() + mine.method()",
        ))
        .unwrap();
    assert_eq!(used, JsValue::new(2));
    collect(context);
    assert_eq!(alive(&globals), 1, "an object of the frame is still held");

    context
        .eval(Source::from_bytes("theirs = mine = undefined"))
        .unwrap();
    collect(context);
    assert_eq!(alive(&globals), 0);
}

#[test]
fn a_prototype_keeps_its_shape_while_objects_use_it() {
    let context = &mut Context::default();
    context
        .eval(Source::from_bytes(
            "var proto = {}; var a = Object.create(proto);",
        ))
        .unwrap();
    collect(context);
    context
        .eval(Source::from_bytes("var b = Object.create(proto);"))
        .unwrap();
    let shape = |context: &mut Context, name: &str| {
        let value = context.eval(Source::from_bytes(name)).unwrap();
        value.as_object().unwrap().borrow().shape().to_addr_usize()
    };
    assert_eq!(shape(context, "a"), shape(context, "b"));
}
