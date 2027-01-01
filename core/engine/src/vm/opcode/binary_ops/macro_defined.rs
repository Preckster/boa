use crate::{
    Context, JsResult, JsValue,
    vm::opcode::{Operation, RegisterOperand},
};

macro_rules! implement_bin_ops {
    ($name:ident, $op:ident, $doc_string:literal $(, $fast_fn: ident)?) => {
        #[doc= concat!("`", stringify!($name), "` implements the `OpCode` Operation for `Opcode::", stringify!($name), "`\n")]
        #[doc= "\n"]
        #[doc="Operation:\n"]
        #[doc= concat!(" - ", $doc_string)]
        #[derive(Debug, Clone, Copy)]
        pub(crate) struct $name;

        impl $name {
            #[inline]
            pub(crate) fn operation(
                (dst, lhs, rhs): (RegisterOperand, RegisterOperand, RegisterOperand),
                context: &mut Context,
            ) -> JsResult<()> {
                let lhs = context.vm.get_register(lhs.into());
                let rhs = context.vm.get_register(rhs.into());

                $(
                // Fast path: try numeric operation without cloning.
                if let Some(value) = JsValue::$fast_fn(lhs, rhs) {
                    context.vm.set_register(dst.into(), value.into());
                    return Ok(());
                }
                )?

                // Slow path: clone and use full method with type coercion.
                let lhs = lhs.clone();
                let rhs = rhs.clone();
                let value = lhs.$op(&rhs, context)?;
                context.vm.set_register(dst.into(), value.into());
                Ok(())
            }
        }

        impl Operation for $name {
            const NAME: &'static str = stringify!($name);
            const INSTRUCTION: &'static str = stringify!("INST - " + $name);
            const COST: u8 = 2;
        }
    };
}

/// The same operators with a whole number on the right that the instruction holds, so that no register has to
/// be filled with it first.
macro_rules! implement_int_bin_ops {
    ($name:ident, $op:ident, $doc_string:literal, $fast_fn:ident) => {
        #[doc= concat!("`", stringify!($name), "` implements the `OpCode` Operation for `Opcode::", stringify!($name), "`\n")]
        #[doc= "\n"]
        #[doc="Operation:\n"]
        #[doc= concat!(" - ", $doc_string)]
        #[derive(Debug, Clone, Copy)]
        pub(crate) struct $name;

        impl $name {
            #[inline]
            pub(crate) fn operation(
                (dst, lhs, rhs): (RegisterOperand, RegisterOperand, u32),
                context: &mut Context,
            ) -> JsResult<()> {
                let rhs = JsValue::new(rhs.cast_signed());
                let lhs = context.vm.get_register(lhs.into());
                if let Some(value) = JsValue::$fast_fn(lhs, &rhs) {
                    context.vm.set_register(dst.into(), value.into());
                    return Ok(());
                }

                let lhs = lhs.clone();
                let value = lhs.$op(&rhs, context)?;
                context.vm.set_register(dst.into(), value.into());
                Ok(())
            }
        }

        impl Operation for $name {
            const NAME: &'static str = stringify!($name);
            const INSTRUCTION: &'static str = stringify!("INST - " + $name);
            const COST: u8 = 2;
        }
    };
}

implement_bin_ops!(Add, add, "Binary `+` operator.", add_fast);
implement_bin_ops!(Sub, sub, "Binary `-` operator.", sub_fast);
implement_bin_ops!(Mul, mul, "Binary `*` operator.", mul_fast);
implement_bin_ops!(Div, div, "Binary `/` operator.", div_fast);
implement_bin_ops!(Pow, pow, "Binary `**` operator.", pow_fast);
implement_bin_ops!(Mod, rem, "Binary `%` operator.", rem_fast);
implement_bin_ops!(BitAnd, bitand, "Binary `&` operator.", bitand_fast);
implement_bin_ops!(BitOr, bitor, "Binary `|` operator.", bitor_fast);
implement_bin_ops!(BitXor, bitxor, "Binary `^` operator.", bitxor_fast);
implement_bin_ops!(ShiftLeft, shl, "Binary `<<` operator.", shl_fast);
implement_bin_ops!(ShiftRight, shr, "Binary `>>` operator.", shr_fast);
implement_bin_ops!(
    UnsignedShiftRight,
    ushr,
    "Binary `>>>` operator.",
    ushr_fast
);
implement_bin_ops!(Eq, equals, "Binary `==` operator.", equals_fast);
implement_bin_ops!(NotEq, not_equals, "Binary `!=` operator.", not_equals_fast);
implement_bin_ops!(GreaterThan, gt, "Binary `>` operator.", gt_fast);
implement_bin_ops!(GreaterThanOrEq, ge, "Binary `>=` operator.", ge_fast);
implement_bin_ops!(LessThan, lt, "Binary `<` operator.", lt_fast);
implement_bin_ops!(LessThanOrEq, le, "Binary `<=` operator.", le_fast);
implement_bin_ops!(InstanceOf, instance_of, "Binary `instanceof` operator.");

implement_int_bin_ops!(AddInt, add, "Binary `+` with a whole number.", add_fast);
implement_int_bin_ops!(SubInt, sub, "Binary `-` with a whole number.", sub_fast);
implement_int_bin_ops!(
    BitAndInt,
    bitand,
    "Binary `&` with a whole number.",
    bitand_fast
);
implement_int_bin_ops!(
    ShiftLeftInt,
    shl,
    "Binary `<<` with a whole number.",
    shl_fast
);
implement_int_bin_ops!(
    ShiftRightInt,
    shr,
    "Binary `>>` with a whole number.",
    shr_fast
);
implement_int_bin_ops!(
    UnsignedShiftRightInt,
    ushr,
    "Binary `>>>` with a whole number.",
    ushr_fast
);

/// TRIAL (#561): `RotateRightInt` implements the `OpCode` Operation for `Opcode::RotateRightInt`
///
/// Operation:
///  - `lhs >>> n | lhs << 32 - n` with a whole number `n` that the instruction holds.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RotateRightInt;

impl RotateRightInt {
    #[inline]
    pub(crate) fn operation(
        (dst, lhs, turn): (RegisterOperand, RegisterOperand, u32),
        context: &mut Context,
    ) -> JsResult<()> {
        let lhs = context.vm.get_register(lhs.into());
        if let Some(bits) = lhs.as_int32_cheap() {
            let value = JsValue::new(bits.rotate_right(turn & 31));
            context.vm.set_register(dst.into(), value);
            return Ok(());
        }
        // Everything else goes the three steps as they are written: `valueOf` runs twice, a BigInt throws.
        let lhs = lhs.clone();
        let right = JsValue::new((turn & 31).cast_signed());
        let left = JsValue::new(((32 - (turn & 31)) & 31).cast_signed());
        let (first, second) = if turn & 256 == 0 {
            let first = lhs.ushr(&right, context)?;
            (first, lhs.shl(&left, context)?)
        } else {
            let first = lhs.shl(&left, context)?;
            (first, lhs.ushr(&right, context)?)
        };
        let value = JsValue::from(first).bitor(&JsValue::from(second), context)?;
        context.vm.set_register(dst.into(), value.into());
        Ok(())
    }
}

impl Operation for RotateRightInt {
    const NAME: &'static str = "RotateRightInt";
    const INSTRUCTION: &'static str = "INST - RotateRightInt";
    const COST: u8 = 2;
}
