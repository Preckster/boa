//! Opcodes of `using` and `await using`.

use crate::{
    Context, JsError, JsNativeError, JsResult, JsValue,
    builtins::error::SuppressedError,
    native_function::NativeFunction,
    object::{FunctionObjectBuilder, JsObject, builtins::JsPromise},
    symbol::JsSymbol,
    vm::opcode::{IndexOperand, Operation, RegisterOperand},
};

/// `AddDisposableResource` implements the Opcode Operation for `Opcode::AddDisposableResource`
///
/// Operation:
///  - [`GetDisposeMethod`][spec] with the checks of `CreateDisposableResource`. `hint` is 0 for
///    `using` and 1 for `await using`.
///
/// Registers:
///  - Input: value
///  - Output: method
///
/// [spec]: https://tc39.es/proposal-explicit-resource-management/#sec-getdisposemethod
#[derive(Debug, Clone, Copy)]
pub(crate) struct AddDisposableResource;

impl AddDisposableResource {
    #[inline(always)]
    pub(crate) fn operation(
        (value, method, hint): (RegisterOperand, RegisterOperand, IndexOperand),
        context: &mut Context,
    ) -> JsResult<()> {
        let value = context.vm.get_register(value.into()).clone();
        let dispose = dispose_method(&value, u32::from(hint) == 1, context)?;
        context.vm.set_register(method.into(), dispose);
        Ok(())
    }
}

impl Operation for AddDisposableResource {
    const NAME: &'static str = "AddDisposableResource";
    const INSTRUCTION: &'static str = "INST - AddDisposableResource";
    const COST: u8 = 4;
}

fn dispose_method(value: &JsValue, r#async: bool, context: &mut Context) -> JsResult<JsValue> {
    if value.is_null_or_undefined() {
        return Ok(if r#async {
            JsValue::null()
        } else {
            JsValue::undefined()
        });
    }
    let Some(object) = value.as_object() else {
        return Err(JsNativeError::typ()
            .with_message("the value of a `using` declaration must be an object")
            .into());
    };
    if r#async {
        if let Some(method) = object.get_method(JsSymbol::async_dispose(), context)? {
            return Ok(method.into());
        }
        if let Some(method) = object.get_method(JsSymbol::dispose(), context)? {
            return Ok(awaitable(method, context));
        }
    } else if let Some(method) = object.get_method(JsSymbol::dispose(), context)? {
        return Ok(method.into());
    }
    Err(JsNativeError::typ()
        .with_message("the value of a `using` declaration has no dispose method")
        .into())
}

/// A `[Symbol.dispose]` method as `await using` calls it: what it returns is not awaited, and
/// what it throws rejects the promise.
fn awaitable(method: JsObject, context: &mut Context) -> JsValue {
    FunctionObjectBuilder::new(
        context.realm(),
        NativeFunction::from_copy_closure_with_captures(
            |this, _, method: &JsObject, context| {
                let promise = match method.call(this, &[], context) {
                    Ok(_) => JsPromise::resolve(JsValue::undefined(), context)?,
                    Err(error) => reject(error, context)?,
                };
                Ok(promise.into())
            },
            method,
        ),
    )
    .build()
    .into()
}

fn reject(error: JsError, context: &mut Context) -> JsResult<JsPromise> {
    if !error.is_catchable() {
        return Err(error);
    }
    JsPromise::reject(error, context)
}

/// `CreateSuppressedError` implements the Opcode Operation for `Opcode::CreateSuppressedError`
///
/// Operation:
///  - Makes a `SuppressedError` from the error of a disposal and the error that it suppresses.
///
/// Registers:
///  - Input: suppressed, error
///  - Output: suppressed, which holds the new object
#[derive(Debug, Clone, Copy)]
pub(crate) struct CreateSuppressedError;

impl CreateSuppressedError {
    #[inline(always)]
    pub(crate) fn operation(
        (suppressed, error): (RegisterOperand, RegisterOperand),
        context: &mut Context,
    ) {
        let old = context.vm.get_register(suppressed.into()).clone();
        let new = context.vm.get_register(error.into()).clone();
        let object = SuppressedError::from_disposal(new, old, context);
        context.vm.set_register(suppressed.into(), object.into());
    }
}

impl Operation for CreateSuppressedError {
    const NAME: &'static str = "CreateSuppressedError";
    const INSTRUCTION: &'static str = "INST - CreateSuppressedError";
    const COST: u8 = 4;
}
