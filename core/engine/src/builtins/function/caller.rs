//! `caller` of a function that is not strict, while the function runs.
//!
//! No standard says what it gives. This is what SpiderMonkey does. Nothing is kept for it while
//! functions are called: the answer is looked up in the call frames when it is asked for.

use super::OrdinaryFunction;
use crate::{
    Context, JsResult, JsString, JsValue, js_string,
    native_function::NativeFunctionObject,
    object::{
        JsObject,
        internal_methods::{
            InternalMethodPropertyContext, InternalObjectMethods, ORDINARY_INTERNAL_METHODS,
            ordinary_get, ordinary_try_get,
        },
        shape::slot::SlotAttributes,
    },
    property::PropertyKey,
};

/// The internal methods of `Function.prototype`.
///
/// Its accessor `caller` has to be `%ThrowTypeError%`, the same function as for `arguments` and
/// for both setters, which therefore cannot tell which property is read. So the read is answered
/// here, where the key is known.
pub(crate) static FUNCTION_PROTOTYPE_METHODS: InternalObjectMethods = InternalObjectMethods {
    __get__: get,
    __try_get__: try_get,
    __call__: crate::native_function::native_function_call,
    ..ORDINARY_INTERNAL_METHODS
};

fn get(
    prototype: &JsObject,
    key: &PropertyKey,
    receiver: JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<JsValue> {
    if let Some(caller) = caller_of(prototype, key, &receiver, context) {
        return Ok(caller);
    }
    ordinary_get(prototype, key, receiver, context)
}

fn try_get(
    prototype: &JsObject,
    key: &PropertyKey,
    receiver: JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<Option<JsValue>> {
    if let Some(caller) = caller_of(prototype, key, &receiver, context) {
        return Ok(Some(caller));
    }
    ordinary_try_get(prototype, key, receiver, context)
}

/// The function that called `receiver`, if `key` is `caller`, the property is still the one the
/// engine made and there is a function that may be given.
fn caller_of(
    prototype: &JsObject,
    key: &PropertyKey,
    receiver: &JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) -> Option<JsValue> {
    let PropertyKey::String(name) = key else {
        return None;
    };
    if *name != js_string!("caller") {
        return None;
    }
    // The answer changes from call to call, so no inline cache may keep the getter.
    context.slot().attributes |= SlotAttributes::NOT_CACHEABLE;

    let callee = receiver.as_object()?;
    let realm = {
        let function = callee.downcast_ref::<OrdinaryFunction>()?;
        if !function.has_unrestricted_caller() {
            return None;
        }
        function.realm().clone()
    };

    // A script may have put an accessor of its own there.
    let throw_type_error: JsObject = prototype
        .downcast_ref::<NativeFunctionObject>()?
        .realm
        .as_ref()?
        .intrinsics()
        .objects()
        .throw_type_error()
        .into();
    let getter = prototype
        .borrow()
        .properties()
        .get(key)?
        .get()?
        .as_object()?;
    if !JsObject::equals(&getter, &throw_type_error) {
        return None;
    }

    let found = running_caller(context, &callee)?;
    let function = found.downcast_ref::<OrdinaryFunction>()?;
    // A function of another realm is never given, so none of another origin.
    let given = *function.realm() == realm
        && !function.code.strict()
        && !function.code.is_async()
        && !function.code.is_generator();
    drop(function);
    given.then(|| found.into())
}

/// The function whose call made the newest call of `callee` that is running. Built-in functions
/// have no frame and are passed over, and so is the code of `eval`.
fn running_caller(context: &Context, callee: &JsObject) -> Option<JsObject> {
    let eval: JsString = js_string!("<eval>");
    let vm = &context.vm;
    // The first frame is the one that is always there: it belongs to no call.
    let mut frames = vm.frames.iter().skip(1).rev();
    loop {
        let frame = frames.next()?;
        // A resumed frame (a generator, an async function, or the copy of a frame that
        // `Array.fromAsync` goes on with) is on a stack of its own. The function of that copy is
        // not running any more, its stack may be empty, and the frames below cannot be read.
        if frame.registers_already_pushed() {
            return None;
        }
        if vm
            .stack
            .get_function(frame)
            .is_some_and(|function| JsObject::equals(&function, callee))
        {
            break;
        }
    }
    for frame in frames {
        if frame.registers_already_pushed() {
            return None;
        }
        // Asked before the function is read, as above: a resumed frame is never a caller.
        if let Some(function) = vm.stack.get_function(frame) {
            return Some(function);
        }
        if *frame.code_block.name() != eval {
            return None;
        }
    }
    None
}
