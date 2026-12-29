//! The opcodes that only move, compare and count, run within the loop of the machine.
//!
//! About half of all opcodes that a page runs do so little that finding the frame, its code and its registers
//! again for each of them, and calling a handler, is most of their cost. [`Context::run_simple`] finds these
//! once and goes on until an opcode needs more. For that one, and for operands that are not of the usual kind,
//! the handler decides: nothing has been changed then, and it starts from the same place.
//!
//! What an opcode may do here: read and write registers, the stack and the accumulator, and jump. It must not
//! throw, run code of the script, allocate on the heap of the collector or change the frames.

use super::{Opcode, PutLexicalValue, args::read, get::property::get_cached};
use crate::{
    Context, JsObject, JsValue,
    builtins::typed_array::{typed_array_get_at_once, typed_array_set_at_once},
    vm::CallFrame,
};

/// `None` if it needs the handler: nothing was done.
#[inline]
fn element_at_once(object: &JsObject, index: u32) -> Option<JsValue> {
    if object.is_array() {
        return object.borrow().properties().get_dense_property(index);
    }
    typed_array_get_at_once(object, index)
}

/// `false` if it needs the handler: nothing was done.
#[inline]
fn set_element_at_once(object: &JsObject, index: u32, value: &JsValue) -> bool {
    if object.is_array() {
        // An element that is stored densely is writable, and writing it does not touch the `length`.
        return object
            .borrow_mut()
            .properties_mut()
            .set_dense_property(index, value);
    }
    typed_array_set_at_once(object, index, value)
}

impl Context {
    /// Runs the simple opcodes that come next. Returns the first other one and its place; `None` at the end of
    /// the code.
    ///
    /// The frame's `pc` is not kept up to date: a handler gets the place and writes the next one before it does
    /// anything.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    pub(crate) fn run_simple(&mut self) -> Option<(Opcode, usize)> {
        let frame = self.vm.frame();
        let mut pc = frame.pc as usize;
        let rp = frame.rp as usize;
        let code: *const [u8] = &raw const *frame.code_block.bytecode.bytes;
        // SAFETY: The frame holds its code block, whose code does not change, and no opcode below changes the
        // frames.
        let code: &[u8] = unsafe { &*code };

        macro_rules! register {
            ($index:expr) => {{
                let index = rp + $index as usize;
                debug_assert!(index < self.vm.stack.stack.len());
                // SAFETY: As in `Vm::get_register`: the compiler gives only registers of the frame.
                unsafe { self.vm.stack.stack.get_unchecked_mut(index) }
            }};
        }
        macro_rules! set {
            ($index:expr, $value:expr) => {{
                let value: JsValue = $value;
                std::mem::replace(register!($index), value).drop_here();
            }};
        }
        macro_rules! store {
            ($value:expr) => {{
                let ([dst], next) = read::<[u32; 1]>(code, pc + 1);
                set!(dst, $value);
                pc = next;
            }};
        }
        macro_rules! store_number {
            ($kind:ty) => {{
                let ([dst], next) = read::<[u32; 1]>(code, pc + 1);
                let (value, next) = read::<$kind>(code, next);
                set!(dst, JsValue::new(i32::from(value)));
                pc = next;
            }};
        }
        // `$fast` gives `None` for operands that need the handler.
        macro_rules! binary {
            ($opcode:expr, $fast:ident) => {{
                let ([dst, lhs, rhs], next) = read::<[u32; 3]>(code, pc + 1);
                let lhs: *const JsValue = register!(lhs);
                let rhs: *const JsValue = register!(rhs);
                // SAFETY: Nothing changes the registers while these are read.
                let Some(value) = (unsafe { JsValue::$fast(&*lhs, &*rhs) }) else {
                    return Some(($opcode, pc));
                };
                set!(dst, value);
                pc = next;
            }};
        }
        // As `binary`, with the right operand in the instruction.
        macro_rules! binary_int {
            ($opcode:expr, $fast:ident) => {{
                let ([dst, lhs, rhs], next) = read::<[u32; 3]>(code, pc + 1);
                let rhs = JsValue::new(rhs.cast_signed());
                let Some(value) = JsValue::$fast(register!(lhs), &rhs) else {
                    return Some(($opcode, pc));
                };
                set!(dst, value);
                pc = next;
            }};
        }
        // A comparison that gives a value.
        macro_rules! compare {
            ($opcode:expr, $fast:ident) => {{
                let ([dst, lhs, rhs], next) = read::<[u32; 3]>(code, pc + 1);
                let lhs: *const JsValue = register!(lhs);
                let rhs: *const JsValue = register!(rhs);
                // SAFETY: As in `binary`.
                let Some(holds) = (unsafe { (*lhs).$fast(&*rhs) }) else {
                    return Some(($opcode, pc));
                };
                set!(dst, JsValue::new(holds));
                pc = next;
            }};
        }
        macro_rules! strict {
            ($equal:expr) => {{
                let ([dst, lhs, rhs], next) = read::<[u32; 3]>(code, pc + 1);
                let lhs: *const JsValue = register!(lhs);
                let rhs: *const JsValue = register!(rhs);
                // SAFETY: As in `binary`.
                let equal = unsafe { (*lhs).strict_equals(&*rhs) };
                set!(dst, JsValue::new(equal == $equal));
                pc = next;
            }};
        }
        macro_rules! jump_unless {
            ($opcode:expr, $fast:ident) => {{
                let ([address, lhs, rhs], next) = read::<[u32; 3]>(code, pc + 1);
                let lhs: *const JsValue = register!(lhs);
                let rhs: *const JsValue = register!(rhs);
                // SAFETY: As in `binary`.
                let Some(holds) = (unsafe { (*lhs).$fast(&*rhs) }) else {
                    return Some(($opcode, pc));
                };
                pc = if holds { next } else { address as usize };
            }};
        }
        macro_rules! jump_if {
            (|$value:ident| $test:expr) => {{
                let ([address, value], next) = read::<[u32; 2]>(code, pc + 1);
                let $value: &JsValue = register!(value);
                pc = if $test { address as usize } else { next };
            }};
        }

        loop {
            let opcode = Opcode::decode(*code.get(pc)?);
            match opcode {
                Opcode::Move => {
                    let ([dst, src], next) = read::<[u32; 2]>(code, pc + 1);
                    let value = register!(src).clone();
                    set!(dst, value);
                    pc = next;
                }
                Opcode::PushTemporary => {
                    let ([src], next) = read::<[u32; 1]>(code, pc + 1);
                    let value = std::mem::take(register!(src));
                    self.vm.stack.stack.push(value);
                    pc = next;
                }
                Opcode::InitializeOwnProperty => {
                    let ([object, value, place], next) = read::<[u32; 3]>(code, pc + 1);
                    let value = std::mem::take(register!(value));
                    register!(object).with_object(|object| {
                        object.borrow_mut().properties_mut().storage[place as usize] = value;
                    });
                    pc = next;
                }
                Opcode::PushFromRegister => {
                    let ([src], next) = read::<[u32; 1]>(code, pc + 1);
                    let value = register!(src).clone();
                    self.vm.stack.stack.push(value);
                    pc = next;
                }
                Opcode::PopIntoRegister => {
                    let ([dst], next) = read::<[u32; 1]>(code, pc + 1);
                    let value = self.vm.stack.pop();
                    set!(dst, value);
                    pc = next;
                }
                Opcode::SetAccumulator => {
                    let ([src], next) = read::<[u32; 1]>(code, pc + 1);
                    let value = register!(src).clone();
                    std::mem::replace(&mut self.vm.return_value, value).drop_here();
                    pc = next;
                }
                Opcode::GetArgument => {
                    let ([index, dst], next) = read::<[u32; 2]>(code, pc + 1);
                    let frame = self.vm.frame();
                    let value = if index < frame.argument_count {
                        self.vm.stack.stack
                            [(frame.fp + CallFrame::FUNCTION_PROLOGUE + index) as usize]
                            .clone()
                    } else {
                        JsValue::undefined()
                    };
                    set!(dst, value);
                    pc = next;
                }
                // An element, by a number, of an array that stores it densely, or of a typed array: the loop over
                // the pixels of a picture.
                Opcode::GetPropertyByValue | Opcode::GetPropertyByValuePush => {
                    let ([dst, key, _receiver, object], next) = read::<[u32; 4]>(code, pc + 1);
                    let Some(index) = register!(key).as_element_index() else {
                        return Some((opcode, pc));
                    };
                    let value =
                        register!(object).with_object(|object| element_at_once(object, index));
                    let Some(Some(value)) = value else {
                        return Some((opcode, pc));
                    };
                    set!(dst, value);
                    pc = next;
                }
                Opcode::SetPropertyByValue => {
                    let ([value, key, receiver, object], next) = read::<[u32; 4]>(code, pc + 1);
                    let Some(index) = register!(key).as_element_index() else {
                        return Some((opcode, pc));
                    };
                    let value: *const JsValue = register!(value);
                    // SAFETY: As in `binary`.
                    let value = unsafe { &*value };
                    // With `super[key] = value` the two differ.
                    let done = receiver == object
                        && register!(object)
                            .with_object(|object| set_element_at_once(object, index, value))
                            == Some(true);
                    if !done {
                        return Some((opcode, pc));
                    }
                    pc = next;
                }
                // The `length` of an array stands first in its storage.
                Opcode::GetLengthProperty => {
                    let ([dst, object, _index], next) = read::<[u32; 3]>(code, pc + 1);
                    let length = register!(object).with_object(|object| {
                        object
                            .is_array()
                            .then(|| object.borrow().properties().storage[0].clone())
                    });
                    let Some(Some(length)) = length else {
                        return Some((opcode, pc));
                    };
                    set!(dst, length);
                    pc = next;
                }
                Opcode::GetName => {
                    let ([dst, index], next) = read::<[u32; 2]>(code, pc + 1);
                    let found = self.unchanged_binding(index as usize);
                    let Some(value) = found.and_then(|(env, binding)| env.get(binding)) else {
                        return Some((opcode, pc));
                    };
                    set!(dst, value);
                    pc = next;
                }
                // A read by name that the inline cache answers and that calls no getter.
                Opcode::GetPropertyByName => {
                    let ([dst, object, index], next) = read::<[u32; 3]>(code, pc + 1);
                    let ic = &self.vm.frame().code_block.ic[index as usize];
                    let Some(value) = get_cached(self.vm.get_register(object as usize), ic) else {
                        return Some((opcode, pc));
                    };
                    set!(dst, value);
                    pc = next;
                }
                // `this` that the frame holds already.
                Opcode::This => {
                    let frame = self.vm.frame();
                    if !frame.has_this_value_cached() {
                        return Some((opcode, pc));
                    }
                    let value = self.vm.stack.get_this(frame);
                    let ([dst], next) = read::<[u32; 1]>(code, pc + 1);
                    set!(dst, value);
                    pc = next;
                }
                Opcode::PutLexicalValue => {
                    let ([value, index], next) = read::<[u32; 2]>(code, pc + 1);
                    PutLexicalValue::operation((value.into(), index.into()), self);
                    pc = next;
                }
                Opcode::CheckReturn => {
                    if self.vm.frame().construct() {
                        return Some((opcode, pc));
                    }
                    pc += 1;
                }

                Opcode::StoreUndefined => store!(JsValue::undefined()),
                Opcode::StoreNull => store!(JsValue::null()),
                Opcode::StoreTrue => store!(JsValue::new(true)),
                Opcode::StoreFalse => store!(JsValue::new(false)),
                Opcode::StoreZero => store!(JsValue::new(0)),
                Opcode::StoreOne => store!(JsValue::new(1)),
                Opcode::StoreInt8 => store_number!(i8),
                Opcode::StoreInt16 => store_number!(i16),
                Opcode::StoreInt32 => store_number!(i32),

                Opcode::Jump => pc = read::<u32>(code, pc + 1).0 as usize,
                Opcode::JumpIfTrue | Opcode::LogicalOr => jump_if!(|value| value.to_boolean()),
                Opcode::JumpIfFalse | Opcode::LogicalAnd => jump_if!(|value| !value.to_boolean()),
                Opcode::JumpIfNotUndefined => jump_if!(|value| !value.is_undefined()),
                Opcode::JumpIfNullOrUndefined => jump_if!(|value| value.is_null_or_undefined()),
                Opcode::JumpIfNotLessThan => jump_unless!(opcode, lt_fast),
                Opcode::JumpIfNotLessThanOrEqual => jump_unless!(opcode, le_fast),

                Opcode::Add => binary!(opcode, add_fast),
                Opcode::Sub => binary!(opcode, sub_fast),
                Opcode::Mul => binary!(opcode, mul_fast),
                Opcode::BitAnd => binary!(opcode, bitand_fast),
                Opcode::BitOr => binary!(opcode, bitor_fast),
                Opcode::BitXor => binary!(opcode, bitxor_fast),
                Opcode::ShiftLeft => binary!(opcode, shl_fast),
                Opcode::ShiftRight => binary!(opcode, shr_fast),
                Opcode::UnsignedShiftRight => binary!(opcode, ushr_fast),
                Opcode::AddInt => binary_int!(opcode, add_fast),
                Opcode::SubInt => binary_int!(opcode, sub_fast),
                Opcode::BitAndInt => binary_int!(opcode, bitand_fast),
                Opcode::ShiftLeftInt => binary_int!(opcode, shl_fast),
                Opcode::ShiftRightInt => binary_int!(opcode, shr_fast),
                Opcode::UnsignedShiftRightInt => binary_int!(opcode, ushr_fast),
                Opcode::LessThan => compare!(opcode, lt_fast),
                Opcode::LessThanOrEq => compare!(opcode, le_fast),
                Opcode::GreaterThan => compare!(opcode, gt_fast),
                Opcode::GreaterThanOrEq => compare!(opcode, ge_fast),
                Opcode::BitNot => {
                    let ([value], next) = read::<[u32; 1]>(code, pc + 1);
                    let Some(bits) = register!(value).as_int32_cheap() else {
                        return Some((opcode, pc));
                    };
                    set!(value, JsValue::new(!bits));
                    pc = next;
                }
                Opcode::Eq => binary!(opcode, equals_fast),
                Opcode::NotEq => binary!(opcode, not_equals_fast),
                Opcode::StrictEq => strict!(true),
                Opcode::StrictNotEq => strict!(false),
                Opcode::Case => {
                    let ([address, value, condition], next) = read::<[u32; 3]>(code, pc + 1);
                    let value: *const JsValue = register!(value);
                    let condition: *const JsValue = register!(condition);
                    // SAFETY: As in `binary`.
                    let (value, condition) = unsafe { (&*value, &*condition) };
                    let equal = match (value.as_integer32(), condition.as_integer32()) {
                        (Some(value), Some(condition)) => value == condition,
                        _ => value.strict_equals(condition),
                    };
                    pc = if equal { address as usize } else { next };
                }
                Opcode::Inc | Opcode::Dec => {
                    let ([dst, src], next) = read::<[u32; 2]>(code, pc + 1);
                    let one = JsValue::new(1);
                    let value = if matches!(opcode, Opcode::Inc) {
                        register!(src).add_fast(&one)
                    } else {
                        register!(src).sub_fast(&one)
                    };
                    let Some(value) = value else {
                        return Some((opcode, pc));
                    };
                    set!(dst, value);
                    pc = next;
                }
                Opcode::LogicalNot => {
                    let ([value], next) = read::<[u32; 1]>(code, pc + 1);
                    let not = !register!(value).to_boolean();
                    set!(value, JsValue::new(not));
                    pc = next;
                }

                _ => return Some((opcode, pc)),
            }
        }
    }
}
