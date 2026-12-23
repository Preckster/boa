//! Which `let`, `const` and `class` names of the global scope exist by now.
//!
//! The compile-time [`Scope`][boa_ast::scope::Scope] of a realm gets the names of a script when the
//! script is *parsed*. For the program they exist from the moment the script *runs*
//! (`GlobalDeclarationInstantiation`), and functions that were compiled earlier see them from then on.
//! So the place of a global name that was found when a function was compiled is only a guess:
//!
//! - A name that was not found may have been declared since. It is looked up when it is used, and
//!   [`GlobalNameCache`] keeps the answer until the next name is declared.
//! - A name that was found may not be declared yet. Its binding then has no value, so this is only
//!   looked at after a read that found none.

use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// The script has been parsed and has not run.
    Undeclared,
    /// `let` or `class`.
    Mutable,
    /// `const`.
    Immutable,
}

/// The state of each binding of a realm's global declarative environment.
#[derive(Debug, Default)]
pub(crate) struct GlobalNames {
    states: RefCell<Vec<State>>,
    /// How many names are declared. A name stays declared, so equal counts mean the same names.
    declared: Cell<u32>,
}

impl GlobalNames {
    /// Returns how many names are declared.
    #[inline]
    pub(crate) fn declared(&self) -> u32 {
        self.declared.get()
    }

    /// Declares the binding with this index.
    pub(crate) fn declare(&self, index: u32, mutable: bool) {
        let index = index as usize;
        let mut states = self.states.borrow_mut();
        if states.len() <= index {
            states.resize(index + 1, State::Undeclared);
        }
        if states[index] == State::Undeclared {
            self.declared.set(self.declared.get() + 1);
        }
        states[index] = if mutable {
            State::Mutable
        } else {
            State::Immutable
        };
    }

    /// Returns whether the binding with this index is declared.
    pub(crate) fn is_declared(&self, index: u32) -> bool {
        self.state(index) != State::Undeclared
    }

    /// Returns whether the binding with this index is a declared `const`.
    pub(crate) fn is_immutable(&self, index: u32) -> bool {
        self.state(index) == State::Immutable
    }

    fn state(&self, index: u32) -> State {
        self.states
            .borrow()
            .get(index as usize)
            .copied()
            .unwrap_or(State::Undeclared)
    }
}

/// Where one global name of a code block was found the last time.
///
/// A code block only ever runs in one realm, so the number of declared names says whether the answer
/// still holds.
#[derive(Clone, Debug, Default)]
pub(crate) struct GlobalNameCache {
    /// [`GlobalNames::declared`] at that time. Nobody asks while it is 0.
    declared: Cell<u32>,
    /// The index of the binding, or `None` for a name of the global object.
    index: Cell<Option<u32>>,
}

impl GlobalNameCache {
    /// Returns the kept answer if it was found with this number of declared names, and looks the name
    /// up otherwise.
    #[inline]
    pub(crate) fn get_or_find(
        &self,
        declared: u32,
        find: impl FnOnce() -> Option<u32>,
    ) -> Option<u32> {
        if self.declared.get() != declared {
            self.index.set(find());
            self.declared.set(declared);
        }
        self.index.get()
    }
}
