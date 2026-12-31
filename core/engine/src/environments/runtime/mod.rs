use crate::{
    Context, JsResult, JsString, JsSymbol, JsValue,
    object::{JsObject, PrivateName},
};
use boa_ast::scope::{BindingLocator, BindingLocatorScope, Scope};
use boa_gc::{Finalize, Gc, Trace};
use thin_vec::ThinVec;

mod declarative;
mod global_names;
mod private;
mod spare;

pub(crate) use self::{
    declarative::{
        DeclarativeEnvironment, DeclarativeEnvironmentKind, FunctionSlots, ThisBindingStatus,
    },
    global_names::{GlobalNameCache, GlobalNames},
    private::PrivateEnvironment,
    spare::SpareEnvironments,
};

/// A single node in the environment chain.
///
/// Each node holds one [`Environment`] and a pointer to its parent.
/// The chain is immutable from the perspective of other holders — pushing
/// creates a new tip node, leaving existing nodes untouched. This makes
/// cloning the chain O(1) (a single `Gc` ref-count bump).
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) struct EnvironmentNode {
    env: Environment,
    parent: Option<Gc<EnvironmentNode>>,
}

/// The environments that a function object, a module or a suspended call keeps: all of them are on the heap.
///
/// Implemented as a singly-linked list of [`EnvironmentNode`]s, where each
/// node points to its parent (the previous environment). Cloning is O(1) —
/// just a reference-count bump on the tip pointer plus small scalar copies.
///
/// The global declarative environment is NOT stored here — it lives in the
/// [`crate::realm::Realm`] and is accessed via `frame.realm.environment()`.
/// This avoids a `Gc` clone on every function call.
#[derive(Debug, Default, Trace, Finalize)]
pub(crate) struct ClosedEnvironments {
    /// The tip (most recently pushed) environment in the chain.
    tip: Option<Gc<EnvironmentNode>>,

    /// Number of environments in the chain (not counting global).
    #[unsafe_ignore_trace]
    depth: u32,

    /// TRIAL (#561): a bitwise copy of the function object's, which counts no reference.
    #[unsafe_ignore_trace]
    lent: bool,

    private_stack: ThinVec<Gc<PrivateEnvironment>>,
}

impl Clone for ClosedEnvironments {
    #[inline]
    fn clone(&self) -> Self {
        Self {
            tip: self.tip.clone(),
            depth: self.depth,
            lent: false,
            private_stack: self.private_stack.clone(),
        }
    }
}

impl ClosedEnvironments {
    /// TRIAL (#561): makes a lent copy an own one, before it is changed or dropped.
    #[inline]
    pub(crate) fn own(&mut self) {
        if self.lent {
            let own = self.clone();
            // The lent copy was never counted, so it is forgotten and not dropped.
            std::mem::forget(std::mem::replace(self, own));
        }
    }

    /// Get the number of environments (not counting global).
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.depth as usize
    }

    /// Push a private environment to the private environment stack.
    pub(crate) fn push_private(&mut self, environment: Gc<PrivateEnvironment>) {
        self.own();
        self.private_stack.push(environment);
    }

    /// Push an environment onto the chain.
    fn push(&mut self, env: Environment) {
        self.own();
        self.tip = Some(Gc::new(EnvironmentNode {
            env,
            parent: self.tip.take(),
        }));
        self.depth += 1;
    }
}

#[cfg(test)]
thread_local! {
    /// How many open environments moved to the heap on this thread.
    pub(crate) static CLOSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The environment stack holds all environments of a running call.
///
/// Most environments are not needed any more when their call or block ends. So one that the running code
/// pushes starts as an *open* one, which belongs to this stack alone and is not on the heap. When
/// something wants to keep the environments ([`EnvironmentStack::close`]: a function object, a mapped
/// `arguments` object, a generator, an `eval`), all open ones move to the heap. Nobody can see the
/// difference: an open environment is only reached through this stack, by its index, and keeps its index.
///
/// The open ones are always the innermost. An object environment (`with`) is never open.
#[derive(Debug, Default, Trace, Finalize)]
pub(crate) struct EnvironmentStack {
    closed: ClosedEnvironments,
    open: ThinVec<DeclarativeEnvironment>,
}

impl From<ClosedEnvironments> for EnvironmentStack {
    #[inline]
    fn from(closed: ClosedEnvironments) -> Self {
        Self {
            closed,
            open: ThinVec::new(),
        }
    }
}

/// Saved environment state for `pop_to_global` / `restore_from_saved`.
/// Used by indirect `eval` and by the `Function` constructors.
pub(crate) struct SavedEnvironments {
    tip: Option<Gc<EnvironmentNode>>,
    depth: u32,
    open: ThinVec<DeclarativeEnvironment>,
    private_stack: ThinVec<Gc<PrivateEnvironment>>,
}

/// A runtime environment.
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) enum Environment {
    Declarative(Gc<DeclarativeEnvironment>),
    Object(JsObject),
}

/// A reference to an environment, on the heap or not.
#[derive(Clone, Copy, Debug)]
pub(crate) enum EnvironmentRef<'a> {
    Declarative(&'a DeclarativeEnvironment),
    Object(&'a JsObject),
}

impl<'a> EnvironmentRef<'a> {
    /// Returns the declarative environment if it is one.
    pub(crate) const fn as_declarative(self) -> Option<&'a DeclarativeEnvironment> {
        match self {
            Self::Declarative(env) => Some(env),
            Self::Object(_) => None,
        }
    }
}

impl<'a> From<&'a Environment> for EnvironmentRef<'a> {
    #[inline]
    fn from(environment: &'a Environment) -> Self {
        match environment {
            Environment::Declarative(env) => Self::Declarative(env),
            Environment::Object(object) => Self::Object(object),
        }
    }
}

impl EnvironmentStack {
    /// TRIAL (#561): writes the environments of a function to `to` without counting a reference.
    ///
    /// # Safety
    ///
    /// `to` is valid for writes, and the function object keeps `from` as it is until the copy is made an own
    /// one or forgotten.
    #[inline(always)]
    pub(crate) unsafe fn lend(from: &ClosedEnvironments, to: *mut Self) {
        // SAFETY: Up to the caller.
        unsafe {
            (&raw mut (*to).closed.tip).write(std::ptr::read(&raw const from.tip));
            (&raw mut (*to).closed.depth).write(from.depth);
            (&raw mut (*to).closed.lent).write(true);
            (&raw mut (*to).closed.private_stack)
                .write(std::ptr::read(&raw const from.private_stack));
            (&raw mut (*to).open).write(ThinVec::new());
        }
    }

    /// TRIAL (#561)
    #[inline(always)]
    pub(crate) fn is_lent(&self) -> bool {
        self.closed.lent
    }

    /// TRIAL (#561)
    #[inline(always)]
    pub(crate) fn own(&mut self) {
        self.closed.own();
    }

    /// TRIAL (#561)
    #[inline(always)]
    pub(crate) fn has_open_list(&self) -> bool {
        self.open.capacity() != 0
    }

    /// Create a new environment stack.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Moves the open environments to the heap, so that others than this stack can keep them.
    #[inline]
    pub(crate) fn close(&mut self) -> &ClosedEnvironments {
        if !self.open.is_empty() {
            self.close_open();
        }
        &self.closed
    }

    #[cold]
    #[inline(never)]
    fn close_open(&mut self) {
        #[cfg(test)]
        CLOSED.set(CLOSED.get() + self.open.len());
        for env in self.open.drain(..) {
            self.closed.push(Environment::Declarative(Gc::new(env)));
        }
    }

    /// Gets the next outer function environment.
    pub(crate) fn outer_function_environment(
        &mut self,
    ) -> Option<(Gc<DeclarativeEnvironment>, Scope)> {
        let mut current = self.close().tip.as_deref();
        while let Some(node) = current {
            if let Environment::Declarative(decl) = &node.env
                && let Some(function_env) = decl.kind().as_function()
            {
                return Some((decl.clone(), function_env.compile().clone()));
            }
            current = node.parent.as_deref();
        }
        None
    }

    /// Save all current environments and clear the stack, with the private names of the classes
    /// around. Used by indirect `eval` and by the `Function` constructors.
    pub(crate) fn pop_to_global(&mut self) -> SavedEnvironments {
        self.closed.own();
        SavedEnvironments {
            tip: self.closed.tip.take(),
            depth: std::mem::replace(&mut self.closed.depth, 0),
            open: std::mem::take(&mut self.open),
            private_stack: std::mem::take(&mut self.closed.private_stack),
        }
    }

    /// Restore environments from a previous `pop_to_global` call.
    pub(crate) fn restore_from_saved(&mut self, saved: SavedEnvironments) {
        self.closed.own();
        self.closed.tip = saved.tip;
        self.closed.depth = saved.depth;
        self.open = saved.open;
        self.closed.private_stack = saved.private_stack;
    }

    /// Get the number of current environments (not counting global).
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.closed.len() + self.open.len()
    }

    /// Get the environment at the given absolute index (0-based from root).
    ///
    /// Index 0 is the deepest (first pushed) environment in the chain.
    /// Index `len() - 1` is the tip (most recently pushed).
    #[inline]
    pub(crate) fn get(&self, index: usize) -> Option<EnvironmentRef<'_>> {
        let depth = self.closed.len();
        if index >= depth {
            return self
                .open
                .get(index - depth)
                .map(EnvironmentRef::Declarative);
        }
        let steps = depth - 1 - index;
        let mut current = self.closed.tip.as_deref()?;
        for _ in 0..steps {
            current = current.parent.as_deref()?;
        }
        Some((&current.env).into())
    }

    /// Iterate from tip (most recent) toward root (oldest).
    fn iter_from_tip(&self) -> impl Iterator<Item = EnvironmentRef<'_>> {
        let closed =
            std::iter::successors(self.closed.tip.as_deref(), |node| node.parent.as_deref());
        self.open
            .iter()
            .rev()
            .map(EnvironmentRef::Declarative)
            .chain(closed.map(|node| EnvironmentRef::from(&node.env)))
    }

    /// Get the tip (most recently pushed) environment.
    #[inline]
    fn last(&self) -> Option<EnvironmentRef<'_>> {
        if let Some(env) = self.open.last() {
            return Some(EnvironmentRef::Declarative(env));
        }
        self.closed.tip.as_deref().map(|node| (&node.env).into())
    }

    /// Truncate current environments to the given depth.
    pub(crate) fn truncate(&mut self, len: usize) {
        self.open.truncate(len.saturating_sub(self.closed.len()));
        while self.closed.len() > len {
            self.pop_closed();
        }
    }

    /// `GetThisEnvironment`
    ///
    /// Returns the environment that currently provides a `this` biding.
    ///
    /// More information:
    ///  - [ECMAScript specification][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-getthisenvironment
    pub(crate) fn get_this_environment<'a>(
        &'a self,
        global: &'a Gc<DeclarativeEnvironment>,
    ) -> &'a DeclarativeEnvironmentKind {
        for env in self.iter_from_tip() {
            if let Some(decl) = env.as_declarative().filter(|decl| decl.has_this_binding()) {
                return decl.kind();
            }
        }

        global.kind()
    }

    /// `GetThisBinding`
    ///
    /// Returns the current `this` binding of the environment.
    /// Note: If the current environment is the global environment, this function returns `Ok(None)`.
    ///
    /// More information:
    ///  - [ECMAScript specification][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-function-environment-records-getthisbinding
    pub(crate) fn get_this_binding(&self) -> JsResult<Option<JsValue>> {
        for env in self.iter_from_tip() {
            if let EnvironmentRef::Declarative(decl) = env
                && let Some(this) = decl.get_this_binding()?
            {
                return Ok(Some(this));
            }
        }

        Ok(None)
    }

    /// Push a new object environment on the environments stack.
    pub(crate) fn push_object(&mut self, object: JsObject) {
        self.close();
        self.closed.push(Environment::Object(object));
    }

    /// Push a lexical environment on the environments stack and return it's index.
    pub(crate) fn push_lexical(
        &mut self,
        bindings_count: u32,
        global: &Gc<DeclarativeEnvironment>,
        spare: &mut SpareEnvironments,
    ) -> u32 {
        let (poisoned, with) = self.compute_poisoned_with(global);

        let index = self.len() as u32;

        self.open_list(spare).push(DeclarativeEnvironment::lexical(
            spare.take_bindings(),
            bindings_count,
            poisoned,
            with,
        ));

        index
    }

    /// Push a function environment on the environments stack.
    pub(crate) fn push_function(
        &mut self,
        scope: Scope,
        function_slots: FunctionSlots,
        global: &Gc<DeclarativeEnvironment>,
        spare: &mut SpareEnvironments,
    ) {
        let (poisoned, with) = self.compute_poisoned_with(global);

        self.open_list(spare).push(DeclarativeEnvironment::function(
            spare.take_bindings(),
            scope,
            function_slots,
            poisoned,
            with,
        ));
    }

    /// Push the environment of the `var`s of a function with parameter expressions and a direct
    /// `eval`. To the text of the `eval` it is what a function environment is elsewhere: new `var`s
    /// go there. It has no `this` of its own.
    ///
    /// # Panics
    ///
    /// Panics if there is no function environment around it.
    pub(crate) fn push_parameter_var(
        &mut self,
        scope: Scope,
        global: &Gc<DeclarativeEnvironment>,
        spare: &mut SpareEnvironments,
    ) {
        let (function, _) = self
            .outer_function_environment()
            .expect("parameter expressions belong to a function");
        let function_object = function
            .kind()
            .as_function()
            .expect("must be a function environment")
            .slots()
            .function_object()
            .clone();
        self.push_function(
            scope,
            FunctionSlots::new(ThisBindingStatus::Lexical, function_object, None),
            global,
            spare,
        );
    }

    /// Push a module environment on the environments stack.
    pub(crate) fn push_module(&mut self, scope: Scope) {
        self.open.push(DeclarativeEnvironment::module(scope));
    }

    /// Pop environment from the environments stack.
    #[inline]
    #[track_caller]
    pub(crate) fn pop(&mut self, spare: &mut SpareEnvironments) {
        if self.open.is_empty() {
            self.pop_closed();
        } else {
            spare.drop_last(&mut self.open);
        }
    }

    /// Drops the open environments of a call that has returned and keeps their memory.
    #[inline]
    pub(crate) fn recycle(&mut self, spare: &mut SpareEnvironments) {
        if self.open.capacity() != 0 {
            spare.keep_environments(std::mem::take(&mut self.open));
        }
    }

    #[track_caller]
    fn pop_closed(&mut self) {
        self.closed.own();
        let node = self
            .closed
            .tip
            .as_ref()
            .expect("cannot pop empty environment chain");
        self.closed.tip = node.parent.clone();
        self.closed.depth -= 1;
    }

    /// Get the innermost environment, or `None` if it is an object environment.
    #[inline]
    pub(crate) fn current_declarative_ref<'a>(
        &'a self,
        global: &'a Gc<DeclarativeEnvironment>,
    ) -> Option<&'a DeclarativeEnvironment> {
        if let Some(env) = self.last() {
            env.as_declarative()
        } else {
            Some(global)
        }
    }

    /// Get the environment at the given index if it is where the compiler put it: no `with` and no variable
    /// that an `eval` added can come before it. A deleted variable of it has no value.
    ///
    /// `below_eval` says that an `eval` can add variables that the running code has to see.
    #[inline]
    fn get_unchanged(&self, index: usize, below_eval: bool) -> Option<&DeclarativeEnvironment> {
        let innermost = self.last()?.as_declarative()?;
        if innermost.with() || innermost.poisoned() {
            return None;
        }
        if below_eval {
            return self.get_unpoisoned(index);
        }
        self.get(index)?
            .as_declarative()
            .filter(|env| !env.poisoned())
    }

    /// Get the environment at the given index if neither it nor one inside it is poisoned.
    ///
    /// An environment takes the poison of the one around it when it is made. One that was made
    /// before an `eval` ran further out (that of a closure or of a suspended generator) has
    /// none, so each one on the way has to be asked.
    #[inline(never)]
    fn get_unpoisoned(&self, index: usize) -> Option<&DeclarativeEnvironment> {
        let mut found = None;
        for env in self.iter_from_tip().take(self.len().checked_sub(index)?) {
            found = Some(env.as_declarative().filter(|env| !env.poisoned())?);
        }
        found
    }

    /// Whether the environment at `index` or one inside it is poisoned.
    fn any_poisoned_from(&self, index: usize) -> bool {
        self.iter_from_tip()
            .take(self.len().saturating_sub(index))
            .filter_map(EnvironmentRef::as_declarative)
            .any(DeclarativeEnvironment::poisoned)
    }

    /// Get the innermost environment for something that keeps it, or `None` if it is an object
    /// environment.
    pub(crate) fn current_declarative(
        &mut self,
        global: &Gc<DeclarativeEnvironment>,
    ) -> Option<Gc<DeclarativeEnvironment>> {
        match self.close().tip.as_deref().map(|node| &node.env) {
            Some(Environment::Declarative(env)) => Some(env.clone()),
            Some(Environment::Object(_)) => None,
            None => Some(global.clone()),
        }
    }

    /// Mark that there may be added bindings from the current environment to the next function
    /// environment.
    pub(crate) fn poison_until_last_function(&mut self, global: &Gc<DeclarativeEnvironment>) {
        for env in self.iter_from_tip() {
            if let Some(decl) = env.as_declarative() {
                decl.poison();
                if decl.is_function() {
                    return;
                }
            }
        }
        global.poison();
    }

    /// Set the value of a lexical binding.
    ///
    /// # Panics
    ///
    /// Panics if the environment or binding index are out of range.
    #[track_caller]
    #[inline]
    pub(crate) fn put_lexical_value(
        &mut self,
        environment: BindingLocatorScope,
        binding_index: u32,
        value: JsValue,
        global: &Gc<DeclarativeEnvironment>,
    ) {
        let env = match environment {
            BindingLocatorScope::GlobalObject | BindingLocatorScope::GlobalDeclarative => global,
            BindingLocatorScope::Stack(index) => self
                .get(index as usize)
                .and_then(EnvironmentRef::as_declarative)
                .expect("must be declarative environment"),
        };
        env.set(binding_index, value);
    }

    /// Set the value of a binding if it is uninitialized.
    ///
    /// # Panics
    ///
    /// Panics if the environment or binding index are out of range.
    #[track_caller]
    pub(crate) fn put_value_if_uninitialized(
        &mut self,
        environment: BindingLocatorScope,
        binding_index: u32,
        value: JsValue,
        global: &Gc<DeclarativeEnvironment>,
    ) {
        let env = match environment {
            BindingLocatorScope::GlobalObject | BindingLocatorScope::GlobalDeclarative => global,
            BindingLocatorScope::Stack(index) => self
                .get(index as usize)
                .and_then(EnvironmentRef::as_declarative)
                .expect("must be declarative environment"),
        };
        if !env.is_initialized(binding_index) {
            env.set(binding_index, value);
        }
    }

    /// Push a private environment to the private environment stack.
    pub(crate) fn push_private(&mut self, environment: Gc<PrivateEnvironment>) {
        self.closed.push_private(environment);
    }

    /// Pop a private environment from the private environment stack.
    pub(crate) fn pop_private(&mut self) {
        self.closed.own();
        self.closed.private_stack.pop();
    }

    /// `ResolvePrivateIdentifier ( privEnv, identifier )`
    ///
    /// More information:
    ///  - [ECMAScript specification][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-resolve-private-identifier
    pub(crate) fn resolve_private_identifier(&self, identifier: JsString) -> Option<PrivateName> {
        for environment in self.closed.private_stack.iter().rev() {
            if environment.descriptions().contains(&identifier) {
                return Some(PrivateName::new(identifier, environment.id()));
            }
        }
        None
    }

    /// Return all private name descriptions in all private environments.
    pub(crate) fn private_name_descriptions(&self) -> Vec<&JsString> {
        let mut names = Vec::new();
        for environment in self.closed.private_stack.iter().rev() {
            for name in environment.descriptions() {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        names
    }

    /// Indicate if the current environment stack has an object environment.
    pub(crate) fn has_object_environment(&self) -> bool {
        self.iter_from_tip()
            .any(|env| matches!(env, EnvironmentRef::Object(_)))
    }

    // ---- Private helpers ----

    /// The list for an environment that is not on the heap yet.
    #[inline]
    fn open_list(&mut self, spare: &mut SpareEnvironments) -> &mut ThinVec<DeclarativeEnvironment> {
        if self.open.capacity() == 0 {
            self.open = spare.take_environments();
        }
        &mut self.open
    }

    /// Compute the `(poisoned, with)` flags for a new environment.
    #[inline]
    fn compute_poisoned_with(&self, global: &Gc<DeclarativeEnvironment>) -> (bool, bool) {
        if let Some(innermost) = self.current_declarative_ref(global) {
            return (innermost.poisoned(), innermost.with());
        }
        // Directly inside a `with`.
        let environment = self
            .iter_from_tip()
            .find_map(EnvironmentRef::as_declarative)
            .unwrap_or(global);
        (environment.poisoned(), true)
    }
}

impl Context {
    /// Gets the corresponding runtime binding of the provided `BindingLocator`, modifying
    /// its indexes in place.
    ///
    /// This readjusts a `BindingLocator` to the correct binding if a `with` environment or
    /// `eval` call modified the compile-time bindings.
    ///
    /// Only use if the binding origin is unknown or comes from a `var` declaration. Lexical bindings
    /// are completely removed of runtime checks because the specification guarantees that runtime
    /// semantics cannot add or remove lexical bindings.
    pub(crate) fn find_runtime_binding(&mut self, locator: &mut BindingLocator) -> JsResult<()> {
        self.find_binding_from_here(locator, true)
    }

    /// Like [`Context::find_runtime_binding`], but for a write to the variable environment, which
    /// the object of a `with` is no part of. A variable that an `eval` added is still found.
    pub(crate) fn find_runtime_var(&mut self, locator: &mut BindingLocator) -> JsResult<()> {
        self.find_binding_from_here(locator, false)
    }

    fn find_binding_from_here(
        &mut self,
        locator: &mut BindingLocator,
        with_objects: bool,
    ) -> JsResult<()> {
        self.skip_deleted_bindings(locator);

        let min_index = match locator.scope() {
            BindingLocatorScope::GlobalObject | BindingLocatorScope::GlobalDeclarative => 0,
            BindingLocatorScope::Stack(index) => index,
        };

        let frame = self.vm.frame();
        let below_eval = frame.code_block.below_direct_eval();
        let global = frame.realm.environment();
        if let Some(env) = frame.environments.current_declarative_ref(global)
            && !env.with()
            && !env.poisoned()
            && !(below_eval && frame.environments.any_poisoned_from(min_index as usize))
        {
            return Ok(());
        }

        let max_index = self.vm.frame().environments.len() as u32;

        for index in (min_index..max_index).rev() {
            match self.environment_expect(index) {
                EnvironmentRef::Declarative(env) => {
                    if env.poisoned() {
                        if let Some(function) = env.kind().as_function()
                            && let Some(b) = function.compile().get_binding(locator.name())
                        {
                            if env.is_deleted_binding(b.binding_index()) {
                                continue;
                            }
                            locator.set_scope(b.scope());
                            locator.set_binding_index(b.binding_index());
                            return Ok(());
                        }
                    } else if !env.with() && !below_eval {
                        return Ok(());
                    }
                }
                EnvironmentRef::Object(o) if with_objects => {
                    let o = o.clone();
                    let key = locator.name().clone();
                    if o.has_property(key.clone(), self)? {
                        if let Some(unscopables) = o.get(JsSymbol::unscopables(), self)?.as_object()
                            && unscopables.get(key.clone(), self)?.to_boolean()
                        {
                            continue;
                        }
                        locator.set_scope(BindingLocatorScope::Stack(index));
                        return Ok(());
                    }
                }
                EnvironmentRef::Object(_) => {}
            }
        }

        Ok(())
    }

    /// Points a locator of a variable that an `eval` declared, and that does not exist here, to
    /// the binding of its name that the scopes further out have, or else to the global object.
    ///
    /// The `eval` added the name to a scope that all calls of the function share. To a call that
    /// has not declared it, or has deleted it, it is not there, and a `let`, a `catch`
    /// parameter or a parameter of that name is seen.
    fn skip_deleted_bindings(&self, locator: &mut BindingLocator) {
        while let BindingLocatorScope::Stack(index) = locator.scope()
            && let EnvironmentRef::Declarative(env) = self.environment_expect(index)
            && env.is_deleted_binding(locator.binding_index())
            && let Some(function) = env.kind().as_function()
        {
            let mut scope = function.compile().outer();
            loop {
                let Some(current) = scope else {
                    // The last of these scopes is the global one, with the `let`, `const` and
                    // `class` names of all scripts, so the name is none of those.
                    locator.set_scope(BindingLocatorScope::GlobalObject);
                    locator.set_binding_index(0);
                    return;
                };
                if let Some(binding) = current.get_binding_at_run_time(locator.name()) {
                    *locator = binding;
                    break;
                }
                scope = current.outer();
            }
        }
    }

    /// The environment and the index in it of the binding at `index` in the running code block, if it is a
    /// variable that is where the compiler put it. [`Context::find_runtime_binding`] would not change its
    /// locator. This is nearly every variable, and does without a copy of the locator.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    pub(crate) fn unchanged_binding(&self, index: usize) -> Option<(&DeclarativeEnvironment, u32)> {
        let frame = self.vm.frame();
        let locator = &frame.code_block.bindings[index];
        let BindingLocatorScope::Stack(scope) = locator.scope() else {
            return None;
        };
        let env = frame
            .environments
            .get_unchanged(scope as usize, frame.code_block.below_direct_eval())?;
        Some((env, locator.binding_index()))
    }

    /// Like [`Context::find_runtime_binding`], for the binding at `index` in the running code block. A
    /// name that no scope had when the code was compiled is also looked up among the `let`, `const`
    /// and `class` names that scripts have declared since.
    #[inline]
    pub(crate) fn find_runtime_name(
        &mut self,
        locator: &mut BindingLocator,
        index: usize,
    ) -> JsResult<()> {
        self.find_runtime_binding(locator)?;
        if locator.is_global() {
            self.find_global_name(locator, index);
        }
        Ok(())
    }

    /// Points a locator of the global object to the global `let`, `const` or `class` of its name, if
    /// one is declared by now. `index` is its place in the running code block, where the answer is kept.
    #[inline]
    fn find_global_name(&self, locator: &mut BindingLocator, index: usize) {
        let frame = self.vm.frame();
        let declared = frame.realm.global_names().declared();
        if declared == 0 {
            return;
        }

        let find = || frame.realm.find_declared_name(locator.name());
        let found = match frame.code_block.global_names.get(index) {
            Some(cache) => cache.get_or_find(declared, find),
            // A variable of an `eval` that was deleted: the compiler had found it.
            None => find(),
        };

        if let Some(index) = found {
            locator.set_scope(BindingLocatorScope::GlobalDeclarative);
            locator.set_binding_index(index);
        }
    }

    /// Points a locator of a global `let`, `const` or `class` whose script has been parsed but has not
    /// run to the global object, and returns whether it was one.
    pub(crate) fn skip_undeclared_name(&self, locator: &mut BindingLocator) -> bool {
        let undeclared = locator.scope() == BindingLocatorScope::GlobalDeclarative
            && !self
                .vm
                .frame()
                .realm
                .global_names()
                .is_declared(locator.binding_index());
        if undeclared {
            locator.set_scope(BindingLocatorScope::GlobalObject);
            locator.set_binding_index(0);
        }
        undeclared
    }

    /// Gets the value of a binding, or `None` if there is no such name or it is not initialized.
    ///
    /// The locator is corrected if it names a global binding that is not declared yet.
    #[inline]
    pub(crate) fn get_declared_binding(
        &mut self,
        locator: &mut BindingLocator,
    ) -> JsResult<Option<JsValue>> {
        let value = self.get_binding(locator)?;
        if value.is_none() && self.skip_undeclared_name(locator) {
            return self.get_binding(locator);
        }
        Ok(value)
    }

    /// Finds the object environment that contains the binding and returns the `this` value of the object environment.
    pub(crate) fn this_from_object_environment_binding(
        &mut self,
        locator: &BindingLocator,
    ) -> JsResult<Option<JsObject>> {
        let global = self.vm.frame().realm.environment();
        if let Some(env) = self.vm.frame().environments.current_declarative_ref(global)
            && !env.with()
        {
            return Ok(None);
        }

        let mut locator = locator.clone();
        self.skip_deleted_bindings(&mut locator);

        let min_index = match locator.scope() {
            BindingLocatorScope::GlobalObject | BindingLocatorScope::GlobalDeclarative => 0,
            BindingLocatorScope::Stack(index) => index,
        };
        let max_index = self.vm.frame().environments.len() as u32;

        for index in (min_index..max_index).rev() {
            match self.environment_expect(index) {
                EnvironmentRef::Declarative(env) => {
                    if env.poisoned() {
                        if let Some(function) = env.kind().as_function()
                            && function
                                .compile()
                                .get_binding(locator.name())
                                .is_some_and(|b| !env.is_deleted_binding(b.binding_index()))
                        {
                            break;
                        }
                    } else if !env.with() {
                        break;
                    }
                }
                EnvironmentRef::Object(o) => {
                    let o = o.clone();
                    let key = locator.name().clone();
                    if o.has_property(key.clone(), self)? {
                        if let Some(unscopables) = o.get(JsSymbol::unscopables(), self)?.as_object()
                            && unscopables.get(key.clone(), self)?.to_boolean()
                        {
                            continue;
                        }
                        return Ok(Some(o));
                    }
                }
            }
        }

        Ok(None)
    }

    /// Checks if the binding pointed by `locator` is initialized.
    ///
    /// # Panics
    ///
    /// Panics if the environment or binding index are out of range.
    pub(crate) fn is_initialized_binding(&mut self, locator: &BindingLocator) -> JsResult<bool> {
        match locator.scope() {
            BindingLocatorScope::GlobalObject => {
                let key = locator.name().clone();
                let obj = self.global_object();
                obj.has_property(key, self)
            }
            BindingLocatorScope::GlobalDeclarative => {
                let env = self.vm.frame().realm.environment();
                Ok(env.is_initialized(locator.binding_index()))
            }
            BindingLocatorScope::Stack(index) => match self.environment_expect(index) {
                EnvironmentRef::Declarative(env) => Ok(env.is_initialized(locator.binding_index())),
                EnvironmentRef::Object(obj) => {
                    let key = locator.name().clone();
                    let obj = obj.clone();
                    obj.has_property(key, self)
                }
            },
        }
    }

    pub(crate) fn is_deleted_binding(&self, locator: &BindingLocator) -> bool {
        match locator.scope() {
            BindingLocatorScope::Stack(index) => matches!(
                self.environment_expect(index),
                EnvironmentRef::Declarative(env) if env.is_deleted_binding(locator.binding_index())
            ),
            BindingLocatorScope::GlobalObject | BindingLocatorScope::GlobalDeclarative => false,
        }
    }

    pub(crate) fn restore_deleted_binding(&self, locator: &BindingLocator) {
        if let BindingLocatorScope::Stack(index) = locator.scope()
            && let EnvironmentRef::Declarative(env) = self.environment_expect(index)
        {
            env.restore_deleted_binding(locator.binding_index());
        }
    }

    /// Get the value of a binding.
    ///
    /// # Panics
    ///
    /// Panics if the environment or binding index are out of range.
    #[track_caller]
    pub(crate) fn get_binding(&mut self, locator: &BindingLocator) -> JsResult<Option<JsValue>> {
        match locator.scope() {
            BindingLocatorScope::GlobalObject => {
                let key = locator.name().clone();
                let obj = self.global_object();
                obj.try_get(key, self)
            }
            BindingLocatorScope::GlobalDeclarative => {
                let env = self.vm.frame().realm.environment();
                Ok(env.get(locator.binding_index()))
            }
            BindingLocatorScope::Stack(index) => match self.environment_expect(index) {
                EnvironmentRef::Declarative(env) => Ok(env.get(locator.binding_index())),
                EnvironmentRef::Object(obj) => {
                    let key = locator.name().clone();
                    let obj = obj.clone();
                    obj.get(key, self).map(Some)
                }
            },
        }
    }

    /// Sets the value of a binding.
    ///
    /// # Panics
    ///
    /// Panics if the environment or binding index are out of range.
    #[track_caller]
    pub(crate) fn set_binding(
        &mut self,
        locator: &BindingLocator,
        value: JsValue,
        strict: bool,
    ) -> JsResult<()> {
        match locator.scope() {
            BindingLocatorScope::GlobalObject => {
                let key = locator.name().clone();
                let obj = self.global_object();
                obj.set(key, value, strict, self)?;
            }
            BindingLocatorScope::GlobalDeclarative => {
                let env = self.vm.frame().realm.environment();
                env.set(locator.binding_index(), value);
            }
            BindingLocatorScope::Stack(index) => match self.environment_expect(index) {
                EnvironmentRef::Declarative(decl) => {
                    decl.set(locator.binding_index(), value);
                }
                EnvironmentRef::Object(obj) => {
                    let key = locator.name().clone();
                    let obj = obj.clone();
                    obj.set(key, value, strict, self)?;
                }
            },
        }
        Ok(())
    }

    /// Deletes a binding if it exists.
    ///
    /// Returns `true` if the binding was deleted.
    ///
    /// # Panics
    ///
    /// Panics if the environment or binding index are out of range.
    pub(crate) fn delete_binding(&mut self, locator: &BindingLocator) -> JsResult<bool> {
        match locator.scope() {
            BindingLocatorScope::GlobalObject => {
                let key = locator.name().clone();
                let obj = self.global_object();
                obj.__delete__(&key.into(), &mut self.into())
            }
            BindingLocatorScope::GlobalDeclarative => Ok(false),
            BindingLocatorScope::Stack(index) => match self.environment_expect(index) {
                EnvironmentRef::Declarative(env) => Ok(env.delete_binding(locator.binding_index())),
                EnvironmentRef::Object(obj) => {
                    let key = locator.name().clone();
                    let obj = obj.clone();
                    obj.__delete__(&key.into(), &mut self.into())
                }
            },
        }
    }

    /// Return the environment at the given index.
    ///
    /// # Panics
    ///
    /// Panics if the `index` is out of range.
    pub(crate) fn environment_expect(&self, index: u32) -> EnvironmentRef<'_> {
        self.vm
            .frame()
            .environments
            .get(index as usize)
            .expect("environment index must be in range")
    }
}
