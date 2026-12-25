use boa_ast::scope::{BindingLocator, BindingLocatorScope};

use crate::{
    Context, JsError, JsExpect, JsNativeError, JsResult, JsString, JsValue,
    environments::EnvironmentRef,
    vm::opcode::{IndexOperand, Operation, RegisterOperand},
};

/// `ThrowMutateImmutable` implements the Opcode Operation for `Opcode::ThrowMutateImmutable`
///
/// Operation:
///  - Throws an error because the binding access is illegal.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ThrowMutateImmutable;

impl ThrowMutateImmutable {
    #[inline(always)]
    pub(crate) fn operation(index: IndexOperand, context: &mut Context) -> JsError {
        let name = context
            .vm
            .frame()
            .code_block()
            .constant_string(index.into());

        mutate_immutable_error(&name)
    }
}

fn mutate_immutable_error(name: &JsString) -> JsError {
    JsNativeError::typ()
        .with_message(format!(
            "cannot mutate an immutable binding '{}'",
            name.to_std_string_escaped()
        ))
        .into()
}

impl Operation for ThrowMutateImmutable {
    const NAME: &'static str = "ThrowMutateImmutable";
    const INSTRUCTION: &'static str = "INST - ThrowMutateImmutable";
    const COST: u8 = 2;
}

/// `SetName` implements the Opcode Operation for `Opcode::SetName`
///
/// Operation:
///  - Find a binding on the environment chain and assign its value.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SetName;

impl SetName {
    #[inline(always)]
    pub(crate) fn operation(
        (value, index): (RegisterOperand, IndexOperand),
        context: &mut Context,
    ) -> JsResult<()> {
        let value = context.vm.get_register(value.into()).clone();
        if let Some((env, binding)) = context.unchanged_binding(index.into())
            && env.is_initialized(binding)
        {
            env.set(binding, value);
            return Ok(());
        }
        Self::look_up(value, index, context)
    }

    /// The way for a variable that is not simply a value in its environment.
    #[inline(never)]
    fn look_up(value: JsValue, index: IndexOperand, context: &mut Context) -> JsResult<()> {
        let code_block = context.vm.frame().code_block();
        let mut binding_locator = code_block.bindings[usize::from(index)].clone();
        let strict = code_block.strict();

        // The compiler leaves a name to be looked up here if it is a global `const` or was not found.
        if binding_locator.is_global() {
            context.find_runtime_name(&mut binding_locator, index.into())?;
        } else {
            context.find_runtime_binding(&mut binding_locator)?;
        }
        verify_initialized(&mut binding_locator, context)?;
        // A variable of an `eval` that is not there can stand for a `const` too.
        if verify_mutable(&binding_locator, context)? {
            context.set_binding(&binding_locator, value, strict)?;
        }

        Ok(())
    }
}

impl Operation for SetName {
    const NAME: &'static str = "SetName";
    const INSTRUCTION: &'static str = "INST - SetName";
    const COST: u8 = 4;
}

/// `SetVarName` implements the Opcode Operation for `Opcode::SetVarName`
///
/// Operation:
///  - Assign a value to a binding of the variable environment, past the object of a `with`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SetVarName;

impl SetVarName {
    #[inline(always)]
    pub(crate) fn operation(
        (value, index): (RegisterOperand, IndexOperand),
        context: &mut Context,
    ) -> JsResult<()> {
        let value = context.vm.get_register(value.into()).clone();
        let code_block = context.vm.frame().code_block();
        let mut binding_locator = code_block.bindings[usize::from(index)].clone();
        let strict = code_block.strict();

        context.find_runtime_var(&mut binding_locator)?;
        verify_initialized(&mut binding_locator, context)?;
        if verify_mutable(&binding_locator, context)? {
            context.set_binding(&binding_locator, value, strict)?;
        }

        Ok(())
    }
}

impl Operation for SetVarName {
    const NAME: &'static str = "SetVarName";
    const INSTRUCTION: &'static str = "INST - SetVarName";
    const COST: u8 = 4;
}

/// `SetNameByLocator` implements the Opcode Operation for `Opcode::SetNameByLocator`
///
/// Operation:
///  - Assigns a value to the binding pointed by the `current_binding` of the current frame.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SetNameByLocator;

impl SetNameByLocator {
    #[inline(always)]
    pub(crate) fn operation(value: RegisterOperand, context: &mut Context) -> JsResult<()> {
        let frame = context.vm.frame_mut();
        let strict = frame.code_block.strict();
        let mut binding_locator = frame
            .binding_stack
            .pop()
            .js_expect("locator should have been popped before")?;
        let value = context.vm.get_register(value.into()).clone();

        if context.is_deleted_binding(&binding_locator) {
            context.find_runtime_binding(&mut binding_locator)?;
        }

        verify_initialized(&mut binding_locator, context)?;
        if verify_mutable(&binding_locator, context)? {
            context.set_binding(&binding_locator, value.clone(), strict)?;
        }

        Ok(())
    }
}

impl Operation for SetNameByLocator {
    const NAME: &'static str = "SetNameByLocator";
    const INSTRUCTION: &'static str = "INST - SetNameByLocator";
    const COST: u8 = 4;
}

/// `SetNameUnlessImmutable` implements the Opcode Operation for `Opcode::SetNameUnlessImmutable`
///
/// Operation:
///  - Assigns a value to the variable that the `current_binding` of the current frame names, unless it
///    is the immutable binding that the compiler found. That one is left as it is, with an error if
///    `throws` says so.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SetNameUnlessImmutable;

impl SetNameUnlessImmutable {
    #[inline(always)]
    pub(crate) fn operation(
        (value, index, throws): (RegisterOperand, IndexOperand, IndexOperand),
        context: &mut Context,
    ) -> JsResult<()> {
        let frame = context.vm.frame_mut();
        let strict = frame.code_block.strict();
        let mut binding_locator = frame
            .binding_stack
            .pop()
            .js_expect("locator should have been popped before")?;
        let value = context.vm.get_register(value.into()).clone();

        if context.is_deleted_binding(&binding_locator) {
            context.find_runtime_binding(&mut binding_locator)?;
        }

        verify_initialized(&mut binding_locator, context)?;

        if binding_locator == context.vm.frame().code_block.bindings[usize::from(index)] {
            if u32::from(throws) != 0 {
                return Err(mutate_immutable_error(binding_locator.name()));
            }
            return Ok(());
        }

        // The binding of the compiler, or another immutable one, found again at run time.
        if verify_mutable(&binding_locator, context)? {
            context.set_binding(&binding_locator, value, strict)?;
        }
        Ok(())
    }
}

impl Operation for SetNameUnlessImmutable {
    const NAME: &'static str = "SetNameUnlessImmutable";
    const INSTRUCTION: &'static str = "INST - SetNameUnlessImmutable";
    const COST: u8 = 4;
}

/// `PopLocator` implements the Opcode Operation for `Opcode::PopLocator`
///
/// Operation:
///  - Drops the `current_binding` of the current frame: nothing is written to it after all.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PopLocator;

impl PopLocator {
    #[inline(always)]
    pub(crate) fn operation((): (), context: &mut Context) {
        context.vm.frame_mut().binding_stack.pop();
    }
}

impl Operation for PopLocator {
    const NAME: &'static str = "PopLocator";
    const INSTRUCTION: &'static str = "INST - PopLocator";
    const COST: u8 = 1;
}

/// Whether the binding pointed by `locator` is to be written: not the name of a function
/// expression, which sloppy code leaves as it is. A global `const` and any other immutable
/// binding is an error.
///
/// The compiler knows all immutable bindings but the global ones and those that a name can come to
/// stand for when a variable of an `eval` is not there.
pub(crate) fn verify_mutable(locator: &BindingLocator, context: &Context) -> JsResult<bool> {
    if let Some(strict_binding) = locator.read_only() {
        if strict_binding || context.vm.frame().code_block.strict() {
            return Err(mutate_immutable_error(locator.name()));
        }
        return Ok(false);
    }
    if locator.scope() == BindingLocatorScope::GlobalDeclarative
        && context
            .realm()
            .global_names()
            .is_immutable(locator.binding_index())
    {
        return Err(mutate_immutable_error(locator.name()));
    }
    Ok(true)
}

/// Checks that the binding pointed by `locator` exists and is initialized.
///
/// The locator is corrected if it names a global binding that is not declared yet.
#[inline]
pub(crate) fn verify_initialized(
    locator: &mut BindingLocator,
    context: &mut Context,
) -> JsResult<()> {
    if context.is_initialized_binding(locator)? {
        return Ok(());
    }
    verify_undeclared(locator, context)
}

/// Checks a binding that has no value: a name that is not declared yet can be a property of the global
/// object.
fn verify_undeclared(locator: &mut BindingLocator, context: &mut Context) -> JsResult<()> {
    if !(context.skip_undeclared_name(locator) && context.is_initialized_binding(locator)?) {
        let key = locator.name();
        let strict = context.vm.frame().code_block.strict();

        let message = match locator.scope() {
            BindingLocatorScope::GlobalObject if strict => Some(format!(
                "cannot assign to uninitialized global property `{}`",
                key.to_std_string_escaped()
            )),
            BindingLocatorScope::GlobalObject => None,
            BindingLocatorScope::GlobalDeclarative => Some(format!(
                "cannot assign to uninitialized binding `{}`",
                key.to_std_string_escaped()
            )),
            BindingLocatorScope::Stack(index) => match context.environment_expect(index) {
                EnvironmentRef::Declarative(_) => Some(format!(
                    "cannot assign to uninitialized binding `{}`",
                    key.to_std_string_escaped()
                )),
                EnvironmentRef::Object(_) if strict => Some(format!(
                    "cannot assign to uninitialized property `{}`",
                    key.to_std_string_escaped()
                )),
                EnvironmentRef::Object(_) => None,
            },
        };

        if let Some(message) = message {
            return Err(JsNativeError::reference().with_message(message).into());
        }
    }

    Ok(())
}
