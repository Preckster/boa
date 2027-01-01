//! TRIAL (#561, not for merging): the call and the return of `bare_call.rs` with counted pointers and without
//! unsafe code of their own.
#![forbid(unsafe_code)]
#![allow(dead_code)]

use std::sync::atomic::Ordering;

use super::{CallFrame, CallFrameFlags, CodeBlockFlags, Vm};
use crate::{
    Context,
    builtins::function::{OrdinaryFunction, ThisMode},
};

enum Found {
    Plain { scope: bool, lexical_this: bool },
    Operator(boa_gc::Gc<super::CodeBlock>),
    Other,
}

impl Vm {
    /// Pushes the frame of a plain function as `function_call` does, and moves the arguments into it.
    #[inline(always)]
    pub(super) fn push_plain(
        &mut self,
        function: &OrdinaryFunction,
        argument_count: usize,
        flags: CallFrameFlags,
        moved: usize,
        first_moved: usize,
    ) {
        let code = function.code.clone();
        let script = function.script_or_module.clone();
        let environments = function.environments.clone();
        let realm = function.realm.clone();
        let env_fp = environments.len() as u32;
        self.push_frame_with(move || {
            CallFrame::new(code, script, environments.into(), realm)
                .with_argument_count(argument_count as u32)
                .with_env_fp(env_fp)
                .with_flags(flags)
        });
        let frame = self.frames.last_mut().expect("it was pushed");
        // One `GetArgument` is an opcode and two operands of four bytes.
        frame.pc = 9 * moved as u32;
        let to = frame.rp as usize;
        let from = to - argument_count;
        for i in 0..moved.min(argument_count) {
            self.stack.stack.swap(from + i, to + first_moved + i);
        }
    }
}

impl Context {
    #[inline(always)]
    pub(super) fn safe_call(&mut self, argument_count: usize, next: usize) -> bool {
        let vm = &mut self.vm;
        let height = vm.stack.stack.len();
        let first_argument = height - argument_count;
        if vm.interrupt.load(Ordering::Relaxed)
            || vm.frames.len() - 1 + vm.host_call_depth >= vm.runtime_limits.recursion_limit()
            || height >= vm.runtime_limits.stack_size_limit()
        {
            return false;
        }
        // The function leaves its place on the stack while the frame is made, so that no handle is counted.
        let function_value = std::mem::take(&mut vm.stack.stack[first_argument - 1]);
        let found = function_value
            .with_object(|object| {
                let Some(function) = object.downcast_ref::<OrdinaryFunction>() else {
                    return Found::Other;
                };
                let code = &function.code;
                let code_flags = code.flags.get();
                if !code_flags.contains(CodeBlockFlags::PLAIN) {
                    return match code.operator_body() {
                        Some(_) => Found::Operator(code.clone()),
                        None => Found::Other,
                    };
                }
                if function.script_or_module.is_none() {
                    return Found::Other;
                }
                let lexical_this = code.this_mode == ThisMode::Lexical;
                let mut flags = CallFrameFlags::empty();
                if !lexical_this {
                    let this = &mut vm.stack.stack[first_argument - 2];
                    if !code_flags.contains(CodeBlockFlags::STRICT) && !this.is_object() {
                        if !this.is_null_or_undefined() {
                            return Found::Other;
                        }
                        *this = function.realm.global_this().clone().into();
                    }
                    flags |= CallFrameFlags::THIS_VALUE_CACHED;
                }
                vm.frame_mut().pc = next as u32;
                let (moved, first_moved) = (code.moved_arguments as usize, code.first_moved as usize);
                vm.push_plain(&function, argument_count, flags, moved, first_moved);
                Found::Plain {
                    scope: code_flags.has_function_scope(),
                    lexical_this,
                }
            })
            .unwrap_or(Found::Other);
        vm.stack.stack[first_argument - 1] = function_value;
        match found {
            Found::Plain { scope, lexical_this } => {
                if scope {
                    self.bare_scope(lexical_this);
                }
                true
            }
            Found::Operator(code) => code
                .operator_body()
                .is_some_and(|body| self.bare_operator(body, argument_count, next)),
            Found::Other => false,
        }
    }

    /// `from` is a place of the stack.
    #[inline(always)]
    pub(super) fn safe_return(&mut self, from: Option<usize>) -> bool {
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
            Some(place) => std::mem::take(&mut vm.stack.stack[place]),
            None => vm.take_return_value(),
        };
        vm.stack.stack.truncate(fp);
        vm.drop_frame();
        self.give(result);
        true
    }

    /// The call and the return between the loop of the simple opcodes and the handlers: that loop then never
    /// changes the frame, as its unsafe code asks.
    #[inline(always)]
    pub(super) fn step_outside(&mut self, opcode: super::Opcode, pc: usize) -> bool {
        use super::{
            Opcode,
            opcode::{Argument, IndexOperand, RegisterOperand},
        };
        let frame = self.vm.frame();
        let code = &frame.code_block.bytecode.bytes;
        match opcode {
            Opcode::Call => {
                let (count, next) = IndexOperand::decode(code, pc + 1);
                self.bare_call(count.into(), next)
            }
            Opcode::ReturnFrom => {
                let (src, _) = RegisterOperand::decode(code, pc + 1);
                let place = frame.rp as usize + usize::from(src);
                self.bare_return(Some(place))
            }
            Opcode::Return => self.bare_return(None),
            _ => false,
        }
    }
}
