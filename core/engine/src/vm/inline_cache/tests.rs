use boa_gc::Gc;
use boa_parser::Source;

use crate::{
    Context, JsObject, JsResult, JsValue,
    builtins::{OrdinaryObject, function::OrdinaryFunction},
    js_string,
    object::{
        ObjectInitializer,
        internal_methods::InternalMethodPropertyContext,
        shape::{
            WeakShape,
            slot::{Slot, SlotAttributes},
            unique_shape::chains_epoch,
        },
    },
    property::{Attribute, PropertyDescriptor, PropertyKey},
    vm::{
        CodeBlock,
        inline_cache::{CacheEntry, Entries, Holder},
    },
};

#[test]
fn get_own_property_internal_method() {
    let context = &mut Context::default();

    let o = context
        .intrinsics()
        .templates()
        .ordinary_object()
        .create(OrdinaryObject, Vec::default());

    let property: PropertyKey = js_string!("prop").into();
    let value = 100;

    o.set(property.clone(), value, true, context)
        .expect("should not fail");

    let context = &mut InternalMethodPropertyContext::new(context);

    assert_eq!(context.slot().index, 0);
    assert_eq!(context.slot().attributes, SlotAttributes::empty());

    o.__get_own_property__(&property, context)
        .expect("should not fail");

    assert!(
        !context.slot().in_prototype(),
        "Since it's an owned property, the prototype bit should not be set"
    );

    assert!(
        context.slot().is_cacheable(),
        "Since it's an owned property, this should be cacheable"
    );

    let shape = o.borrow().shape().clone();

    let slot = shape.lookup(&property);

    assert!(slot.is_some(), "the property should be found in the object");

    let slot = slot.expect("the property should be found in the object");

    assert_eq!(context.slot().index, slot.index);
}

#[test]
fn get_internal_method() {
    let context = &mut Context::default();

    let o = context
        .intrinsics()
        .templates()
        .ordinary_object()
        .create(OrdinaryObject, Vec::default());

    let property: PropertyKey = js_string!("prop").into();
    let value = 100;

    o.set(property.clone(), value, true, context)
        .expect("should not fail");

    let context = &mut InternalMethodPropertyContext::new(context);

    assert_eq!(context.slot().index, 0);
    assert_eq!(context.slot().attributes, SlotAttributes::empty());

    o.__get__(&property, o.clone().into(), context)
        .expect("should not fail");

    assert!(
        !context.slot().in_prototype(),
        "Since it's an owned property, the prototype bit should not be set"
    );

    assert!(
        context.slot().is_cacheable(),
        "Since it's an owned property, this should be cacheable"
    );

    let shape = o.borrow().shape().clone();

    let slot = shape.lookup(&property);

    assert!(slot.is_some(), "the property should be found in the object");

    let slot = slot.expect("the property should be found in the object");

    assert_eq!(context.slot().index, slot.index);
}

#[test]
fn get_internal_method_in_prototype() {
    let context = &mut Context::default();

    let o = context
        .intrinsics()
        .templates()
        .ordinary_object()
        .create(OrdinaryObject, Vec::default());

    let property: PropertyKey = js_string!("prop").into();
    let value = 100;

    let prototype = context.intrinsics().constructors().object().prototype();

    prototype
        .set(property.clone(), value, true, context)
        .expect("should not fail");

    let context = &mut InternalMethodPropertyContext::new(context);

    assert_eq!(context.slot().index, 0);
    assert_eq!(context.slot().attributes, SlotAttributes::empty());

    o.__get__(&property, o.clone().into(), context)
        .expect("should not fail");

    assert!(
        context.slot().in_prototype(),
        "Since it's an prototype property, the prototype bit should not be set"
    );

    assert!(
        context.slot().is_cacheable(),
        "Since it's an prototype property, this should be cacheable"
    );

    let shape = prototype.borrow().shape().clone();

    let slot = shape.lookup(&property);

    assert!(slot.is_some(), "the property should be found in the object");

    let slot = slot.expect("the property should be found in the object");

    assert_eq!(context.slot().index, slot.index);
}

#[test]
fn define_own_property_internal_method_non_existent_property() {
    let context = &mut Context::default();

    let o = context
        .intrinsics()
        .templates()
        .ordinary_object()
        .create(OrdinaryObject, Vec::default());

    let property: PropertyKey = js_string!("prop").into();
    let value = 100;

    o.set(property.clone(), value, true, context)
        .expect("should not fail");

    let context = &mut InternalMethodPropertyContext::new(context);

    assert_eq!(context.slot().index, 0);
    assert_eq!(context.slot().attributes, SlotAttributes::empty());

    o.__define_own_property__(
        &property,
        PropertyDescriptor::builder()
            .value(value)
            .writable(true)
            .configurable(true)
            .enumerable(true)
            .build(),
        context,
    )
    .expect("should not fail");

    assert!(
        !context.slot().in_prototype(),
        "Since it's an owned property, the prototype bit should not be set"
    );

    assert!(
        context.slot().is_cacheable(),
        "Since it's an owned property, this should be cacheable"
    );

    let shape = o.borrow().shape().clone();

    let slot = shape.lookup(&property);

    assert!(slot.is_some(), "the property should be found in the object");

    let slot = slot.expect("the property should be found in the object");

    assert_eq!(context.slot().index, slot.index);
}

#[test]
fn define_own_property_internal_method_existing_property_property() {
    let context = &mut Context::default();

    let o = context
        .intrinsics()
        .templates()
        .ordinary_object()
        .create(OrdinaryObject, Vec::default());

    let property: PropertyKey = js_string!("prop").into();
    let value = 100;

    o.set(property.clone(), value, true, context)
        .expect("should not fail");

    o.__define_own_property__(
        &property,
        PropertyDescriptor::builder()
            .value(value)
            .writable(true)
            .configurable(true)
            .enumerable(true)
            .build(),
        &mut context.into(),
    )
    .expect("should not fail");

    let context = &mut InternalMethodPropertyContext::new(context);

    assert_eq!(context.slot().index, 0);
    assert_eq!(context.slot().attributes, SlotAttributes::empty());

    o.__define_own_property__(
        &property,
        PropertyDescriptor::builder()
            .value(value + 100)
            .writable(true)
            .configurable(true)
            .enumerable(true)
            .build(),
        context,
    )
    .expect("should not fail");

    assert!(
        !context.slot().in_prototype(),
        "Since it's an owned property, the prototype bit should not be set"
    );

    assert!(
        context.slot().is_cacheable(),
        "Since it's an owned property, this should be cacheable"
    );

    let shape = o.borrow().shape().clone();

    let slot = shape.lookup(&property);

    assert!(slot.is_some(), "the property should be found in the object");

    let slot = slot.expect("the property should be found in the object");

    assert_eq!(context.slot().index, slot.index);
}

#[test]
fn set_internal_method() {
    let context = &mut Context::default();

    let o = context
        .intrinsics()
        .templates()
        .ordinary_object()
        .create(OrdinaryObject, Vec::default());

    let property: PropertyKey = js_string!("prop").into();
    let value = 100;

    o.set(property.clone(), value, true, context)
        .expect("should not fail");

    let context = &mut InternalMethodPropertyContext::new(context);

    assert_eq!(context.slot().index, 0);
    assert_eq!(context.slot().attributes, SlotAttributes::empty());

    o.__set__(property.clone(), value.into(), o.clone().into(), context)
        .expect("should not fail");

    assert!(
        !context.slot().in_prototype(),
        "Since it's an owned property, the prototype bit should not be set"
    );

    assert!(
        context.slot().is_cacheable(),
        "Since it's an owned property, this should be cacheable"
    );

    let shape = o.borrow().shape().clone();

    let slot = shape.lookup(&property);

    assert!(slot.is_some(), "the property should be found in the object");

    let slot = slot.expect("the property should be found in the object");

    assert_eq!(context.slot().index, slot.index);
}

fn get_codeblock(value: &JsValue) -> Option<(JsObject, Gc<CodeBlock>)> {
    let object = value.as_object()?.clone();
    let code = object.downcast_ref::<OrdinaryFunction>()?.code.clone();

    Some((object, code))
}

#[test]
fn set_property_by_name_set_inline_cache_on_property_load() -> JsResult<()> {
    let context = &mut Context::default();
    let function = context.eval(Source::from_bytes("(function (o) { return o.test; })"))?;
    let (function, code) = get_codeblock(&function).unwrap();

    assert_eq!(code.ic.len(), 1);
    assert_eq!(code.ic[0].entries().len(), 0);

    let o = ObjectInitializer::new(context)
        .property(js_string!("test"), 0, Attribute::all())
        .build();
    let o_shape = o.borrow().shape().clone();

    function.call(&JsValue::undefined(), &[o.clone().into()], context)?;

    assert_eq!(code.ic[0].entries().len(), 1);
    assert_eq!(
        code.ic[0].entries()[0]
            .shape
            .upgrade()
            .unwrap()
            .to_addr_usize(),
        o_shape.to_addr_usize()
    );

    Ok(())
}

#[test]
fn a_setter_through_super_is_cached() -> JsResult<()> {
    let context = &mut Context::default();
    let function = context.eval(Source::from_bytes(
        "({ __proto__: { set x(v) {} }, m(v) { super.x = v; } }).m",
    ))?;
    let method = function.as_object().unwrap();
    let this: JsValue = ObjectInitializer::new(context).build().into();

    method.call(&this, &[1.into()], context)?;
    method.call(&this, &[2.into()], context)?;

    // The method is compiled at its first call, so its code is taken only now.
    let (_, code) = get_codeblock(&function).unwrap();

    // The second call finds the setter of the first, and adds no entry of its own.
    assert_eq!(code.ic.len(), 1);
    assert_eq!(code.ic[0].entries().len(), 1);

    Ok(())
}

#[test]
fn get_property_by_name_set_inline_cache_on_property_load() -> JsResult<()> {
    let context = &mut Context::default();
    let function = context.eval(Source::from_bytes("(function (o) { o.test = 30; })"))?;
    let (function, code) = get_codeblock(&function).unwrap();

    assert_eq!(code.ic.len(), 1);
    assert_eq!(code.ic[0].entries().len(), 0);

    let o = ObjectInitializer::new(context)
        .property(js_string!("test"), 0, Attribute::all())
        .build();
    let o_shape = o.borrow().shape().clone();

    function.call(&JsValue::undefined(), &[o.clone().into()], context)?;

    assert_eq!(code.ic[0].entries().len(), 1);
    assert_eq!(
        code.ic[0].entries()[0]
            .shape
            .upgrade()
            .unwrap()
            .to_addr_usize(),
        o_shape.to_addr_usize()
    );

    Ok(())
}

#[test]
fn test_polymorphic_inline_cache() -> JsResult<()> {
    let context = &mut Context::default();
    let function = context.eval(Source::from_bytes("(function (o) { return o.test; })"))?;
    let (function, code) = get_codeblock(&function).unwrap();

    assert_eq!(code.ic.len(), 1);
    assert_eq!(code.ic[0].entries().len(), 0);
    assert!(!code.ic[0].is_megamorphic());

    let shapes = vec![
        ObjectInitializer::new(context)
            .property(js_string!("test"), 1, Attribute::all())
            .build(),
        ObjectInitializer::new(context)
            .property(js_string!("a"), 2, Attribute::all())
            .property(js_string!("test"), 3, Attribute::all())
            .build(),
        ObjectInitializer::new(context)
            .property(js_string!("b"), 4, Attribute::all())
            .property(js_string!("test"), 5, Attribute::all())
            .build(),
        ObjectInitializer::new(context)
            .property(js_string!("c"), 6, Attribute::all())
            .property(js_string!("test"), 7, Attribute::all())
            .build(),
    ];

    for o in &shapes {
        function.call(&JsValue::undefined(), &[o.clone().into()], context)?;
    }

    assert_eq!(code.ic[0].entries().len(), 4);
    assert!(!code.ic[0].is_megamorphic());

    Ok(())
}

#[test]
fn test_megamorphic_inline_cache() -> JsResult<()> {
    let context = &mut Context::default();
    let function = context.eval(Source::from_bytes("(function (o) { return o.test; })"))?;
    let (function, code) = get_codeblock(&function).unwrap();

    let shapes = vec![
        ObjectInitializer::new(context)
            .property(js_string!("test"), 1, Attribute::all())
            .build(),
        ObjectInitializer::new(context)
            .property(js_string!("a"), 1, Attribute::all())
            .property(js_string!("test"), 1, Attribute::all())
            .build(),
        ObjectInitializer::new(context)
            .property(js_string!("b"), 1, Attribute::all())
            .property(js_string!("test"), 1, Attribute::all())
            .build(),
        ObjectInitializer::new(context)
            .property(js_string!("c"), 1, Attribute::all())
            .property(js_string!("test"), 1, Attribute::all())
            .build(),
        ObjectInitializer::new(context)
            .property(js_string!("d"), 1, Attribute::all())
            .property(js_string!("test"), 1, Attribute::all())
            .build(),
    ];

    for o in &shapes {
        function.call(&JsValue::undefined(), &[o.clone().into()], context)?;
    }

    assert_eq!(code.ic[0].entries().len(), 0);
    assert!(code.ic[0].is_megamorphic());

    // Regression check: repeated miss should remain empty
    let o6 = ObjectInitializer::new(context)
        .property(js_string!("e"), 1, Attribute::all())
        .property(js_string!("test"), 1, Attribute::all())
        .build();
    function.call(&JsValue::undefined(), &[o6.clone().into()], context)?;
    assert_eq!(code.ic[0].entries().len(), 0);
    assert!(code.ic[0].is_megamorphic());

    Ok(())
}

/// A weak shape whose shape is gone.
fn a_shape_that_is_gone(context: &mut Context) -> WeakShape {
    let value = context
        .eval(Source::from_bytes("({ only_of_this_object: 1 })"))
        .expect("runs");
    let shape = WeakShape::from(value.as_object().expect("an object").borrow().shape());
    drop(value);
    boa_gc::force_collect();
    assert!(!shape.is_upgradable(), "nothing holds the shape");
    shape
}

#[test]
fn an_entry_of_a_shape_that_is_gone_is_not_one_for_the_shape_at_its_address() -> JsResult<()> {
    // A later shape can get the address of one that is gone. That cannot be arranged, so the entry is given a
    // shape that is gone and keeps the address that it has.
    for (source, holder) in [
        ("({ test: 1 })", false),
        ("({ __proto__: { test: 1 } })", true),
    ] {
        let context = &mut Context::default();
        let function = context.eval(Source::from_bytes("(function (o) { return o.test; })"))?;
        let (function, code) = get_codeblock(&function).unwrap();
        let o = context.eval(Source::from_bytes(source))?;
        function.call(&JsValue::undefined(), std::slice::from_ref(&o), context)?;

        let gone = a_shape_that_is_gone(context);
        {
            let mut entries = code.ic[0].entries_mut();
            let entry = entries.at_mut(0).expect("the call made an entry");
            let of_prototype = matches!(
                entry.holder,
                Holder::SharedPrototype(_) | Holder::UniquePrototype(_)
            );
            assert_eq!(of_prototype, holder);
            if holder {
                entry.holder = match &gone {
                    WeakShape::Shared(shape) => Holder::SharedPrototype(shape.clone()),
                    WeakShape::Unique(shape) => Holder::UniquePrototype(shape.clone()),
                };
            } else {
                entry.shape = gone;
            }
        }
        let object = o.as_object().expect("an object");
        let object_borrowed = object.borrow();
        assert!(
            code.ic[0]
                .get(object.vtable(), object_borrowed.shape())
                .is_none()
        );
        assert_eq!(code.ic[0].entries().len(), 0);
    }
    Ok(())
}

#[test]
fn a_getter_is_called_where_a_read_runs_in_the_loop() -> JsResult<()> {
    let context = &mut Context::default();
    let value = context.eval(Source::from_bytes(
        "var o = { n: 0, get test() { return ++this.n; } };
         var sum = 0;
         for (var i = 0; i < 3; i++) sum += o.test;
         sum",
    ))?;
    assert_eq!(value, JsValue::new(6));
    Ok(())
}

#[test]
fn this_before_super_throws_each_time() -> JsResult<()> {
    let context = &mut Context::default();
    let value = context.eval(Source::from_bytes(
        "class A {}
         class B extends A {
             constructor() {
                 let thrown = 0;
                 for (let i = 0; i < 2; i++) { try { this; } catch (e) { thrown++; } }
                 super();
                 this.thrown = thrown;
                 this.same = this === this;
             }
         }
         const b = new B();
         String([b.thrown, b.same])",
    ))?;
    assert_eq!(value, js_string!("2,true").into());
    Ok(())
}

/// What a place in the code takes: nothing before it has seen an object, room for one entry then, and for more only
/// when it sees another kind of object. A place that has seen too many kinds gives the room for more back.
#[test]
fn room_is_made_when_it_is_needed() {
    let context = &mut Context::default();
    let mut run = |source: &str| {
        context
            .eval(Source::from_bytes(source))
            .expect("it does not throw")
    };
    let function = run("var f = function (o, run) { if (run) { o.test; o.test = 1; } }; f");
    run("f(1)");
    // The room of the read and of the write: whether there is any, and whether there is some for more than one.
    let room = || -> Vec<_> {
        let (_, code) = get_codeblock(&function).expect("a function");
        code.ic
            .iter()
            .map(|ic| {
                let seen = ic.seen.get()?;
                Some(seen.entries.borrow().has_room_for_more())
            })
            .collect()
    };
    assert_eq!(room(), [None, None]);
    run("for (let i = 0; i < 3; i++) f({ test: 1 }, true)");
    assert_eq!(room(), [Some(false), Some(false)]);
    run("f({ a: 1, test: 1 }, true)");
    assert_eq!(room(), [Some(true), Some(true)]);
    run("for (const name of 'bcd') f({ [name]: 1, test: 1 }, true)");
    assert_eq!(room(), [Some(false), Some(false)]);
    let (_, code) = get_codeblock(&function).expect("a function");
    assert!(code.ic.iter().all(super::InlineCache::is_megamorphic));
}

/// A write that no entry can be made for makes no room either.
#[test]
fn a_write_that_is_not_cached_makes_no_room() {
    let context = &mut Context::default();
    let function = context
        .eval(Source::from_bytes(
            "var f = function (o) { o.test = 1; };
             for (let i = 0; i < 3; i++) f({ __proto__: new Proxy({}, {}) });
             f",
        ))
        .expect("it does not throw");
    let (_, code) = get_codeblock(&function).expect("a function");
    assert!(code.ic[0].seen.get().is_none());
}

/// A place that is given up takes no entry and stays given up.
#[test]
fn a_megamorphic_list_stays_empty() {
    let object = JsObject::with_null_proto();
    let shape = object.borrow().shape().clone();
    let mut entries = Entries::megamorphic();
    let added = entries.push(CacheEntry {
        shape: WeakShape::from(&shape),
        shape_addr: shape.to_addr_usize(),
        methods: object.vtable(),
        holder: Holder::Object,
        holder_word: 0,
        slot: Slot::new(),
    });
    assert!(!added);
    entries.retain(|_| false);
    assert!(entries.is_megamorphic());
    assert!(entries.at(0).is_none() && entries.at_mut(0).is_none());
    assert_eq!(entries.iter().count(), 0);
}

/// The entries stay in the order that a plain list of four gives them.
#[test]
fn entries_are_kept_as_in_a_list() {
    let object = JsObject::with_null_proto();
    let shape = object.borrow().shape().clone();
    let entry = |index: u32| CacheEntry {
        shape: WeakShape::from(&shape),
        shape_addr: shape.to_addr_usize(),
        methods: object.vtable(),
        holder: Holder::Object,
        holder_word: 0,
        slot: Slot {
            index,
            attributes: SlotAttributes::empty(),
        },
    };
    let mut entries = Entries::default();
    let mut list = arrayvec::ArrayVec::<u32, 4>::new();
    let mut random = 0x2545_F491_4F6C_DD1D_u64;
    let mut full = 0;
    for number in 0..5_000 {
        // xorshift
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        let pick = (random >> 8) as usize;
        match random % 8 {
            0 => {
                let left = pick as u32 % 4;
                entries.retain(|entry| entry.slot.index % 4 != left);
                list.retain(|index| *index % 4 != left);
            }
            1 | 2 if !list.is_empty() => {
                entries.swap_remove(pick % list.len());
                list.swap_remove(pick % list.len());
            }
            _ => assert_eq!(entries.push(entry(number)), list.try_push(number).is_ok()),
        }
        let indices: Vec<_> = entries.iter().map(|entry| entry.slot.index).collect();
        assert_eq!(indices, list[..]);
        assert_eq!(entries.is_full(), list.is_full());
        for i in 0..5 {
            assert_eq!(entries.at(i).map(|e| e.slot.index), list.get(i).copied());
            assert_eq!(
                entries.at_mut(i).map(|e| e.slot.index),
                list.get(i).copied()
            );
        }
        full += usize::from(list.is_full());
    }
    assert!(full > 100, "{full}");
}

/// An entry for a property of the prototype answers, whatever kind of shape the prototype has.
#[test]
fn an_entry_of_a_prototype_answers() -> JsResult<()> {
    for (source, unique) in [
        ("({ __proto__: { test: 1 } })", false),
        ("Math.test = 1; ({ __proto__: Math })", true),
    ] {
        let context = &mut Context::default();
        let function = context.eval(Source::from_bytes("(function (o) { return o.test; })"))?;
        let (function, code) = get_codeblock(&function).unwrap();
        let o = context.eval(Source::from_bytes(source))?;
        function.call(&JsValue::undefined(), std::slice::from_ref(&o), context)?;

        let entries = code.ic[0].entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(
            matches!(entries[0].holder, Holder::UniquePrototype(_)),
            unique
        );
        assert_eq!(
            matches!(entries[0].holder, Holder::SharedPrototype(_)),
            !unique
        );
        let object = o.as_object().expect("an object");
        let object_borrowed = object.borrow();
        let found = code.ic[0].get(object.vtable(), object_borrowed.shape());
        assert!(matches!(found, Some((Some(_), _))), "{source}");
    }
    Ok(())
}

/// After a change on some chain, a write that adds a property looks at its own chain once and keeps the count.
#[test]
fn an_added_entry_keeps_the_count_of_changes_of_the_last_look() {
    let context = &mut Context::default();
    let function = context
        .eval(Source::from_bytes(
            "var proto = { a: 1 }, below = Object.create(proto);
             var f = function (o) { o.test = 1; };
             f(Object.create(below));
             f",
        ))
        .expect("it does not throw");
    let (_, code) = get_codeblock(&function).expect("a function");
    let count = || {
        let entries = code.ic[0].entries();
        assert_eq!(entries.len(), 1);
        assert!(matches!(entries[0].holder, Holder::Added(_)));
        entries[0].holder_word
    };
    let first = count();
    assert_eq!(first, chains_epoch());

    context
        .eval(Source::from_bytes("proto.other = 2; f(Object.create(below));"))
        .expect("it does not throw");
    assert_ne!(chains_epoch(), first);
    assert_eq!(count(), chains_epoch());
}
