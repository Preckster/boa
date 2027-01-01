//! TRIAL (#561, not for merging): a call and a return that do only what is needed.
//!
//! A call of an ordinary script function by script stays in the loop of the machine. Its frame is written field
//! by field into its place in the list of frames, and borrows code, realm, script and environments from the
//! function object, which stays on the value stack below the frame. All that can be known when the function is
//! compiled is one flag ([`CodeBlockFlags::PLAIN`]). Every other call goes to the handler, as before.

use std::sync::atomic::Ordering;


use super::{
    ActiveRunnable, CallFrame, CallFrameFlags, CodeBlockFlags, Opcode, OperatorBody,
    opcode::RegisterOperand,
};
use crate::{
    Context, JsObject, JsResult, JsValue,
    builtins::function::{OrdinaryFunction, ThisMode, function_call},
    environments::{EnvironmentStack, FunctionSlots, ThisBindingStatus},
    object::internal_methods::{CallValue, InternalMethodCallContext},
    vm::opcode::Argument,
};

/// The data of an ordinary function, without the borrow of the object being counted.
#[inline(always)]
fn ordinary_function(object: &JsObject) -> Option<*const OrdinaryFunction> {
    type Call = fn(&JsObject, usize, &mut InternalMethodCallContext<'_>) -> JsResult<CallValue>;
    if object.vtable().__call__ as usize != (function_call as Call) as usize {
        return None;
    }
    Some(object.function_data())
}

impl Context {
    /// Makes the call that is on top of the stack: `false`, with nothing done, if it needs the handler.
    #[cfg_attr(bare_inline, inline(always))]
    #[cfg_attr(not(bare_inline), inline(never))]
    pub(super) fn bare_call(&mut self, argument_count: usize, next: usize) -> bool {
        #[cfg(bare_safe)]
        return self.safe_call(argument_count, next);
        #[cfg(not(bare_safe))]
        self.raw_call(argument_count, next)
    }

    #[cfg(not(bare_safe))]
    #[inline(always)]
    fn raw_call(&mut self, argument_count: usize, next: usize) -> bool {
        let vm = &mut self.vm;
        let height = vm.stack.stack.len();
        let first_argument = height - argument_count;
        let slots = vm.stack.stack.as_mut_ptr();
        // SAFETY: The compiler pushed `this`, the function and the arguments.
        let (this, function_value) =
            unsafe { (slots.add(first_argument - 2), &*slots.add(first_argument - 1)) };
        // PART 4: finding the function without counting a handle and a borrow.
        #[cfg(not(bare_no_find))]
        let function = {
            let Some(Some(function)) = function_value.with_object(ordinary_function) else {
                return false;
            };
            // SAFETY: The object is on the stack, and its data is not borrowed for a change while script runs.
            unsafe { &*function }
        };
        #[cfg(bare_no_find)]
        let object = function_value.as_object();
        #[cfg(bare_no_find)]
        let Some(function) = object.as_ref().and_then(|object| object.downcast_ref::<OrdinaryFunction>()) else {
            return false;
        };
        let code = &function.code;
        let code_flags = code.flags.get();
        if !code_flags.contains(CodeBlockFlags::PLAIN) {
            // PART 1: bodies of one operator answered here.
            return match code.operator_body() {
                Some(body) if cfg!(not(bare_no_operator)) => {
                    self.bare_operator(body, argument_count, next)
                }
                _ => false,
            };
        }
        let depth = vm.frames.len();
        let registers = code.register_count as usize;
        // The limits, the interrupt, and room in both lists: the handler throws or makes room.
        if vm.interrupt.load(Ordering::Relaxed)
            || depth - 1 + vm.host_call_depth >= vm.runtime_limits.recursion_limit()
            || height >= vm.runtime_limits.stack_size_limit()
            || (cfg!(not(bare_no_place))
                && (depth == vm.frames.capacity() || height + registers > vm.stack.stack.capacity()))
            || function.script_or_module.is_none()
        {
            return false;
        }

        let lexical_this = code.this_mode == ThisMode::Lexical;
        let mut flags = if cfg!(bare_counted) {
            CallFrameFlags::empty()
        } else {
            CallFrameFlags::LENT
        };
        // SAFETY: `this` is on the stack.
        if !lexical_this {
            if code_flags.contains(CodeBlockFlags::STRICT) || unsafe { (*this).is_object() } {
                flags |= CallFrameFlags::THIS_VALUE_CACHED;
            } else if code_flags.has_function_scope() {
                // The scope keeps `this`, so it is made an object now.
                if unsafe { !(*this).is_null_or_undefined() } {
                    return false;
                }
                unsafe { *this = function.realm.global_this().clone().into() };
                flags |= CallFrameFlags::THIS_VALUE_CACHED;
            } else if cfg!(bare_this) {
                // For comparison: `this` is made an object at each call, as before.
                if unsafe { !(*this).is_null_or_undefined() } {
                    return false;
                }
                unsafe { *this = function.realm.global_this().clone().into() };
                flags |= CallFrameFlags::THIS_VALUE_CACHED;
            } else {
                flags |= CallFrameFlags::THIS_PENDING;
            }
        }

        let moved = code.moved_arguments as usize;
        // PART 3 left out: the frame and the registers as `function_call` writes them.
        #[cfg(bare_no_place)]
        {
            let first_moved = code.first_moved as usize;
            vm.frame_mut().pc = next as u32;
            vm.push_plain(&function, argument_count, flags, moved, first_moved);
        }
        #[cfg(not(bare_no_place))]
        {
        // Each function call starts with an implicit `undefined` return value.
        vm.return_value = JsValue::undefined();

        // SAFETY: There is room for the registers, the compiler gives registers below their number, and the
        // arguments that move leave `undefined` behind.
        unsafe {
            let first = slots.add(height);
            for i in 0..registers {
                first.add(i).write(JsValue::undefined());
            }
            let to = first.add(code.first_moved as usize);
            for i in 0..moved.min(argument_count) {
                std::ptr::swap(to.add(i), slots.add(first_argument + i));
            }
            vm.stack.stack.set_len(height + registers);
        }

        // SAFETY: There is room for one more frame, and every field is written before it counts as there. What
        // is lent stays as it is while the function object is on the stack.
        unsafe {
            let frame = vm.frames.as_mut_ptr().add(depth);
            (*frame.sub(1)).pc = next as u32;
            (&raw mut (*frame).code_block).write(if cfg!(bare_counted) {
                function.code.clone()
            } else {
                std::ptr::read(&raw const function.code)
            });
            // One `GetArgument` is an opcode and two operands of four bytes.
            (&raw mut (*frame).pc).write(9 * moved as u32);
            (&raw mut (*frame).fp).write(first_argument as u32 - CallFrame::FUNCTION_PROLOGUE);
            (&raw mut (*frame).argument_count).write(argument_count as u32);
            (&raw mut (*frame).env_fp).write(function.environments.len() as u32);
            (&raw mut (*frame).rp).write(height as u32);
            (&raw mut (*frame).iterators).write(thin_vec::ThinVec::new());
            (&raw mut (*frame).binding_stack).write(thin_vec::ThinVec::new());
            (&raw mut (*frame).loop_iteration_count).write(0);
            if cfg!(bare_counted) {
                (&raw mut (*frame).active_runnable).write(function.script_or_module.clone());
                (&raw mut (*frame).environments).write(function.environments.clone().into());
                (&raw mut (*frame).realm).write(function.realm.clone());
            } else {
                (&raw mut (*frame).active_runnable).write(std::ptr::read::<Option<ActiveRunnable>>(
                    &raw const function.script_or_module,
                ));
                EnvironmentStack::lend(&function.environments, &raw mut (*frame).environments);
                (&raw mut (*frame).realm).write(std::ptr::read(&raw const function.realm));
            }
            (&raw mut (*frame).own_realm).write(None);
            (&raw mut (*frame).flags).write(flags);
            vm.frames.set_len(depth + 1);
        }
        }

        #[cfg(bare_no_find)]
        drop(function);
        if code_flags.has_function_scope() {
            self.bare_scope(lexical_this);
        }
        true
    }

    /// A call of a function that only applies one operator: its value, without a frame.
    #[inline(never)]
    pub(super) fn bare_operator(&mut self, body: &OperatorBody, argument_count: usize, next: usize) -> bool {
        if self.vm.interrupt.load(Ordering::Relaxed) || self.check_runtime_limits().is_err() {
            return false;
        }
        // Between Numbers no operator throws.
        let Ok(Some(value)) = body.value(argument_count, self) else {
            return false;
        };
        self.vm.stack.drop_call(argument_count);
        self.vm.frame_mut().pc = next as u32;
        self.give(value);
        true
    }

    /// Hands the result of a call to the frame on top: its next opcode most often takes it.
    #[inline(always)]
    pub(super) fn give(&mut self, result: JsValue) {
        let vm = &mut self.vm;
        let caller = vm.frame_mut();
        let bytes = &caller.code_block.bytecode.bytes;
        let pc = caller.pc as usize;
        match bytes.get(pc).copied() {
            Some(byte) if byte == Opcode::PopIntoRegister as u8 => {
                let (register, next) = RegisterOperand::decode(bytes, pc + 1);
                caller.pc = next as u32;
                #[cfg(test)]
                super::RESULTS_AT_ONCE.set(super::RESULTS_AT_ONCE.get() + 1);
                vm.set_register(register.into(), result);
            }
            Some(byte) if byte == Opcode::Pop as u8 => caller.pc += 1,
            _ => vm.stack.stack.push(result),
        }
    }

    /// The scope of the function whose frame was just made.
    #[inline(never)]
    pub(super) fn bare_scope(&mut self, lexical_this: bool) {
        let vm = &mut self.vm;
        let frame = vm.frames.last_mut().expect("frame must exist");
        let this = if lexical_this {
            ThisBindingStatus::Lexical
        } else {
            ThisBindingStatus::Initialized(vm.stack.get_this(frame))
        };
        let function = vm.stack.get_function(frame).expect("it was called");
        let scope = frame.code_block.constant_scope(0);
        frame.environments.push_function(
            scope,
            FunctionSlots::new(this, function, None),
            frame.realm.environment(),
            &mut vm.spare_environments,
        );
    }

    /// Returns from a frame of [`Self::bare_call`], with the value of the register at this place of the stack or
    /// with the accumulator: `false`, with nothing done, if it needs the handler.
    #[cfg_attr(bare_inline, inline(always))]
    #[cfg_attr(not(bare_inline), inline(never))]
    pub(super) fn bare_return(&mut self, from: Option<usize>) -> bool {
        const ASKED: CallFrameFlags = CallFrameFlags::LENT
            .union(CallFrameFlags::CONSTRUCT)
            .union(CallFrameFlags::EXIT_EARLY);
        #[cfg(bare_safe)]
        return self.safe_return(from);
        // PART 2 left out: the result goes through the accumulator and `handle_return`.
        #[cfg(all(bare_no_return, not(bare_safe)))]
        return self.old_return(from);
        if cfg!(bare_counted) {
            return self.counted_return(from);
        }
        let vm = &mut self.vm;
        let depth = vm.frames.len();
        // SAFETY: There is always a frame, and a lent one has a caller.
        let frame = unsafe { &mut *vm.frames.as_mut_ptr().add(depth - 1) };
        if frame.flags.intersection(ASKED).bits() != CallFrameFlags::LENT.bits()
            || !frame.environments.is_lent()
            || frame.iterators.capacity() != 0
            || frame.binding_stack.capacity() != 0
            || frame.own_realm.is_some()
        {
            return false;
        }
        let result = match from {
            // SAFETY: A register of the frame.
            Some(place) => unsafe { std::mem::take(vm.stack.stack.get_unchecked_mut(place)) },
            None => std::mem::take(&mut vm.return_value),
        };
        if frame.environments.has_open_list() {
            frame.environments.recycle(&mut vm.spare_environments);
        }
        let fp = frame.fp as usize;
        // SAFETY: What is left in the frame is lent or empty lists without memory: nothing to drop.
        unsafe { vm.frames.set_len(depth - 1) };
        vm.stack.stack.truncate(fp);

        self.give(result);
        true
    }

    /// For comparison: the short way out of the frame, and then all that a return does today.
    #[cfg(bare_no_return)]
    #[inline(always)]
    fn old_return(&mut self, from: Option<usize>) -> bool {
        let vm = &mut self.vm;
        if vm.frames.len() < 3
            || vm
                .frame()
                .flags
                .intersects(CallFrameFlags::CONSTRUCT | CallFrameFlags::EXIT_EARLY)
        {
            return false;
        }
        if let Some(place) = from {
            // SAFETY: A register of the frame.
            let value = unsafe { std::mem::take(vm.stack.stack.get_unchecked_mut(place)) };
            vm.set_return_value(value);
        }
        self.handle_return().is_continue()
    }

    /// For comparison: [`Self::bare_return`] from a frame whose pointers are counted, which is dropped as before.
    #[inline(always)]
    fn counted_return(&mut self, from: Option<usize>) -> bool {
        let vm = &mut self.vm;
        let frame = vm.frame();
        if vm.frames.len() < 3
            || frame
                .flags
                .intersects(CallFrameFlags::CONSTRUCT | CallFrameFlags::EXIT_EARLY)
        {
            return false;
        }
        let fp = frame.fp as usize;
        let result = match from {
            // SAFETY: A register of the frame.
            Some(place) => unsafe { std::mem::take(vm.stack.stack.get_unchecked_mut(place)) },
            None => std::mem::take(&mut vm.return_value),
        };
        vm.stack.stack.truncate(fp);
        vm.drop_frame();
        self.give(result);
        true
    }
}

