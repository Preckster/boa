use super::{
    IndexOperand, RegisterOperand,
    set::name::{verify_initialized, verify_mutable},
};
use crate::{Context, JsResult, JsValue, vm::opcode::Operation};
use boa_ast::scope::BindingLocatorScope;

pub(crate) mod class;
pub(crate) mod own_property;

pub(crate) use class::*;
pub(crate) use own_property::*;

/// `DefVar` implements the Opcode Operation for `Opcode::DefVar`
///
/// Operation:
///  - Declare `var` type variable.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DefVar;

impl DefVar {
    #[inline(always)]
    pub(super) fn operation(index: IndexOperand, context: &mut Context) {
        // TODO: spec specifies to return `empty` on empty vars, but we're trying to initialize.
        let binding_locator = context.vm.frame().code_block.bindings[usize::from(index)].clone();

        {
            let frame = context.vm.frame_mut();
            let global = frame.realm.environment();
            frame.environments.put_value_if_uninitialized(
                binding_locator.scope(),
                binding_locator.binding_index(),
                JsValue::undefined(),
                global,
            );
        }
    }
}

impl Operation for DefVar {
    const NAME: &'static str = "DefVar";
    const INSTRUCTION: &'static str = "INST - DefVar";
    const COST: u8 = 3;
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DefEvalVar;

impl DefEvalVar {
    #[inline(always)]
    pub(super) fn operation(index: IndexOperand, context: &mut Context) {
        let binding_locator = context.vm.frame().code_block.bindings[usize::from(index)].clone();

        if context.is_deleted_binding(&binding_locator) {
            context.restore_deleted_binding(&binding_locator);
        }

        {
            let frame = context.vm.frame_mut();
            let global = frame.realm.environment();
            frame.environments.put_value_if_uninitialized(
                binding_locator.scope(),
                binding_locator.binding_index(),
                JsValue::undefined(),
                global,
            );
        }
    }
}

impl Operation for DefEvalVar {
    const NAME: &'static str = "DefEvalVar";
    const INSTRUCTION: &'static str = "INST - DefEvalVar";
    const COST: u8 = 3;
}

/// `DefInitVar` implements the Opcode Operation for `Opcode::DefInitVar`
///
/// Operation:
///  - Declare and initialize a function argument.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DefInitVar;

impl DefInitVar {
    #[inline(always)]
    pub(super) fn operation(
        (value, index): (RegisterOperand, IndexOperand),
        context: &mut Context,
    ) -> JsResult<()> {
        let value = context.vm.get_register(value.into()).clone();
        if let Some((env, binding)) = context.unchanged_binding(index.into()) {
            env.set(binding, value);
            return Ok(());
        }

        let frame = context.vm.frame();
        let strict = frame.code_block.strict();
        let mut binding_locator = frame.code_block.bindings[usize::from(index)].clone();

        if context.is_deleted_binding(&binding_locator) {
            context.restore_deleted_binding(&binding_locator);
        }

        // The compiler leaves a name to be looked up here if it is a global `const` or was not found.
        let by_name = binding_locator.is_global();
        context.find_runtime_name(&mut binding_locator, index.into())?;
        if by_name {
            if binding_locator.scope() == BindingLocatorScope::GlobalDeclarative {
                verify_initialized(&mut binding_locator, context)?;
                // A global `const` is an error; the name is one of the global object, so there
                // is nothing to leave as it is.
                verify_mutable(&binding_locator, context)?;
            }
        } else {
            context.skip_undeclared_name(&mut binding_locator);
        }
        context.set_binding(&binding_locator, value.clone(), strict)?;

        Ok(())
    }
}

impl Operation for DefInitVar {
    const NAME: &'static str = "DefInitVar";
    const INSTRUCTION: &'static str = "INST - DefInitVar";
    const COST: u8 = 3;
}

/// `PutLexicalValue` implements the Opcode Operation for `Opcode::PutLexicalValue`
///
/// Operation:
///  - Initialize a lexical binding.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PutLexicalValue;

impl PutLexicalValue {
    #[inline(always)]
    pub(super) fn operation(
        (value, index): (RegisterOperand, IndexOperand),
        context: &mut Context,
    ) {
        let value = context.vm.get_register(value.into()).clone();
        let frame = context.vm.frame_mut();
        let binding_locator = &frame.code_block.bindings[usize::from(index)];
        frame.environments.put_lexical_value(
            binding_locator.scope(),
            binding_locator.binding_index(),
            value,
            frame.realm.environment(),
        );
    }
}

impl Operation for PutLexicalValue {
    const NAME: &'static str = "PutLexicalValue";
    const INSTRUCTION: &'static str = "INST - PutLexicalValue";
    const COST: u8 = 3;
}
