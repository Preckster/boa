//! This module implements the binding scope for various AST nodes.
//!
//! Scopes are used to track the bindings of identifiers in the AST.

use bitflags::bitflags;
use boa_string::JsString;
use hashbrown::HashTable;
use rustc_hash::FxHasher;
use std::{
    cell::{Cell, RefCell},
    fmt::Debug,
    hash::{Hash, Hasher},
    rc::Rc,
};

mod copies;
mod outside;

pub use copies::{NameOutside, ScopeCopies, ScopeIds};

bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct BindingFlags: u8 {
        const MUTABLE  = 1 << 0;
        const LEX      = 1 << 1;
        const STRICT   = 1 << 2;
        const ESCAPES  = 1 << 3;
        const ACCESSED = 1 << 4;
        /// A name of the global scope whose script has started to run.
        const DECLARED = 1 << 5;
        /// A name of the global scope that the script declares which is compiled now.
        const COMPILED = 1 << 6;
    }
}

impl BindingFlags {
    fn is_mutable(self) -> bool {
        self.contains(BindingFlags::MUTABLE)
    }
    fn is_lex(self) -> bool {
        self.contains(BindingFlags::LEX)
    }
    fn is_strict(self) -> bool {
        self.contains(BindingFlags::STRICT)
    }
    fn escapes(self) -> bool {
        self.contains(BindingFlags::ESCAPES)
    }
    fn is_accessed(self) -> bool {
        self.contains(BindingFlags::ACCESSED)
    }
    fn is_declared(self) -> bool {
        self.contains(BindingFlags::DECLARED)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Binding {
    name: JsString,
    /// The hash of `name`, as in [`Key`].
    hash: u64,
    index: u32,
    flags: BindingFlags,
    /// The value of a `const` that has it before any code can read it.
    known_integer: Option<i32>,
}

impl Binding {
    fn is_mutable(&self) -> bool {
        self.flags.is_mutable()
    }
    fn is_lex(&self) -> bool {
        self.flags.is_lex()
    }
    fn is_strict(&self) -> bool {
        self.flags.is_strict()
    }
    fn escapes(&self) -> bool {
        self.flags.escapes()
    }
    fn is_accessed(&self) -> bool {
        self.flags.is_accessed()
    }
    fn is_declared(&self) -> bool {
        self.flags.is_declared()
    }
}

/// A name to look for, with its hash. The hash is made once for the way through all the scopes outwards.
#[derive(Clone, Copy)]
struct Key<'a> {
    name: &'a JsString,
    hash: u64,
}

impl<'a> Key<'a> {
    fn new(name: &'a JsString) -> Self {
        let mut hasher = FxHasher::default();
        name.hash(&mut hasher);
        Self {
            name,
            hash: hasher.finish(),
        }
    }

    /// Two names are hardly ever compared to find that they differ: their hashes do.
    fn is_name_of(self, binding: &Binding) -> bool {
        self.hash == binding.hash && self.name == &binding.name
    }
}

/// The bindings of one scope, in the order in which they were created. A binding never moves, no name
/// is there twice, and bindings are never removed.
#[derive(Clone, Debug, Default)]
struct Bindings {
    list: Vec<Binding>,
    /// Where each name is in `list`, once there are more than [`Bindings::LINEAR`]. The outer function
    /// of a bundle has thousands of bindings, and every use of a name in it looks here.
    positions: HashTable<usize>,
    /// How many bindings escape, once somebody has asked. Every call of a function asks. Whatever can change a
    /// binding forgets it.
    escaping: Cell<Option<u32>>,
}

/// `positions` and `escaping` follow from `list`.
impl PartialEq for Bindings {
    fn eq(&self, other: &Self) -> bool {
        self.list == other.list
    }
}

impl Bindings {
    /// Up to this many bindings, going through the list is faster than the table.
    const LINEAR: usize = 8;

    fn position(&self, key: Key<'_>) -> Option<usize> {
        if self.positions.is_empty() {
            return self.list.iter().position(|b| key.is_name_of(b));
        }
        self.positions
            .find(key.hash, |at| key.is_name_of(&self.list[*at]))
            .copied()
    }

    fn find(&self, key: Key<'_>) -> Option<&Binding> {
        self.position(key).map(|position| &self.list[position])
    }

    fn find_mut(&mut self, key: Key<'_>) -> Option<&mut Binding> {
        self.escaping.set(None);
        self.position(key).map(|position| &mut self.list[position])
    }

    /// Adds a binding whose name is not there yet.
    fn push(&mut self, binding: Binding) {
        self.escaping.set(None);
        self.list.push(binding);
        // The table gets all of them when the list has become too long, and from then on each new one.
        let first = match self.list.len() {
            0..=Self::LINEAR => return,
            len if self.positions.is_empty() => {
                self.positions.reserve(2 * len, |at| self.list[*at].hash);
                0
            }
            len => len - 1,
        };
        for at in first..self.list.len() {
            self.positions
                .insert_unique(self.list[at].hash, at, |at| self.list[*at].hash);
        }
    }

    fn iter(&self) -> std::slice::Iter<'_, Binding> {
        self.list.iter()
    }

    fn iter_mut(&mut self) -> std::slice::IterMut<'_, Binding> {
        self.escaping.set(None);
        self.list.iter_mut()
    }

    /// How many bindings escape.
    #[inline]
    #[allow(clippy::cast_possible_truncation)]
    fn escaping(&self) -> u32 {
        if let Some(count) = self.escaping.get() {
            return count;
        }
        let count = self.list.iter().filter(|binding| binding.escapes()).count() as u32;
        self.escaping.set(Some(count));
        count
    }

    fn first(&self) -> Option<&Binding> {
        self.list.first()
    }

    fn len(&self) -> usize {
        self.list.len()
    }
}

/// A scope maps bound identifiers to their binding positions.
///
/// It can be either a global scope or a function scope or a declarative scope.
#[derive(Clone, PartialEq)]
pub struct Scope {
    inner: Rc<Inner>,
}

impl Debug for Scope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scope")
            .field("outer", &self.inner.outer)
            .field("index", &self.inner.index)
            .field("bindings", &self.inner.bindings)
            .field("function", &self.inner.function)
            .finish()
    }
}

impl Default for Scope {
    fn default() -> Self {
        Self::new_global()
    }
}

#[cfg(feature = "arbitrary")]
impl<'a> arbitrary::Arbitrary<'a> for Scope {
    fn arbitrary(_u: &mut arbitrary::Unstructured<'a>) -> arbitrary::Result<Self> {
        Ok(Self::new_global())
    }
}

#[derive(Debug, PartialEq)]
pub(crate) struct Inner {
    unique_id: u32,
    outer: Option<Scope>,
    index: Cell<u32>,
    bindings: RefCell<Bindings>,
    function: bool,
    /// The scope of the `var`s of a function with parameter expressions.
    parameter_var: bool,
    /// The scope of a `catch` parameter that is a plain name.
    catch_identifier: bool,
    /// The text of a direct `eval` can add `var`s to this scope, so it has to be there at run time.
    open_to_eval: Cell<bool>,
    /// A function scope whose function, or a function inside it, calls `eval` directly.
    contains_direct_eval: Cell<bool>,
    // Has the `this` been accessed/escaped outside the function environment boundary.
    this_escaped: Cell<bool>,
    /// The number of bindings before the first direct `eval` added one to this scope.
    before_eval: Cell<Option<u32>>,

    context: Rc<ScopeContext>,
}

impl Scope {
    /// Creates a new global scope.
    #[must_use]
    pub fn new_global() -> Self {
        Self {
            inner: Rc::new(Inner {
                unique_id: 0,
                outer: None,
                index: Cell::default(),
                bindings: RefCell::default(),
                function: true,
                parameter_var: false,
                catch_identifier: false,
                open_to_eval: Cell::new(false),
                contains_direct_eval: Cell::new(false),
                this_escaped: Cell::new(false),
                before_eval: Cell::new(None),
                context: Rc::default(),
            }),
        }
    }

    /// Creates a new scope.
    #[must_use]
    pub fn new(parent: Self, function: bool) -> Self {
        Self {
            inner: Rc::new(Inner {
                unique_id: parent.inner.context.next_unique_id(),
                index: Cell::new(parent.inner.index.get() + 1),
                bindings: RefCell::default(),
                function,
                parameter_var: false,
                catch_identifier: false,
                open_to_eval: Cell::new(false),
                contains_direct_eval: Cell::new(false),
                this_escaped: Cell::new(false),
                before_eval: Cell::new(None),
                context: parent.inner.context.clone(),
                outer: Some(parent),
            }),
        }
    }

    /// Creates the scope of the `var`s of a function with parameter expressions. It is not a function
    /// scope, but it is where the `var`s of the function body belong.
    #[must_use]
    pub(crate) fn new_parameter_var(parent: Self) -> Self {
        let mut scope = Self::new(parent, false);
        Rc::get_mut(&mut scope.inner)
            .expect("the scope is new")
            .parameter_var = true;
        scope
    }

    /// Creates the scope of the parameter of a `catch` whose parameter is a plain name.
    #[must_use]
    pub(crate) fn new_catch_identifier(parent: Self) -> Self {
        let mut scope = Self::new(parent, false);
        Rc::get_mut(&mut scope.inner)
            .expect("the scope is new")
            .catch_identifier = true;
        scope
    }

    /// Checks if this is the scope of a `catch` parameter that is a plain name. A `var` of a
    /// direct `eval` may have the same name.
    #[must_use]
    pub fn is_catch_identifier(&self) -> bool {
        self.inner.catch_identifier
    }

    /// Checks if the `var`s of a function belong to this scope.
    #[must_use]
    pub fn is_var_scope(&self) -> bool {
        self.inner.function || self.inner.parameter_var
    }

    /// Checks if the text of a direct `eval` can add `var`s to this scope of the `var`s of a
    /// function with parameter expressions.
    #[must_use]
    pub fn is_open_to_eval(&self) -> bool {
        self.inner.open_to_eval.get()
    }

    /// Says that the function of this scope has a direct `eval`.
    pub(crate) fn open_to_eval(&self) {
        if self.inner.parameter_var {
            self.inner.open_to_eval.set(true);
        }
    }

    /// Says that the function of this scope, or a function inside it, has a direct `eval`.
    pub(crate) fn set_contains_direct_eval(&self) {
        self.inner.contains_direct_eval.set(true);
    }

    /// Whether this scope is inside a function that has a direct `eval`, or is the scope of one:
    /// only code there can see a variable that an `eval` declares at run time.
    #[must_use]
    pub fn is_below_direct_eval(&self) -> bool {
        let mut current = Some(self);
        while let Some(scope) = current {
            if scope.inner.contains_direct_eval.get() {
                return true;
            }
            current = scope.inner.outer.as_ref();
        }
        false
    }

    /// Whether a `var` that a direct `eval` declares can come to be nearer to this scope than the
    /// binding `name` that the scopes have now.
    #[must_use]
    pub fn eval_may_shadow(&self, name: &JsString) -> bool {
        let mut current = Some(self);
        while let Some(scope) = current {
            if scope.inner.bindings.borrow().find(Key::new(name)).is_some() {
                return false;
            }
            if scope.inner.contains_direct_eval.get() {
                return true;
            }
            current = scope.outer();
        }
        false
    }

    /// Checks if the scope has only local bindings, and so is not needed at run time.
    #[must_use]
    pub fn all_bindings_local(&self) -> bool {
        // if self.inner.function && self.inn
        !self.is_open_to_eval()
            && self
                .inner
                .bindings
                .borrow()
                .iter()
                .all(|binding| !binding.escapes())
    }

    /// Marks all bindings in this scope as escaping.
    pub fn escape_all_bindings(&self) {
        for binding in self.inner.bindings.borrow_mut().iter_mut() {
            binding.flags.insert(BindingFlags::ESCAPES);
        }
    }

    /// Has this binding escaped.
    #[must_use]
    pub fn escaped_this(&self) -> bool {
        self.inner.this_escaped.get()
    }

    /// Check if the scope has a lexical binding with the given name.
    ///
    /// The global scope gets the names of a script when it is parsed, but has them only from
    /// [`Scope::declare_global`] on.
    #[must_use]
    pub fn has_lex_binding(&self, name: &JsString) -> bool {
        self.inner
            .bindings
            .borrow()
            .find(Key::new(name))
            .is_some_and(|binding| binding.is_lex() && (binding.is_declared() || !self.is_global()))
    }

    /// Says that the script that declares `name` in this global scope has started to run.
    pub fn declare_global(&self, name: &JsString) {
        if let Some(binding) = self.inner.bindings.borrow_mut().find_mut(Key::new(name)) {
            binding.flags.insert(BindingFlags::DECLARED);
        }
    }

    /// Says whether the script that is compiled now declares `name` in this global scope.
    pub fn set_compiled_now(&self, name: &JsString, compiled: bool) {
        if let Some(binding) = self.inner.bindings.borrow_mut().find_mut(Key::new(name)) {
            binding.flags.set(BindingFlags::COMPILED, compiled);
        }
    }

    /// Whether `name` is a `const` each time that code runs which is compiled now.
    ///
    /// A `const` of a script that has not run may never be declared: another script can still take the
    /// name for a `let`. Only the script's own code is sure of it, as it runs after the declaration.
    #[must_use]
    pub fn is_surely_constant(&self, name: &JsString) -> bool {
        self.find_outwards(name, |scope, binding| {
            !binding.is_mutable()
                && (!scope.is_global()
                    || binding
                        .flags
                        .intersects(BindingFlags::DECLARED | BindingFlags::COMPILED))
        })
        .unwrap_or(false)
    }

    /// Notes the value of a `const` of this scope. No code may be able to read it before it has the value.
    pub fn set_known_integer(&self, name: &JsString, value: i32) {
        if let Some(binding) = self.inner.bindings.borrow_mut().find_mut(Key::new(name))
            && !binding.is_mutable()
        {
            binding.known_integer = Some(value);
        }
    }

    /// The value that [`Self::set_known_integer`] noted for the binding that `name` stands for here.
    #[must_use]
    pub fn known_integer(&self, name: &JsString) -> Option<i32> {
        self.find_outwards(name, |_, binding| binding.known_integer)?
    }

    /// Makes room in this global scope for a `let`, `const` or `class` of a script that was parsed.
    ///
    /// Scripts that have not run can declare the same name in different ways. They share one binding, and
    /// it is a `const` only if it is one in all of them: a write to a mutable binding of the global scope
    /// is still checked when it runs.
    pub fn create_script_binding(&self, name: JsString, mutable: bool) {
        if let Some(binding) = self.inner.bindings.borrow_mut().find_mut(Key::new(&name)) {
            if mutable && !binding.is_declared() {
                binding.flags.insert(BindingFlags::MUTABLE);
            }
            return;
        }
        if mutable {
            drop(self.create_mutable_binding(name, false));
        } else {
            self.create_immutable_binding(name, true);
        }
    }

    /// Check if the scope has a binding with the given name.
    #[must_use]
    pub fn has_binding(&self, name: &JsString) -> bool {
        self.inner.bindings.borrow().find(Key::new(name)).is_some()
    }

    /// Finds a binding in this scope or the nearest one outside it that has it, and gives what `with`
    /// makes of the scope and the binding.
    fn find_outwards<T>(
        &self,
        name: &JsString,
        with: impl FnOnce(&Self, &Binding) -> T,
    ) -> Option<T> {
        let key = Key::new(name);
        let mut current = self;
        loop {
            if let Some(binding) = current.inner.bindings.borrow().find(key) {
                return Some(with(current, binding));
            }
            current = current.inner.outer.as_ref()?;
        }
    }

    /// The reference to a binding of this scope.
    fn reference(&self, binding: &Binding) -> IdentifierReference {
        IdentifierReference::new(
            BindingLocator::declarative(
                binding.name.clone(),
                self.inner.index.get(),
                binding.index,
                self.inner.unique_id,
            ),
            binding.is_lex(),
            binding.escapes(),
        )
    }

    /// The reference to a binding of this scope for a set operation.
    fn mutable_reference(
        &self,
        binding: &Binding,
    ) -> Result<IdentifierReference, BindingLocatorError> {
        if binding.is_mutable() {
            Ok(self.reference(binding))
        } else if self.is_global() {
            // Whether the script of a global `const` has run is known only when the name is set.
            Ok(IdentifierReference::new(
                BindingLocator::global(binding.name.clone()),
                false,
                true,
            ))
        } else if binding.is_strict() {
            Err(BindingLocatorError::MutateImmutable)
        } else {
            Err(BindingLocatorError::Silent)
        }
    }

    /// Get the binding locator for a binding with the given name.
    /// Fall back to the global scope if the binding is not found.
    #[must_use]
    pub fn get_identifier_reference(&self, name: JsString) -> IdentifierReference {
        self.find_outwards(&name, Self::reference)
            .unwrap_or_else(|| IdentifierReference::new(BindingLocator::global(name), false, true))
    }

    /// Returns the number of bindings in this scope.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn num_bindings(&self) -> u32 {
        self.inner.bindings.borrow().len() as u32
    }

    /// Has to be called before a direct `eval` declares its variables in this scope. The bindings
    /// that are added from then on do not exist in an environment of the scope until the `eval`
    /// has run there.
    pub fn before_eval_declarations(&self) {
        if self.inner.before_eval.get().is_none() {
            self.inner.before_eval.set(Some(self.num_bindings()));
        }
    }

    /// The index of the first binding that a direct `eval` added to this scope.
    #[must_use]
    pub fn first_eval_binding(&self) -> Option<u32> {
        self.inner.before_eval.get()
    }

    /// Whether a direct `eval` added the binding `name` to this scope.
    #[cfg(feature = "annex-b")]
    pub(crate) fn is_eval_binding(&self, name: &JsString) -> bool {
        let first = self.first_eval_binding();
        let bindings = self.inner.bindings.borrow();
        let position = bindings.iter().position(|binding| &binding.name == name);
        first.is_some_and(|first| position.is_some_and(|position| position >= first as usize))
    }

    /// Returns the number of bindings in this scope that are not local.
    #[must_use]
    #[inline]
    pub fn num_bindings_non_local(&self) -> u32 {
        self.inner.bindings.borrow().escaping()
    }

    /// Adjust the binding indices to exclude local bindings.
    pub(crate) fn reorder_binding_indices(&self) {
        let mut bindings = self.inner.bindings.borrow_mut();
        let mut index = 0;
        for binding in bindings.iter_mut() {
            if !binding.escapes() {
                binding.index = 0;
                continue;
            }
            binding.index = index;
            index += 1;
        }
    }

    /// Returns the index of this scope.
    #[must_use]
    pub fn scope_index(&self) -> u32 {
        self.inner.index.get()
    }

    /// Set the index of this scope.
    pub(crate) fn set_index(&self, index: u32) {
        self.inner.index.set(index);
    }

    /// Check if the scope is a function scope.
    #[must_use]
    pub fn is_function(&self) -> bool {
        self.inner.function
    }

    /// Check if the scope is a global scope.
    #[must_use]
    pub fn is_global(&self) -> bool {
        self.inner.outer.is_none()
    }

    /// Check if a binding with the given name is mutable.
    ///
    /// Returns `Some(true)` for mutable bindings (`let`, `var`),
    /// `Some(false)` for immutable bindings (`const`),
    /// or `None` if the binding is not found in this or any outer scope.
    #[must_use]
    pub fn is_binding_mutable(&self, name: &JsString) -> Option<bool> {
        self.find_outwards(name, |_, binding| binding.is_mutable())
    }

    /// Get the locator for a binding name.
    #[must_use]
    pub fn get_binding(&self, name: &JsString) -> Option<BindingLocator> {
        self.inner
            .bindings
            .borrow()
            .find(Key::new(name))
            .map(|binding| {
                BindingLocator::declarative(
                    name.clone(),
                    self.inner.index.get(),
                    binding.index,
                    self.inner.unique_id,
                )
            })
    }

    /// Like [`Scope::get_binding`], for a name that is looked up while the code runs, which may
    /// be for a write: the locator of an immutable binding says so.
    #[must_use]
    pub fn get_binding_at_run_time(&self, name: &JsString) -> Option<BindingLocator> {
        self.inner
            .bindings
            .borrow()
            .find(Key::new(name))
            .map(|binding| {
                let mut locator = self.reference(binding).locator();
                locator.read_only = (!binding.is_mutable()).then(|| binding.is_strict());
                locator
            })
    }

    /// Get the locator for a binding name.
    #[must_use]
    pub fn get_binding_reference(&self, name: &JsString) -> Option<IdentifierReference> {
        self.inner
            .bindings
            .borrow()
            .find(Key::new(name))
            .map(|binding| self.reference(binding))
    }

    /// Simulate a binding access.
    ///
    /// - If the binding access crosses a function border, the binding is marked as escaping.
    /// - If the binding access is in an eval or with scope, the binding is marked as escaping.
    pub fn access_binding(&self, name: &JsString, eval_or_with: bool) {
        let key = Key::new(name);
        let mut crossed_function_border = false;
        let mut current = self;
        loop {
            if let Some(binding) = current.inner.bindings.borrow_mut().find_mut(key) {
                let context = &current.inner.context;
                if current.inner.unique_id < context.compiled_before.get() && !binding.escapes() {
                    context.missed.set(true);
                }
                binding.flags.insert(BindingFlags::ACCESSED);
                if crossed_function_border || eval_or_with {
                    binding.flags.insert(BindingFlags::ESCAPES);
                }
                if current.is_global() {
                    context.outside.note(key);
                }
                return;
            }
            if let Some(outer) = &current.inner.outer {
                if current.inner.function {
                    crossed_function_border = true;
                }
                current = outer;
            } else {
                current.inner.context.outside.note(key);
                return;
            }
        }
    }

    /// Runs `analyze` on a function in this scope, whose own code is compiled already. Gives also whether
    /// the function used a variable from outside that no other function was expected to use.
    pub(crate) fn analyze_late<T>(&self, analyze: impl FnOnce() -> T) -> (T, bool) {
        let context = &self.inner.context;
        context.compiled_before.set(context.unique_id_ctr.get() + 1);
        context.missed.set(false);
        let result = analyze();
        context.compiled_before.set(0);
        (result, context.missed.get())
    }

    /// Escape enclosing function environment's `this`.
    pub fn escape_this_in_enclosing_function_scope(&self) {
        self.escape_this_in_function_scope_outside_arrows(1);
    }

    /// Escape `this` in the function scope that `this` belongs to, when `this` is in `arrows`
    /// arrow functions nested directly in each other: the scope of the first function that is not
    /// an arrow function, counted outwards from the function scope that holds `self`.
    pub fn escape_this_in_function_scope_outside_arrows(&self, arrows: usize) {
        let mut current = self;
        let mut function_scopes_crossed = 0;

        loop {
            if current.is_function() {
                function_scopes_crossed += 1;
                if function_scopes_crossed > arrows {
                    current.inner.this_escaped.set(true);
                    return;
                }
            }
            if let Some(outer) = &current.inner.outer {
                current = outer;
            } else {
                return;
            }
        }
    }

    /// Creates a mutable binding.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn create_mutable_binding(&self, name: JsString, function_scope: bool) -> BindingLocator {
        let mut bindings = self.inner.bindings.borrow_mut();
        let binding_index = bindings.len() as u32;
        let key = Key::new(&name);
        let hash = key.hash;
        if let Some(binding) = bindings.find(key) {
            return BindingLocator::declarative(
                name,
                self.inner.index.get(),
                binding.index,
                self.inner.unique_id,
            );
        }
        let mut flags = BindingFlags::MUTABLE;
        flags.set(BindingFlags::LEX, !function_scope);
        flags.set(BindingFlags::ESCAPES, self.is_global());
        bindings.push(Binding {
            name: name.clone(),
            hash,
            index: binding_index,
            flags,
            known_integer: None,
        });
        BindingLocator::declarative(
            name,
            self.inner.index.get(),
            binding_index,
            self.inner.unique_id,
        )
    }

    /// Crate an immutable binding.
    #[allow(clippy::cast_possible_truncation)]
    pub(crate) fn create_immutable_binding(&self, name: JsString, strict: bool) {
        let mut bindings = self.inner.bindings.borrow_mut();
        let key = Key::new(&name);
        let hash = key.hash;
        if bindings.find(key).is_some() {
            return;
        }
        let binding_index = bindings.len() as u32;
        let mut flags = BindingFlags::LEX;
        flags.set(BindingFlags::STRICT, strict);
        flags.set(BindingFlags::ESCAPES, self.is_global());
        bindings.push(Binding {
            name,
            hash,
            index: binding_index,
            flags,
            known_integer: None,
        });
    }

    /// Return the binding locator for a mutable binding.
    ///
    /// A `const` of the global scope gives the locator of a name that was not found, and is looked up
    /// when it is set.
    ///
    /// # Errors
    /// Returns an error if the binding is not mutable or does not exist.
    pub fn set_mutable_binding(
        &self,
        name: JsString,
    ) -> Result<IdentifierReference, BindingLocatorError> {
        self.find_outwards(&name, Self::mutable_reference)
            .unwrap_or_else(|| {
                Ok(IdentifierReference::new(
                    BindingLocator::global(name),
                    false,
                    true,
                ))
            })
    }

    #[cfg(feature = "annex-b")]
    /// Return the binding locator for a set operation on an existing var binding.
    ///
    /// # Errors
    /// Returns an error if the binding is not mutable or does not exist.
    pub fn set_mutable_binding_var(
        &self,
        name: JsString,
    ) -> Result<IdentifierReference, BindingLocatorError> {
        let key = Key::new(&name);
        let mut current = Some(self);
        while let Some(scope) = current {
            // A `var` belongs to a function, so the scopes of blocks do not count.
            if scope.is_var_scope()
                && let Some(binding) = scope.inner.bindings.borrow().find(key)
            {
                return scope.mutable_reference(binding);
            }
            current = scope.outer();
        }
        Ok(IdentifierReference::new(
            BindingLocator::global(name),
            false,
            true,
        ))
    }

    /// Gets the outer scope of this scope.
    #[must_use]
    pub fn outer(&self) -> Option<&Self> {
        self.inner.outer.as_ref()
    }

    /// Returns the unique ID of this scope.
    #[must_use]
    pub fn unique_id(&self) -> u32 {
        self.inner.unique_id
    }
}

/// Additional state that all Scopes of a single AST share for bookkeeping.
#[derive(Debug, PartialEq, Default)]
struct ScopeContext {
    /// A counter for unique IDs for Scopes generated as part of this scope tree.
    ///
    /// The value is the highest unique ID assigned so far (initialized with 0
    /// which is also the unique ID of the global scope).
    ///
    /// Only used in the root scope.
    unique_id_ctr: Cell<u32>,

    /// While a function is analysed late: the unique ID of its first scope. The scopes with smaller ones
    /// belong to code that is compiled already.
    compiled_before: Cell<u32>,

    /// Such a function used a variable of that code that the code keeps in a register.
    missed: Cell<bool>,

    /// The names that reach the global scope, while somebody wants to know them.
    outside: outside::Names,
}

impl ScopeContext {
    /// Returns the next unique ID for a scope in this scope tree.
    fn next_unique_id(&self) -> u32 {
        let id = self.unique_id_ctr.get() + 1;
        self.unique_id_ctr.set(id);
        id
    }
}

/// A reference to an identifier in a scope.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct IdentifierReference {
    locator: BindingLocator,
    lexical: bool,
    escapes: bool,
}

impl IdentifierReference {
    /// Create a new identifier reference.
    pub(crate) fn new(locator: BindingLocator, lexical: bool, escapes: bool) -> Self {
        Self {
            locator,
            lexical,
            escapes,
        }
    }

    /// Get the binding locator for this identifier reference.
    #[must_use]
    pub fn locator(&self) -> BindingLocator {
        self.locator.clone()
    }

    /// Returns if the binding can be function local.
    #[must_use]
    pub fn local(&self) -> bool {
        self.locator.scope > 0 && !self.escapes
    }

    /// Returns if the binding is on the global object.
    #[must_use]
    pub fn is_global_object(&self) -> bool {
        self.locator.scope == 0
    }

    /// Check if this identifier reference is lexical.
    #[must_use]
    pub fn is_lexical(&self) -> bool {
        self.lexical
    }
}

/// A binding locator contains all information about a binding that is needed to resolve it at runtime.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct BindingLocator {
    /// Name of the binding.
    name: JsString,

    /// Scope of the binding.
    /// - 0: Global object
    /// - 1: Global declarative scope
    /// - n: Stack scope at index n - 2
    scope: u32,

    /// Index of the binding in the scope.
    binding_index: u32,

    unique_scope_id: u32,

    /// Set for an immutable binding that was found at run time, to whether the binding is strict.
    /// What the compiler finds does not say so: it emits no write of such a binding.
    read_only: Option<bool>,
}

impl BindingLocator {
    /// Creates a new declarative binding locator that has knows indices.
    pub(crate) const fn declarative(
        name: JsString,
        scope_index: u32,
        binding_index: u32,
        unique_scope_id: u32,
    ) -> Self {
        Self {
            name,
            scope: scope_index + 1,
            binding_index,
            unique_scope_id,
            read_only: None,
        }
    }

    /// Creates a binding locator that indicates that the binding is on the global object.
    pub(super) const fn global(name: JsString) -> Self {
        Self {
            name,
            scope: 0,
            binding_index: 0,
            unique_scope_id: 0,
            read_only: None,
        }
    }

    /// For an immutable binding that [`Scope::get_binding_at_run_time`] found, whether it is
    /// strict: a write of it throws in sloppy code too.
    #[must_use]
    pub const fn read_only(&self) -> Option<bool> {
        self.read_only
    }

    /// Returns the name of the binding.
    #[must_use]
    pub const fn name(&self) -> &JsString {
        &self.name
    }

    /// Returns if the binding is located on the global object.
    #[must_use]
    pub const fn is_global(&self) -> bool {
        self.scope == 0
    }

    /// Returns the scope of the binding.
    #[must_use]
    pub fn scope(&self) -> BindingLocatorScope {
        match self.scope {
            0 => BindingLocatorScope::GlobalObject,
            1 => BindingLocatorScope::GlobalDeclarative,
            n => BindingLocatorScope::Stack(n - 2),
        }
    }

    /// Sets the scope of the binding.
    ///
    /// The locator then stands for another binding, so what [`BindingLocator::read_only`] said of
    /// the one before is forgotten.
    pub fn set_scope(&mut self, scope: BindingLocatorScope) {
        self.read_only = None;
        self.scope = match scope {
            BindingLocatorScope::GlobalObject => 0,
            BindingLocatorScope::GlobalDeclarative => 1,
            BindingLocatorScope::Stack(index) => index + 2,
        };
    }

    /// Returns the binding index of the binding.
    #[must_use]
    pub const fn binding_index(&self) -> u32 {
        self.binding_index
    }

    /// Sets the binding index of the binding.
    pub fn set_binding_index(&mut self, index: u32) {
        self.binding_index = index;
    }

    /// Returns the unique scope ID of the binding.
    #[must_use]
    pub fn unique_scope_id(&self) -> u32 {
        self.unique_scope_id
    }
}

/// Action that is returned when a fallible binding operation.
#[derive(Copy, Clone, Debug)]
pub enum BindingLocatorError {
    /// Trying to mutate immutable binding,
    MutateImmutable,

    /// Indicates that any action is silently ignored.
    Silent,
}

/// The scope in which a binding is located.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingLocatorScope {
    /// The binding is located on the global object.
    GlobalObject,

    /// The binding is located in the global declarative scope.
    GlobalDeclarative,

    /// The binding is located in the scope stack at the given index.
    Stack(u32),
}

/// A collection of function scopes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FunctionScopes {
    pub(crate) function_scope: Scope,
    pub(crate) parameters_eval_scope: Option<Scope>,
    pub(crate) parameters_scope: Option<Scope>,
    pub(crate) lexical_scope: Option<Scope>,
    pub(crate) mapped_arguments_object: bool,
    pub(crate) requires_function_scope: bool,
}

impl FunctionScopes {
    /// Returns the function scope for this function.
    #[must_use]
    pub fn function_scope(&self) -> &Scope {
        &self.function_scope
    }

    /// Returns if the arguments object is accessed in this function.
    #[must_use]
    pub fn arguments_object_accessed(&self) -> bool {
        if self
            .function_scope
            .inner
            .bindings
            .borrow()
            .first()
            .as_ref()
            .is_some_and(|b| b.name == "arguments" && b.is_accessed())
        {
            return true;
        }

        if let Some(scope) = &self.parameters_eval_scope
            && scope
                .inner
                .bindings
                .borrow()
                .first()
                .as_ref()
                .is_some_and(|b| b.name == "arguments" && b.is_accessed())
        {
            return true;
        }

        false
    }

    /// Check if the creation of the function scope is required.
    #[must_use]
    pub fn requires_function_scope(&self) -> bool {
        self.requires_function_scope
    }

    /// Returns the parameters eval scope for this function.
    #[must_use]
    pub fn parameters_eval_scope(&self) -> Option<&Scope> {
        self.parameters_eval_scope.as_ref()
    }

    /// Returns the parameters scope for this function.
    #[must_use]
    pub fn parameters_scope(&self) -> Option<&Scope> {
        self.parameters_scope.as_ref()
    }

    /// Returns the lexical scope for this function.
    #[must_use]
    pub fn lexical_scope(&self) -> Option<&Scope> {
        self.lexical_scope.as_ref()
    }

    /// Returns the effective parameter scope for this function.
    #[must_use]
    pub fn parameter_scope(&self) -> Scope {
        if let Some(parameters_eval_scope) = &self.parameters_eval_scope {
            return parameters_eval_scope.clone();
        }
        self.function_scope.clone()
    }

    /// Returns the effective body scope for this function.
    #[must_use]
    pub fn body_scope(&self) -> Scope {
        if let Some(lexical_scope) = &self.lexical_scope {
            return lexical_scope.clone();
        }
        if let Some(parameters_scope) = &self.parameters_scope {
            return parameters_scope.clone();
        }
        if let Some(parameters_eval_scope) = &self.parameters_eval_scope {
            return parameters_eval_scope.clone();
        }
        self.function_scope.clone()
    }

    /// Marks all bindings in all scopes as escaping.
    pub(crate) fn escape_all_bindings(&self) {
        self.function_scope.escape_all_bindings();
        if let Some(parameters_eval_scope) = &self.parameters_eval_scope {
            parameters_eval_scope.escape_all_bindings();
        }
        if let Some(parameters_scope) = &self.parameters_scope {
            parameters_scope.escape_all_bindings();
        }
        if let Some(lexical_scope) = &self.lexical_scope {
            lexical_scope.escape_all_bindings();
        }
    }

    pub(crate) fn reorder_binding_indices(&self) {
        self.function_scope.reorder_binding_indices();
        if let Some(parameters_eval_scope) = &self.parameters_eval_scope {
            parameters_eval_scope.reorder_binding_indices();
        }
        if let Some(parameters_scope) = &self.parameters_scope {
            parameters_scope.reorder_binding_indices();
        }
        if let Some(lexical_scope) = &self.lexical_scope {
            lexical_scope.reorder_binding_indices();
        }
    }
}

#[cfg(feature = "arbitrary")]
impl<'a> arbitrary::Arbitrary<'a> for FunctionScopes {
    fn arbitrary(_u: &mut arbitrary::Unstructured<'a>) -> arbitrary::Result<Self> {
        Ok(Self {
            function_scope: Scope::new_global(),
            parameters_eval_scope: None,
            parameters_scope: None,
            lexical_scope: None,
            mapped_arguments_object: false,
            requires_function_scope: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_names_with_one_hash_are_two_names() {
        let names: Vec<_> = (0..20)
            .map(|i| JsString::from(format!("name{i}").as_str()))
            .collect();
        let hash = 7;
        let mut bindings = Bindings::default();
        for (index, name) in names.iter().enumerate() {
            // Before and after the list has its table.
            assert!(bindings.find(Key { name, hash }).is_none());
            bindings.push(Binding {
                name: name.clone(),
                hash,
                index: u32::try_from(index).unwrap(),
                flags: BindingFlags::MUTABLE,
                known_integer: None,
            });
            for (at, name) in names.iter().enumerate().take(index + 1) {
                let found = bindings.find(Key { name, hash }).unwrap();
                assert_eq!(found.index as usize, at);
            }
        }
    }

    #[test]
    fn the_number_of_escaping_bindings_follows_every_change() {
        let outer = Scope::new(Scope::new_global(), true);
        let inner = Scope::new(outer.clone(), true);
        let names = ["a", "b", "c"].map(JsString::from);
        for name in &names {
            drop(outer.create_mutable_binding(name.clone(), false));
        }
        assert_eq!(outer.num_bindings_non_local(), 0);
        inner.access_binding(&names[1], false);
        assert_eq!(outer.num_bindings_non_local(), 1);
        outer.access_binding(&names[0], false);
        assert_eq!(outer.num_bindings_non_local(), 1);
        outer.escape_all_bindings();
        assert_eq!(outer.num_bindings_non_local(), 3);

        // All bindings of the global scope escape.
        let global = Scope::new_global();
        assert_eq!(global.num_bindings_non_local(), 0);
        drop(global.create_mutable_binding(names[0].clone(), false));
        assert_eq!(global.num_bindings_non_local(), 1);
        global.create_immutable_binding(names[1].clone(), true);
        assert_eq!(global.num_bindings_non_local(), 2);
    }

    #[test]
    fn the_error_for_setting_an_immutable_binding_says_whether_it_is_strict() {
        let outer = Scope::new(Scope::new_global(), true);
        let inner = Scope::new(outer.clone(), false);
        let (strict, silent) = (JsString::from("strict"), JsString::from("silent"));
        outer.create_immutable_binding(strict.clone(), true);
        outer.create_immutable_binding(silent.clone(), false);
        for scope in [&outer, &inner] {
            assert!(matches!(
                scope.set_mutable_binding(strict.clone()),
                Err(BindingLocatorError::MutateImmutable)
            ));
            assert!(matches!(
                scope.set_mutable_binding(silent.clone()),
                Err(BindingLocatorError::Silent)
            ));
        }
    }

    #[test]
    fn eval_may_shadow_what_is_outside_a_function_with_an_eval() {
        let global = Scope::new_global();
        let outer = Scope::new(global.clone(), false);
        let function = Scope::new(outer.clone(), true);
        let block = Scope::new(function.clone(), false);
        let (outside, inside) = (JsString::from("outside"), JsString::from("inside"));
        outer.create_immutable_binding(outside.clone(), true);
        block.create_immutable_binding(inside.clone(), true);
        assert!(!block.eval_may_shadow(&outside));
        function.set_contains_direct_eval();
        assert!(block.eval_may_shadow(&outside));
        assert!(!block.eval_may_shadow(&inside));
        assert!(!outer.eval_may_shadow(&outside));
    }

    #[test]
    fn a_name_of_a_script_is_in_the_global_scope_when_it_is_declared() {
        let global = Scope::new_global();
        let name = JsString::from("a");
        global.create_script_binding(name.clone(), false);
        assert!(global.has_binding(&name) && !global.has_lex_binding(&name));
        assert_eq!(global.is_binding_mutable(&name), Some(false));

        // Another script that has not run either.
        global.create_script_binding(name.clone(), true);
        assert_eq!(global.num_bindings(), 1);
        assert_eq!(global.is_binding_mutable(&name), Some(true));
        global.declare_global(&name);
        assert!(global.has_lex_binding(&name));

        // A `const` can be relied on in its own script, and everywhere once it is declared.
        let name = JsString::from("c");
        global.create_script_binding(name.clone(), false);
        assert!(!global.is_surely_constant(&name));
        global.set_compiled_now(&name, true);
        assert!(global.is_surely_constant(&name));
        global.set_compiled_now(&name, false);
        assert!(!global.is_surely_constant(&name));
        global.declare_global(&name);
        assert!(global.is_surely_constant(&name));

        // A script that will be refused does not change a name that is declared.
        let name = JsString::from("b");
        global.create_script_binding(name.clone(), false);
        global.declare_global(&name);
        global.create_script_binding(name.clone(), true);
        assert_eq!(global.is_binding_mutable(&name), Some(false));

        // Any other scope has its names from the start.
        let block = Scope::new(global, false);
        drop(block.create_mutable_binding(name.clone(), false));
        assert!(block.has_lex_binding(&name));
    }

    #[test]
    fn a_global_const_is_looked_up_by_its_name_when_it_is_set() {
        let global = Scope::new_global();
        let inner = Scope::new(global.clone(), true);
        let name = JsString::from("a");
        global.create_immutable_binding(name.clone(), true);
        for scope in [&global, &inner] {
            let reference = scope.set_mutable_binding(name.clone()).unwrap();
            assert!(reference.is_global_object());
            let found = scope.get_identifier_reference(name.clone());
            assert!(!found.is_global_object());
        }
    }
}
