//! Objects whose internal methods the host writes (`boa_engine::object::host`).
#![allow(unused_crate_dependencies)]

use std::cell::Cell;

use boa_engine::object::host::{self, Exotic, HostExotic};
use boa_engine::property::{Attribute, PropertyDescriptor, PropertyKey};
use boa_engine::{Context, JsNativeError, JsObject, JsResult, JsValue, Source, js_string};
use boa_gc::{Finalize, Trace};

/// Counts its reads and writes. It stores what script defines, and answers a read of `x` with its count.
#[derive(Trace, Finalize, Default)]
struct Counted {
    #[unsafe_ignore_trace]
    gets: Cell<i32>,
    #[unsafe_ignore_trace]
    sets: Cell<i32>,
}

impl HostExotic for Counted {
    fn get(
        object: &JsObject,
        key: &PropertyKey,
        receiver: JsValue,
        context: &mut Context,
    ) -> JsResult<JsValue> {
        if *key == PropertyKey::from(js_string!("x")) || matches!(key, PropertyKey::Index(_)) {
            let data = object.downcast_ref::<Exotic<Self>>().expect("its data");
            data.host().gets.set(data.host().gets.get() + 1);
            return Ok(data.host().gets.get().into());
        }
        // What is stored answers the rest.
        let stored = host::get_own_property(object, key, context)?;
        match stored {
            Some(descriptor) => Ok(descriptor.value().cloned().unwrap_or_default()),
            None => match host::get_prototype_of(object, context)? {
                Some(prototype) => host::get(&prototype, key, receiver, context),
                None => Ok(JsValue::undefined()),
            },
        }
    }

    fn set(
        object: &JsObject,
        key: PropertyKey,
        value: JsValue,
        _receiver: JsValue,
        context: &mut Context,
    ) -> JsResult<bool> {
        {
            let data = object.downcast_ref::<Exotic<Self>>().expect("its data");
            data.host().sets.set(data.host().sets.get() + 1);
        }
        let descriptor = PropertyDescriptor::builder()
            .value(value)
            .writable(true)
            .enumerable(true)
            .configurable(true)
            .build();
        host::define_own_property(object, &key, descriptor, context)
    }
}

/// Answers what no proxy of an ordinary object may: a property that is not configurable and not stored, no
/// prototype, and a refusal of `preventExtensions`.
#[derive(Trace, Finalize)]
struct Willful;

impl HostExotic for Willful {
    fn get_prototype_of(_: &JsObject, _: &mut Context) -> JsResult<Option<JsObject>> {
        Ok(None)
    }

    fn set_prototype_of(
        _: &JsObject,
        prototype: Option<JsObject>,
        _: &mut Context,
    ) -> JsResult<bool> {
        Ok(prototype.is_none())
    }

    fn prevent_extensions(_: &JsObject, _: &mut Context) -> JsResult<bool> {
        Ok(false)
    }

    fn get_own_property(
        _: &JsObject,
        key: &PropertyKey,
        _: &mut Context,
    ) -> JsResult<Option<PropertyDescriptor>> {
        if *key != PropertyKey::from(js_string!("fixed")) {
            return Err(JsNativeError::typ().with_message("not for you").into());
        }
        Ok(Some(
            PropertyDescriptor::builder()
                .value(7)
                .writable(false)
                .enumerable(true)
                .configurable(false)
                .build(),
        ))
    }

    fn define_own_property(
        _: &JsObject,
        _: &PropertyKey,
        _: PropertyDescriptor,
        _: &mut Context,
    ) -> JsResult<bool> {
        Ok(false)
    }

    fn delete(_: &JsObject, _: &PropertyKey, _: &mut Context) -> JsResult<bool> {
        Ok(false)
    }

    fn own_property_keys(_: &JsObject, _: &mut Context) -> JsResult<Vec<PropertyKey>> {
        Ok(vec![PropertyKey::from(js_string!("fixed"))])
    }
}

/// Says whose global object is current when it is read.
#[derive(Trace, Finalize)]
struct WhoAsks;

impl HostExotic for WhoAsks {
    fn get(_: &JsObject, _: &PropertyKey, _: JsValue, context: &mut Context) -> JsResult<JsValue> {
        Ok(context.global_object().into())
    }
}

/// Asks itself for every property.
#[derive(Trace, Finalize)]
struct Endless;

impl HostExotic for Endless {
    fn get(
        object: &JsObject,
        key: &PropertyKey,
        receiver: JsValue,
        context: &mut Context,
    ) -> JsResult<JsValue> {
        host::get(object, key, receiver, context)
    }
}

/// Keeps its prototype in another object, as an object in front of a wrapper does, and says so if `ORDINARY`.
#[derive(Trace, Finalize)]
struct InFront<const ORDINARY: bool>(JsObject);

impl<const ORDINARY: bool> InFront<ORDINARY> {
    fn behind(object: &JsObject) -> JsObject {
        let data = object.downcast_ref::<Exotic<Self>>().expect("its data");
        data.host().0.clone()
    }
}

impl<const ORDINARY: bool> HostExotic for InFront<ORDINARY> {
    fn get_prototype_of(object: &JsObject, _: &mut Context) -> JsResult<Option<JsObject>> {
        Ok(Self::behind(object).prototype())
    }

    fn prototype_if_ordinary(object: &JsObject) -> Option<Option<JsObject>> {
        ORDINARY.then(|| Self::behind(object).prototype())
    }

    fn set_prototype_of(
        object: &JsObject,
        prototype: Option<JsObject>,
        context: &mut Context,
    ) -> JsResult<bool> {
        if host::would_make_a_circle(object, &prototype) {
            return Ok(false);
        }
        host::set_prototype_of(&Self::behind(object), prototype, context)
    }
}

/// Counts the writes that come to it, and does what an ordinary object does: the receiver gets the property.
#[derive(Trace, Finalize, Default)]
struct PassedOn {
    #[unsafe_ignore_trace]
    sets: Cell<i32>,
}

impl HostExotic for PassedOn {
    fn set(
        object: &JsObject,
        key: PropertyKey,
        value: JsValue,
        receiver: JsValue,
        context: &mut Context,
    ) -> JsResult<bool> {
        let data = object.downcast_ref::<Exotic<Self>>().expect("its data");
        data.host().sets.set(data.host().sets.get() + 1);
        let descriptor = PropertyDescriptor::builder()
            .value(value)
            .writable(true)
            .enumerable(true)
            .configurable(true)
            .build();
        let receiver = receiver.as_object().expect("the scripts write to objects");
        host::define_own_property(&receiver, &key, descriptor, context)
    }
}

fn register<T: HostExotic>(
    context: &mut Context,
    name: &str,
    prototype: Option<JsObject>,
    data: T,
) -> JsObject {
    let object = Exotic::object(prototype, data);
    context
        .register_global_property(js_string!(name), object.clone(), Attribute::all())
        .expect("the name is free");
    object
}

fn run(context: &mut Context, script: &str) {
    let result = context
        .eval(Source::from_bytes(script))
        .unwrap_or_else(|error| panic!("{script}: {error}"));
    assert_eq!(result, JsValue::from(true), "{script}");
}

/// Every read and write by script runs the host's method, also where the engine keeps what it found for an
/// ordinary object: the same site many times, an index, and through a chain of prototypes.
#[test]
fn no_answer_is_kept() {
    let context = &mut Context::default();
    let prototype = context.intrinsics().constructors().object().prototype();
    register(context, "host", Some(prototype), Counted::default());

    run(
        context,
        "Object.defineProperty(host, 'x', { value: -1, writable: true, configurable: true });
         Object.defineProperty(host, '0', { value: -1, writable: true, configurable: true });
         const read = o => o.x;
         read({ x: 0 });
         const seen = [];
         for (let i = 0; i < 4; i++) seen.push(read(host));
         for (let i = 0; i < 4; i++) seen.push(host[0]);
         const below = Object.create(host);
         for (let i = 0; i < 4; i++) seen.push(read(below));
         seen.join() === '1,2,3,4,5,6,7,8,9,10,11,12'",
    );
    run(
        context,
        "const write = (o, v) => { o.x = v; };
         for (let i = 0; i < 4; i++) write(host, i);
         Object.getOwnPropertyDescriptor(host, 'x').value === 3",
    );
    run(
        context,
        "for (let i = 0; i < 4; i++) host.toString; host.toString === Object.prototype.toString",
    );
    let host = context
        .global_object()
        .get(js_string!("host"), context)
        .expect("registered")
        .as_object()
        .expect("an object");
    let data = host.downcast_ref::<Exotic<Counted>>().expect("its data");
    assert_eq!(data.host().sets.get(), 4);
}

/// A read site that an ordinary object has warmed does not answer for a host's object with the same prototype.
#[test]
fn a_warm_read_site_asks_the_host() {
    let context = &mut Context::default();
    run(
        context,
        "var P = { x: 'P' };
         var read = o => o.x;
         [1, 2, 3, 4].every(() => read(Object.create(P)) === 'P')",
    );
    let prototype = context
        .global_object()
        .get(js_string!("P"), context)
        .expect("declared")
        .as_object();
    register(context, "host", prototype, Counted::default());
    run(context, "[1, 2, 3, 4].every(n => read(host) === n)");
}

/// The same for objects without a prototype, as a window's proxy and a `Location` are in the browser: the host is asked
/// at a place that has seen ordinary ones, and an ordinary one is not answered from what the host said.
#[test]
fn a_place_that_has_seen_objects_without_a_prototype_asks_the_host() {
    let context = &mut Context::default();
    register(context, "host", None, Counted::default());
    run(
        context,
        "const get = o => o.x, put = (o, v) => { o.x = v; }, has = o => 'x' in o, cut = o => delete o.x;
         const none = () => Object.create(null), own = () => ({ __proto__: null, x: 'own' });
         for (let i = 0; i < 3; i++) { get(none()); get(own()); put(none(), 1); put(own(), 1); has(none()); cut(own()); }
         const seen = [get(host), get(own()), get(host), get(none()), has(host)];
         put(host, 5); put(host, 6);
         seen.push(has(host), Object.getOwnPropertyDescriptor(host, 'x').value, get(host), cut(host), has(host));
         const late = none(); put(late, 7); seen.push(get(late), get(own()));
         seen.map(String).join() === '1,own,2,undefined,false,true,6,3,true,false,7,own'",
    );
    let host = context
        .global_object()
        .get(js_string!("host"), context)
        .expect("registered")
        .as_object()
        .expect("an object");
    let data = host.downcast_ref::<Exotic<Counted>>().expect("its data");
    assert_eq!(data.host().sets.get(), 2);
}

/// Nor is a member further up than a host's object kept, also when a getter has only now put the host's
/// object on the way to itself.
#[test]
fn a_host_object_on_the_way_is_asked() {
    let context = &mut Context::default();
    let prototype = context.intrinsics().constructors().object().prototype();
    register(context, "host", Some(prototype), Counted::default());
    run(
        context,
        "Object.prototype.x = 'top';
         var mid = Object.create({ get x() { Object.setPrototypeOf(mid, host); return 0; } });
         const below = Object.create(mid), read = () => below.x;
         [0, 1, 2, 3].every(n => read() === n)",
    );
}

/// Nor does a write site. The property is a setter of the prototype: that is the write which the engine keeps
/// for a shape that has no such property of its own.
#[test]
fn a_warm_write_site_asks_the_host() {
    let context = &mut Context::default();
    run(
        context,
        "var P = { set x(v) {} };
         var write = (o, v) => { o.x = v; };
         for (let i = 0; i < 4; i++) write(Object.create(P), i);
         true",
    );
    let prototype = context
        .global_object()
        .get(js_string!("P"), context)
        .expect("declared")
        .as_object();
    let host = register(context, "host", prototype, Counted::default());
    run(context, "for (let i = 0; i < 4; i++) write(host, i); true");
    let data = host.downcast_ref::<Exotic<Counted>>().expect("its data");
    assert_eq!(data.host().sets.get(), 4);
}

/// A write that adds a property asks a host's object further up each time, though the object below it looks afterwards
/// as if nobody had been asked: directly above, two higher, and put there after the place was warm.
#[test]
fn a_host_above_added_properties_is_asked() {
    let context = &mut Context::default();
    let host = register(context, "host", None, PassedOn::default());
    let sets = || {
        let data = host.downcast_ref::<Exotic<PassedOn>>().expect("its data");
        data.host().sets.get()
    };
    for (above, count) in [("host", 4), ("Object.create(Object.create(host))", 8)] {
        run(
            context,
            &format!(
                "{{ const p = {above}; const put = v => {{ const o = {{ __proto__: p }}; o.x = v; return Object.keys(o).join() + o.x; }};
                 put(1) === 'x1' && put(2) === 'x2' && put(3) === 'x3' && put(4) === 'x4' }}"
            ),
        );
        assert_eq!(sets(), count, "{above}");
    }
    run(
        context,
        "{ const mid = {}, p = { __proto__: mid };
         const put = v => { const o = { __proto__: p }; o.y = v; return Object.keys(o).join() + o.y; };
         const before = put(1) + put(2) + put(3); Object.setPrototypeOf(mid, host);
         before === 'y1y2y3' && put(4) === 'y4' && put(5) === 'y5' }",
    );
    assert_eq!(sets(), 10);
}

#[test]
fn the_invariants_are_the_hosts() {
    let context = &mut Context::default();
    register(context, "host", None, Willful);

    run(
        context,
        "const d = Object.getOwnPropertyDescriptor(host, 'fixed');
         d.value === 7 && !d.configurable && !d.writable",
    );
    run(context, "Object.getPrototypeOf(host) === null");
    run(
        context,
        "Reflect.setPrototypeOf(host, null) && !Reflect.setPrototypeOf(host, {})",
    );
    run(
        context,
        "!Reflect.preventExtensions(host) && Reflect.isExtensible(host)",
    );
    run(
        context,
        "!Reflect.defineProperty(host, 'a', { value: 1 }) && !delete host.fixed",
    );
    run(
        context,
        "Reflect.ownKeys(host).join() === 'fixed' && Object.keys(host).join() === 'fixed'",
    );
    run(context, "'fixed' in host && host.fixed === 7");
    run(
        context,
        "let n = []; for (const k in host) n.push(k); n.join() === 'fixed'",
    );
    run(
        context,
        "try { host.other; false } catch (e) { e instanceof TypeError }",
    );
    run(
        context,
        "try { 'other' in host; false } catch (e) { e instanceof TypeError }",
    );
}

/// The realm that is current in a method is the one of the script that asks, not one of the object.
#[test]
fn the_current_realm_is_the_askers() {
    let context = &mut Context::default();
    let object = register(context, "host", None, WhoAsks);
    run(context, "host.who === globalThis");

    let other = context.create_realm().expect("a realm");
    let first = context.enter_realm(other);
    context
        .register_global_property(js_string!("host"), object, Attribute::all())
        .expect("the name is free");
    run(context, "host.who === globalThis");
    let asks_there = context
        .eval(Source::from_bytes(
            "(function () { return host.who === globalThis; })",
        ))
        .expect("a function");
    context.enter_realm(first);

    context
        .register_global_property(js_string!("asksThere"), asks_there, Attribute::all())
        .expect("the name is free");
    run(context, "asksThere() && host.who === globalThis");
}

/// Has the elements 0 and 2 of a length of 3, and would answer a read of any.
#[derive(Trace, Finalize)]
struct Gapped;

impl HostExotic for Gapped {
    fn has_property(_: &JsObject, key: &PropertyKey, _: &mut Context) -> JsResult<bool> {
        Ok(matches!(key, PropertyKey::Index(index) if index.get() != 1))
    }

    fn get(_: &JsObject, key: &PropertyKey, _: JsValue, _: &mut Context) -> JsResult<JsValue> {
        Ok(if matches!(key, PropertyKey::Index(_)) {
            1
        } else {
            3
        }
        .into())
    }
}

/// A built-in that asks whether an element is there before it reads it asks the host both.
#[test]
fn a_read_of_what_may_be_missing_asks_has_property() {
    let context = &mut Context::default();
    register(context, "host", None, Gapped);
    run(
        context,
        "const seen = [];
         Array.prototype.forEach.call(host, (value, index) => seen.push(index));
         seen.join() === '0,2'",
    );
}

/// Has two elements and a `try_get` of its own, which finds only the first.
#[derive(Trace, Finalize)]
struct OwnTryGet;

impl HostExotic for OwnTryGet {
    fn get(_: &JsObject, _: &PropertyKey, _: JsValue, _: &mut Context) -> JsResult<JsValue> {
        Ok(2.into())
    }

    fn try_get(
        _: &JsObject,
        key: &PropertyKey,
        _: JsValue,
        _: &mut Context,
    ) -> JsResult<Option<JsValue>> {
        Ok(matches!(key, PropertyKey::Index(index) if index.get() == 0).then(|| 1.into()))
    }
}

#[test]
fn a_written_try_get_is_asked() {
    let context = &mut Context::default();
    register(context, "host", None, OwnTryGet);
    run(
        context,
        "const seen = [];
         Array.prototype.forEach.call(host, (value, index) => seen.push(index));
         typeof host === 'object' && seen.join() === '0'",
    );
}

#[test]
fn a_method_that_asks_itself_ends_in_an_error() {
    let context = &mut Context::default();
    register(context, "host", None, Endless);
    run(
        context,
        "try { host.x; false } catch (e) { e instanceof RangeError }",
    );
}

/// A chain of prototypes is followed through a host's object that says that its prototype is an ordinary one.
#[test]
fn a_circle_through_an_ordinary_prototype_is_refused() {
    let context = &mut Context::default();
    for name in ["front", "other"] {
        let behind = JsObject::with_null_proto();
        register(context, name, None, InFront::<true>(behind));
    }
    run(
        context,
        "Reflect.setPrototypeOf(front, null) && !Reflect.setPrototypeOf(front, front)",
    );
    run(
        context,
        "!Reflect.setPrototypeOf(front, Object.create(Object.create(front)))
            && Object.getPrototypeOf(front) === null",
    );
    // Through it, from an ordinary object, and through two of them.
    run(
        context,
        "var plain = {}; Reflect.setPrototypeOf(front, plain) && !Reflect.setPrototypeOf(plain, front)
            && !Reflect.setPrototypeOf(plain, Object.create(front))
            && Object.getPrototypeOf(plain) === Object.prototype",
    );
    run(
        context,
        "Reflect.setPrototypeOf(other, front) && !Reflect.setPrototypeOf(plain, other)
            && !Reflect.setPrototypeOf(front, other)",
    );
    // What makes no circle is taken, and what is taken away is no longer on the chain.
    run(
        context,
        "Reflect.setPrototypeOf(front, null) && Reflect.setPrototypeOf(plain, other)
            && Object.getPrototypeOf(plain) === other",
    );
}

/// As through a `Proxy`: the specification ends the look for a circle there.
#[test]
fn a_circle_through_another_prototype_is_taken() {
    let context = &mut Context::default();
    let behind = JsObject::with_null_proto();
    register(context, "front", None, InFront::<false>(behind));
    run(
        context,
        "var plain = {}; !Reflect.setPrototypeOf(front, front)
            && Reflect.setPrototypeOf(front, plain) && Reflect.setPrototypeOf(plain, front)",
    );
    run(
        context,
        "try { plain.missing; false } catch (e) { e instanceof RangeError }",
    );
}
