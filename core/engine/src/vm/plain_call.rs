//! The short way for a call of a plain function and for its return.
//!
//! A plain function is an ordinary script function: not a class constructor, not `async`, not a generator, not
//! still to be parsed and not one that a call with Numbers runs without a frame. The compiler notes that in one
//! flag ([`CodeBlockFlags::PLAIN`](super::CodeBlockFlags)). A call of such a function by script, and a return
//! from it to script, need no handler. Everything else goes to the handler, which finds nothing changed: so it
//! is also the handler that throws at the limits and for the interrupt, at the same place as before.

use crate::{
    Context, builtins::function::OrdinaryFunction, builtins::function::enter_function,
};

/// The bytes of one `GetArgument`: the opcode and two operands.
pub(crate) const GET_ARGUMENT_BYTES: u32 = 9;

impl Context {
    #[cfg(plain_run)]
    #[inline]
    pub(crate) fn plain_step(&mut self, opcode: super::Opcode, pc: usize) -> bool {
        use super::{Opcode, opcode::args::read};
        let code = &self.vm.frame().code_block.bytecode.bytes;
        match opcode {
            Opcode::Call => {
                let ([count], next) = read::<[u32; 1]>(code, pc + 1);
                self.plain_call(count as usize, next)
            }
            Opcode::ReturnFrom => {
                let ([src], _) = read::<[u32; 1]>(code, pc + 1);
                self.plain_return(Some(src as usize))
            }
            Opcode::Return => self.plain_return(None),
            _ => false,
        }
    }

    /// Makes the call that is on top of the stack, if it is of a plain function. `next` is the place after the
    /// call. `false`: it needs the handler, and nothing was done.
    #[inline(never)]
    pub(crate) fn plain_call(&mut self, argument_count: usize, next: usize) -> bool {
        let Some(object) = self
            .vm
            .stack
            .calling_convention_get_function(argument_count)
            .as_object()
        else {
            return false;
        };
        let Some(function) = object.downcast_ref::<OrdinaryFunction>() else {
            return false;
        };
        let code = &function.code;
        if !code.is_plain()
            || self.check_interrupt().is_err()
            || self.check_runtime_limits().is_err()
        {
            return false;
        }

        let code = code.clone();
        let realm = function.realm().clone();
        let environments = function.environments.clone();
        let script_or_module = function.script_or_module.clone();
        drop(function);

        let (moved, first_moved) = (code.moved_arguments, code.first_moved);
        self.vm.frame_mut().pc = next as u32;
        enter_function(
            &object,
            argument_count,
            code,
            realm,
            environments,
            script_or_module,
            self,
        );

        // The code begins by moving arguments into registers: that is done here, and it starts after that.
        if moved != 0 {
            let vm = &mut self.vm;
            let frame = vm.frames.last_mut().expect("frame must exist");
            frame.pc = u32::from(moved) * GET_ARGUMENT_BYTES;
            let from = (frame.fp + super::CallFrame::FUNCTION_PROLOGUE) as usize;
            let to = (frame.rp + first_moved) as usize;
            for i in 0..argument_count.min(usize::from(moved)) {
                vm.stack.stack.swap(from + i, to + i);
            }
        }
        true
    }

    /// Returns from a plain function to the script that called it, with the value of the register `from`, or
    /// with the accumulator. `false`: it needs the handler, and nothing was done.
    #[inline(never)]
    pub(crate) fn plain_return(&mut self, from: Option<usize>) -> bool {
        let frame = self.vm.frame();
        if frame.construct() || frame.exit_early() || !frame.code_block.is_plain() {
            return false;
        }
        if let Some(register) = from {
            let value = self.vm.take_register(register);
            self.vm.set_return_value(value);
        }
        // Without `exit_early` the run goes on.
        let flow = self.handle_return();
        debug_assert!(flow.is_continue());
        true
    }
}
