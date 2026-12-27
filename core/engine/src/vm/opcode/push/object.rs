use crate::{
    Context, JsValue,
    builtins::OrdinaryObject,
    object::{ObjectStorage, shape::shared_shape::template::ObjectTemplate},
    vm::opcode::{IndexOperand, Operation, RegisterOperand},
};

/// `StoreEmptyObject` implements the Opcode Operation for `Opcode::StoreEmptyObject`
///
/// Operation:
///  - Store empty object `{}` in dst.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StoreEmptyObject;

impl StoreEmptyObject {
    #[inline(always)]
    pub(crate) fn operation(dst: RegisterOperand, context: &mut Context) {
        let o = context
            .intrinsics()
            .templates()
            .ordinary_object()
            .create(OrdinaryObject, ObjectStorage::new());
        context.vm.set_register(dst.into(), o.into());
    }
}

impl Operation for StoreEmptyObject {
    const NAME: &'static str = "StoreEmptyObject";
    const INSTRUCTION: &'static str = "INST - StoreEmptyObject";
    const COST: u8 = 1;
}

/// `StoreObjectWithKeys` implements the Opcode Operation for `Opcode::StoreObjectWithKeys`
///
/// Operation:
///  - Store an object in dst that has the first properties of an object literal already, all `undefined`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StoreObjectWithKeys;

impl StoreObjectWithKeys {
    #[inline(always)]
    pub(crate) fn operation(
        (dst, keys_index): (RegisterOperand, IndexOperand),
        context: &mut Context,
    ) {
        let start = context.intrinsics().templates().ordinary_object().shape();
        let keys = context
            .vm
            .frame()
            .code_block()
            .constant_keys(keys_index.into());
        let storage: ObjectStorage = std::iter::repeat_n(JsValue::undefined(), keys.len()).collect();
        if storage.spilled() {
            boa_gc::external_memory::allocated(storage.capacity() * size_of::<JsValue>());
        }
        let object = ObjectTemplate::new(&keys.shape(start)).create(OrdinaryObject, storage);
        context.vm.set_register(dst.into(), object.into());
    }
}

impl Operation for StoreObjectWithKeys {
    const NAME: &'static str = "StoreObjectWithKeys";
    const INSTRUCTION: &'static str = "INST - StoreObjectWithKeys";
    const COST: u8 = 1;
}

/// `InitializeOwnProperty` implements the Opcode Operation for `Opcode::InitializeOwnProperty`
///
/// Operation:
///  - Moves the value of a temporary to a property that `StoreObjectWithKeys` made.
#[derive(Debug, Clone, Copy)]
pub(crate) struct InitializeOwnProperty;

impl InitializeOwnProperty {
    #[inline(always)]
    pub(crate) fn operation(
        (object, value, place): (RegisterOperand, RegisterOperand, IndexOperand),
        context: &mut Context,
    ) {
        let value = context.vm.take_register(value.into());
        context
            .vm
            .get_register(object.into())
            .with_object(|object| {
                object.borrow_mut().properties_mut().storage[usize::from(place)] = value;
            });
    }
}

impl Operation for InitializeOwnProperty {
    const NAME: &'static str = "InitializeOwnProperty";
    const INSTRUCTION: &'static str = "INST - InitializeOwnProperty";
    const COST: u8 = 1;
}
