use boa_string::StaticJsStrings;

use crate::{
    Context, JsObject, JsResult, JsValue,
    builtins::typed_array::typed_array_length_at_once,
    context::intrinsics::Intrinsics,
    js_string,
    object::internal_methods::{InternalMethodPropertyContext, get_at_once, get_text_at_once},
    property::PropertyKey,
    vm::inline_cache::InlineCache,
    vm::opcode::{IndexOperand, Operation, RegisterOperand},
};

fn get_by_name<const LENGTH: bool>(
    (dst, object, receiver, index): (RegisterOperand, &JsValue, &JsValue, IndexOperand),
    context: &mut Context,
) -> JsResult<()> {
    if LENGTH {
        if let Some(object) = object.as_object()
            && object.is_array()
        {
            let value = object.borrow().properties().storage[0].clone();
            context.vm.set_register(dst.into(), value);
            return Ok(());
        } else if let Some(Some(length)) =
            object.with_object(|object| typed_array_length_at_once(object, context))
        {
            context.vm.set_register(dst.into(), length);
            return Ok(());
        } else if let Some(string) = object.as_string() {
            // NOTE: Since we’re using the prototype returned directly by `base_class()`,
            //       we need to handle string primitives separately due to the
            //       string exotic internal methods.
            context
                .vm
                .set_register(dst.into(), (string.len() as u32).into());
            return Ok(());
        }
    }

    // OPTIMIZATION:
    //    Instead of calling `to_object()`, which creates a temporary wrapper object for primitive
    //    values (e.g., numbers, strings, booleans) just to query their prototype chain.
    //
    //    To prevent the creation of a temporary JsObject, we directly retrieve the prototype that
    //    `to_object()` would produce, such as `Number.prototype`, `String.prototype`, etc.
    let object = object.base_class(context)?;

    let ic = &context.vm.frame().code_block().ic[usize::from(index)];
    let object_borrowed = object.borrow();
    if let Some((prototype, slot)) = ic.get(object.vtable(), object_borrowed.shape()) {
        let mut result = if let Some(prototype) = prototype {
            let prototype = prototype.borrow();
            prototype.properties().storage[slot.index as usize].clone()
        } else {
            object_borrowed.properties().storage[slot.index as usize].clone()
        };

        drop(object_borrowed);
        if slot.attributes.has_get() && result.is_object() {
            result =
                result
                    .as_object()
                    .expect("should contain getter")
                    .call(receiver, &[], context)?;
        }
        context.vm.set_register(dst.into(), result);
        return Ok(());
    }

    // A getter runs inside `__get__` and can change both objects: see `InlineCache::set`.
    let before = ic.before(&object_borrowed);
    drop(object_borrowed);

    let key: PropertyKey = ic.name.clone().into();

    let context = &mut InternalMethodPropertyContext::new(context);
    let result = object.__get__(&key, receiver.clone(), context)?;

    // Cache the property.
    let slot = *context.slot();
    if slot.is_cacheable() {
        let ic = &context.vm.frame().code_block.ic[usize::from(index)];
        let object_borrowed = object.borrow();
        ic.set(object.vtable(), &object_borrowed, slot, before);
    }

    context.vm.set_register(dst.into(), result);
    Ok(())
}

/// A read by name that the inline cache answers and that calls no getter. `None` for all others.
///
/// A method of a string (`"..".charCodeAt`) is read at the `String.prototype` of the running realm, as
/// [`get_by_name`] does it, without a reference of its own to that object.
#[allow(clippy::inline_always)]
#[inline(always)]
pub(crate) fn get_cached(
    value: &JsValue,
    ic: &InlineCache,
    intrinsics: &Intrinsics,
) -> Option<JsValue> {
    match value.with_object(|object| read_cached(object, ic)) {
        Some(found) => found,
        None if value.is_string() => {
            read_cached(intrinsics.constructors().string().prototype_ref(), ic)
        }
        None => None,
    }
}

/// [`get_cached`] for the object at which the lookup starts.
#[allow(clippy::inline_always)]
#[inline(always)]
pub(crate) fn read_cached(object: &JsObject, ic: &InlineCache) -> Option<JsValue> {
    let methods = object.vtable();
    let object = object.borrow();
    let (prototype, slot) = ic.get(methods, object.shape())?;
    if slot.attributes.is_accessor_descriptor() {
        return None;
    }
    let place = slot.index as usize;
    Some(match prototype {
        Some(prototype) => prototype.borrow().properties().storage[place].clone(),
        None => object.properties().storage[place].clone(),
    })
}

/// Most reads find a value without running a script: from the object and the key as they are in the registers.
/// The others go to [`get_by_value_slow`], which starts from the beginning.
#[allow(clippy::inline_always)]
#[inline(always)]
fn get_by_value<const PUSH_KEY: bool>(
    (dst, key, receiver, object): (
        RegisterOperand,
        RegisterOperand,
        RegisterOperand,
        RegisterOperand,
    ),
    context: &mut Context,
) -> JsResult<()> {
    // The key stays in its register as it is, also with `PUSH_KEY`: to turn it into a key again changes nothing
    // and runs no script.
    let key_value = context.vm.get_register(key.into());
    let this = context.vm.get_register(receiver.into());
    let value = context
        .vm
        .get_register(object.into())
        .with_object(|object| {
            key_value
                .with_text(|key| get_text_at_once(object, this, key, context))
                .or_else(|| key_value.with_property_key(|key| get_at_once(object, key)))
        });
    if let Some(Some(Some(value))) = value {
        context.vm.set_register(dst.into(), value);
        return Ok(());
    }
    get_by_value_slow::<PUSH_KEY>((dst, key, receiver, object), context)
}

#[inline(never)]
fn get_by_value_slow<const PUSH_KEY: bool>(
    (dst, key, receiver, object): (
        RegisterOperand,
        RegisterOperand,
        RegisterOperand,
        RegisterOperand,
    ),
    context: &mut Context,
) -> JsResult<()> {
    let key_value = context.vm.get_register(key.into()).clone();
    let base = context.vm.get_register(object.into()).clone();
    let object = base.base_class(context)?;
    let key_value = key_value.to_property_key(context)?;

    // Fast Path
    //
    // NOTE: Since we’re using the prototype returned directly by `base_class()`,
    //       we need to handle string primitives separately due to the
    //       string exotic internal methods.
    match &key_value {
        PropertyKey::Index(index) => {
            if object.is_array() {
                let object_borrowed = object.borrow();
                if let Some(element) = object_borrowed.properties().get_dense_property(index.get())
                {
                    if PUSH_KEY {
                        context.vm.set_register(key.into(), key_value.into());
                    }

                    context.vm.set_register(dst.into(), element);
                    return Ok(());
                }
            } else if let Some(string) = base.as_string()
                && let Some(char) = string.code_unit_at(index.get() as usize)
            {
                // Out-of-range indices fall through to the slow path,
                // so that the prototype chain is checked.
                if PUSH_KEY {
                    context.vm.set_register(key.into(), key_value.into());
                }
                context
                    .vm
                    .set_register(dst.into(), js_string!([char].as_slice()).into());
                return Ok(());
            }
        }
        PropertyKey::String(string) if *string == StaticJsStrings::LENGTH => {
            if let Some(string) = base.as_string() {
                let value = string.len().into();

                if PUSH_KEY {
                    context.vm.set_register(key.into(), key_value.into());
                }
                context.vm.set_register(dst.into(), value);
                return Ok(());
            }
        }
        _ => {}
    }

    let receiver = context.vm.get_register(receiver.into());

    // Slow path:
    let result = object.__get__(
        &key_value,
        receiver.clone(),
        &mut InternalMethodPropertyContext::new(context),
    )?;

    if PUSH_KEY {
        context.vm.set_register(key.into(), key_value.into());
    }
    context.vm.set_register(dst.into(), result);
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct GetLengthProperty;

impl GetLengthProperty {
    #[inline(always)]
    pub(crate) fn operation(
        (dst, object, index): (RegisterOperand, RegisterOperand, IndexOperand),
        context: &mut Context,
    ) -> JsResult<()> {
        let object = context.vm.get_register(object.into()).clone();
        get_by_name::<true>((dst, &object, &object, index), context)
    }
}

impl Operation for GetLengthProperty {
    const NAME: &'static str = "GetLengthProperty";
    const INSTRUCTION: &'static str = "INST - GetLengthProperty";
    const COST: u8 = 4;
}

/// `GetPropertyByName` implements the Opcode Operation for `Opcode::GetPropertyByName`
///
/// Operation:
///  - Get a property by name from an object.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GetPropertyByName;

impl GetPropertyByName {
    #[inline(always)]
    pub(crate) fn operation(
        (dst, object, index): (RegisterOperand, RegisterOperand, IndexOperand),
        context: &mut Context,
    ) -> JsResult<()> {
        // The loop of the machine has asked `get_cached` already, so it is not asked again here: what it refused
        // goes to the full read. Builds without that loop (`trace`, `fuzz`) get their cache hits there too.
        Self::not_cached((dst, object, index), context)
    }

    #[inline(never)]
    fn not_cached(
        (dst, object, index): (RegisterOperand, RegisterOperand, IndexOperand),
        context: &mut Context,
    ) -> JsResult<()> {
        let object = context.vm.get_register(object.into()).clone();
        get_by_name::<false>((dst, &object, &object, index), context)
    }
}

impl Operation for GetPropertyByName {
    const NAME: &'static str = "GetPropertyByName";
    const INSTRUCTION: &'static str = "INST - GetPropertyByName";
    const COST: u8 = 4;
}

/// `GetPropertyByNameWithThis` implements the Opcode Operation for `Opcode::GetPropertyByNameWithThis`
///
/// Operation:
///  - Get a property by name from an object with this.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GetPropertyByNameWithThis;

impl GetPropertyByNameWithThis {
    #[inline(always)]
    pub(crate) fn operation(
        (dst, receiver, value, index): (
            RegisterOperand,
            RegisterOperand,
            RegisterOperand,
            IndexOperand,
        ),
        context: &mut Context,
    ) -> JsResult<()> {
        let receiver = context.vm.get_register(receiver.into()).clone();
        let object = context.vm.get_register(value.into()).clone();
        get_by_name::<false>((dst, &object, &receiver, index), context)
    }
}

impl Operation for GetPropertyByNameWithThis {
    const NAME: &'static str = "GetPropertyByNameWithThis";
    const INSTRUCTION: &'static str = "INST - GetPropertyByNameWithThis";
    const COST: u8 = 4;
}

/// `GetPropertyByValue` implements the Opcode Operation for `Opcode::GetPropertyByValue`
///
/// Operation:
///  - Get a property by value from an object and store it in dst.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GetPropertyByValue;

impl GetPropertyByValue {
    #[inline(always)]
    pub(crate) fn operation(
        args: (
            RegisterOperand,
            RegisterOperand,
            RegisterOperand,
            RegisterOperand,
        ),
        context: &mut Context,
    ) -> JsResult<()> {
        get_by_value::<false>(args, context)
    }
}

impl Operation for GetPropertyByValue {
    const NAME: &'static str = "GetPropertyByValue";
    const INSTRUCTION: &'static str = "INST - GetPropertyByValue";
    const COST: u8 = 4;
}

/// `GetPropertyByValuePush` implements the Opcode Operation for `Opcode::GetPropertyByValuePush`
///
/// Operation:
///  - Get a property by value from an object and store the key and value in registers.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GetPropertyByValuePush;

impl GetPropertyByValuePush {
    #[inline(always)]
    pub(crate) fn operation(
        args: (
            RegisterOperand,
            RegisterOperand,
            RegisterOperand,
            RegisterOperand,
        ),
        context: &mut Context,
    ) -> JsResult<()> {
        get_by_value::<true>(args, context)
    }
}

impl Operation for GetPropertyByValuePush {
    const NAME: &'static str = "GetPropertyByValuePush";
    const INSTRUCTION: &'static str = "INST - GetPropertyByValuePush";
    const COST: u8 = 4;
}
