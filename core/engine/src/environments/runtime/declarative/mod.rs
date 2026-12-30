mod bindings;
mod function;
mod module;

pub(crate) use function::{FunctionEnvironment, FunctionSlots, ThisBindingStatus};
pub(crate) use module::ModuleEnvironment;

use self::bindings::BindingList;
use crate::{JsResult, JsValue};
use boa_ast::scope::Scope;
use boa_gc::{Finalize, Trace};
use std::cell::Cell;

/// A declarative environment holds binding values at runtime.
///
/// Bindings are stored in a fixed size list of optional values.
/// If a binding is not initialized, the value is `None`.
///
/// Optionally, an environment can hold a `this` value.
/// The `this` value is present only if the environment is a function environment.
///
/// Code evaluation at runtime (e.g. the `eval` built-in function) can add
/// bindings to existing, compiled function environments.
/// This makes it impossible to determine the location of all bindings at compile time.
/// To dynamically check for added bindings at runtime, a reference to the
/// corresponding compile time environment is needed.
///
/// Checking all environments for potential added bindings at runtime on every get/set
/// would offset the performance improvement of determining binding locations at compile time.
/// To minimize this, each environment holds a `poisoned` flag.
/// If bindings where added at runtime, the current environment and all inner environments
/// are marked as poisoned.
/// All poisoned environments have to be checked for added bindings.
/// Module Environments are never poisoned as they run in strict mode.
#[derive(Debug, Trace, Finalize)]
pub(crate) struct DeclarativeEnvironment {
    /// The values of the variables. Empty in a module environment, which has a list of its own.
    bindings: BindingList,
    kind: DeclarativeEnvironmentKind,
    #[unsafe_ignore_trace]
    poisoned: Cell<bool>,
    with: bool,
}

impl DeclarativeEnvironment {
    /// Creates a new global `DeclarativeEnvironment`.
    pub(crate) fn global() -> Self {
        Self {
            bindings: BindingList::default(),
            kind: DeclarativeEnvironmentKind::Global,
            poisoned: Cell::new(false),
            with: false,
        }
    }

    /// Creates a new environment for a block with `count` variables, in the memory of an old list of values.
    #[inline]
    pub(crate) fn lexical(
        memory: Vec<Option<JsValue>>,
        count: u32,
        poisoned: bool,
        with: bool,
    ) -> Self {
        Self {
            bindings: BindingList::new(memory, count),
            kind: DeclarativeEnvironmentKind::Lexical,
            poisoned: Cell::new(poisoned),
            with,
        }
    }

    /// Creates a new environment for a call, in the memory of an old list of values.
    #[inline]
    pub(crate) fn function(
        memory: Vec<Option<JsValue>>,
        scope: Scope,
        slots: FunctionSlots,
        poisoned: bool,
        with: bool,
    ) -> Self {
        let count = scope.num_bindings_non_local();
        Self {
            bindings: BindingList::new(memory, count),
            kind: DeclarativeEnvironmentKind::Function(FunctionEnvironment::new(
                count, slots, scope,
            )),
            poisoned: Cell::new(poisoned),
            with,
        }
    }

    /// Creates a new environment for a module.
    pub(crate) fn module(scope: Scope) -> Self {
        let count = scope.num_bindings_non_local();
        let kind = DeclarativeEnvironmentKind::Module(ModuleEnvironment::new(count, scope));
        let (poisoned, with) = (false, false);
        Self {
            bindings: BindingList::default(),
            kind,
            poisoned: Cell::new(poisoned),
            with,
        }
    }

    /// Returns a reference to the kind of the environment.
    pub(crate) const fn kind(&self) -> &DeclarativeEnvironmentKind {
        &self.kind
    }

    /// Returns whether this environment is a function environment.
    pub(crate) fn is_function(&self) -> bool {
        matches!(self.kind(), DeclarativeEnvironmentKind::Function(_))
    }

    /// Drops the values and takes the memory of their list.
    #[inline]
    pub(super) fn take_memory(&mut self) -> Vec<Option<JsValue>> {
        self.bindings.take_memory()
    }

    /// Gets the binding value from the environment by index. `None` if it is not initialized.
    ///
    /// # Panics
    ///
    /// Panics if the index is out of range. In the global environment it then belongs to a script that has
    /// not run, and has no value.
    #[track_caller]
    #[inline]
    pub(crate) fn get(&self, index: u32) -> Option<JsValue> {
        let value = self.bindings.get(index);
        if value.is_some() {
            return value;
        }
        self.get_other(index)
    }

    /// Like [`DeclarativeEnvironment::get`], but only what is simply a value in the list.
    #[inline]
    pub(crate) fn listed(&self, index: u32) -> Option<JsValue> {
        self.bindings.get_there(index)
    }

    /// [`DeclarativeEnvironment::get`] for what is not simply a value in the list.
    #[track_caller]
    #[inline(never)]
    fn get_other(&self, index: u32) -> Option<JsValue> {
        match &self.kind {
            DeclarativeEnvironmentKind::Module(module) => module.get(index),
            DeclarativeEnvironmentKind::Global => None,
            DeclarativeEnvironmentKind::Lexical | DeclarativeEnvironmentKind::Function(_) => {
                assert!((index as usize) < self.bindings.len(), "no such variable");
                None
            }
        }
    }

    /// Whether the binding at the index is initialized.
    #[track_caller]
    #[inline]
    pub(crate) fn is_initialized(&self, index: u32) -> bool {
        self.bindings.is_initialized(index) || self.get_other(index).is_some()
    }

    /// Sets the binding value from the environment by index.
    ///
    /// # Panics
    ///
    /// Panics if the index is out of range.
    #[track_caller]
    #[inline]
    pub(crate) fn set(&self, index: u32, value: JsValue) {
        if let Err(value) = self.bindings.set(index, value) {
            self.set_other(index, value);
        }
    }

    #[track_caller]
    #[inline(never)]
    fn set_other(&self, index: u32, value: JsValue) {
        let DeclarativeEnvironmentKind::Module(module) = &self.kind else {
            panic!("no such variable");
        };
        module.set(index, value);
    }

    /// Adds variables to the global environment until there are `count`.
    pub(crate) fn grow(&self, count: usize) {
        self.bindings.grow(count);
    }

    pub(crate) fn delete_binding(&self, index: u32) -> bool {
        self.kind
            .as_function()
            .is_some_and(|function| function.delete_binding(index, &self.bindings))
    }

    #[track_caller]
    pub(crate) fn is_deleted_binding(&self, index: u32) -> bool {
        self.kind
            .as_function()
            .is_some_and(|function| function.is_deleted_binding(index, &self.bindings))
    }

    #[track_caller]
    pub(crate) fn restore_deleted_binding(&self, index: u32) {
        self.kind.restore_deleted_binding(index);
    }

    /// `GetThisBinding`
    ///
    /// Returns the `this` binding of this environment.
    ///
    /// More information:
    ///  - [ECMAScript specification][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-function-environment-records-getthisbinding
    pub(crate) fn get_this_binding(&self) -> JsResult<Option<JsValue>> {
        self.kind.get_this_binding()
    }

    /// `HasThisBinding`
    ///
    /// Returns if the environment has a `this` binding.
    ///
    /// More information:
    ///  - [ECMAScript specification][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-function-environment-records-hasthisbinding
    pub(crate) fn has_this_binding(&self) -> bool {
        self.kind.has_this_binding()
    }

    /// Returns `true` if this environment is poisoned.
    pub(crate) fn poisoned(&self) -> bool {
        self.poisoned.get()
    }

    /// Returns `true` if this environment is inside a `with` environment.
    pub(crate) fn with(&self) -> bool {
        self.with
    }

    /// Poisons this environment for future binding searches.
    pub(crate) fn poison(&self) {
        self.poisoned.set(true);
    }

    /// Extends the environment with the bindings from the compile time environment.
    pub(crate) fn extend_from_compile(&self) {
        if let Some(env) = self.kind().as_function() {
            let (before, count) = (self.bindings.len(), env.compile().num_bindings() as usize);
            if before < count {
                self.bindings.grow(count);
                env.bindings_were_added(before, count);
            }
        }
    }
}

/// The kind of the declarative environment.
#[derive(Debug, Trace, Finalize)]
pub(crate) enum DeclarativeEnvironmentKind {
    /// Only stores lexical bindings.
    Lexical,
    /// Stores lexical bindings, global var bindings and the global this.
    Global,
    /// Stores lexical bindings, var bindings and the `FunctionSlots` of the function environment.
    Function(FunctionEnvironment),
    /// Stores module bindings, which include references to bindings on other environments.
    Module(ModuleEnvironment),
}

impl DeclarativeEnvironmentKind {
    /// Unwraps the inner function environment if possible. Returns `None` otherwise.
    pub(crate) const fn as_function(&self) -> Option<&FunctionEnvironment> {
        if let Self::Function(fun) = &self {
            Some(fun)
        } else {
            None
        }
    }

    /// Unwraps the inner module environment if possible. Returns `None` otherwise.
    pub(crate) const fn as_module(&self) -> Option<&ModuleEnvironment> {
        if let Self::Module(module) = &self {
            Some(module)
        } else {
            None
        }
    }

    #[track_caller]
    pub(crate) fn restore_deleted_binding(&self, index: u32) {
        if let Self::Function(inner) = self {
            inner.restore_deleted_binding(index);
        }
    }

    /// `GetThisBinding`
    ///
    /// Returns the `this` binding of this environment.
    ///
    /// More information:
    ///  - [ECMAScript specification][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-function-environment-records-getthisbinding
    pub(crate) fn get_this_binding(&self) -> JsResult<Option<JsValue>> {
        match self {
            Self::Lexical | Self::Global => Ok(None),
            Self::Function(f) => f.get_this_binding(),
            Self::Module(_) => Ok(Some(JsValue::undefined())),
        }
    }

    /// `HasThisBinding`
    ///
    /// Returns if the environment has a `this` binding.
    ///
    /// More information:
    ///  - [ECMAScript specification][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-function-environment-records-hasthisbinding
    pub(crate) fn has_this_binding(&self) -> bool {
        match self {
            Self::Lexical => false,
            Self::Function(f) => f.has_this_binding(),
            Self::Global | Self::Module(_) => true,
        }
    }
}
