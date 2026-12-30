//! Copies of the scopes of a function, for the same function in another place.
//!
//! This file belongs to the topic `same-text` of the Preckster fork of Boa (see `PRECK.md`). It is not
//! part of Boa 0.22.0.

use super::{Binding, BindingFlags, BindingLocator, Inner, Scope, ScopeContext};
use boa_string::JsString;
use rustc_hash::FxHashMap;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

/// All that the compiler can learn about a name that a function takes from the scopes around it, but for
/// the place of the binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NameOutside {
    flags: BindingFlags,
    known_integer: Option<i32>,
    global: bool,
}

impl Scope {
    /// What the compiler can learn here about `name`. `None` if no scope has it.
    #[must_use]
    pub fn name_outside(&self, name: &JsString) -> Option<NameOutside> {
        self.find_outwards(name, |scope, binding| NameOutside {
            // Only the function that declares a variable asks whether it is used.
            flags: binding.flags.difference(BindingFlags::ACCESSED),
            known_integer: binding.known_integer,
            global: scope.is_global(),
        })
    }

    /// The unique ID of the scope that was made last in this tree of scopes.
    #[must_use]
    pub fn last_unique_id(&self) -> u32 {
        self.inner.context.unique_id_ctr.get()
    }

    /// Whether the compiler and the running code can take this scope for `other`: a test of [`ScopeCopies`].
    /// The scopes around the two count by their place only.
    #[doc(hidden)]
    #[must_use]
    pub fn is_like(&self, other: &Self) -> bool {
        let (a, b) = (&self.inner, &other.inner);
        let (ours, theirs) = (a.bindings.borrow(), b.bindings.borrow());
        a.index == b.index
            && a.function == b.function
            && a.parameter_var == b.parameter_var
            && a.catch_identifier == b.catch_identifier
            && a.open_to_eval == b.open_to_eval
            && a.contains_direct_eval == b.contains_direct_eval
            && a.this_escaped == b.this_escaped
            && a.before_eval == b.before_eval
            && a.outer.as_ref().map(Self::scope_index) == b.outer.as_ref().map(Self::scope_index)
            && ours.len() == theirs.len()
            && ours.iter().zip(theirs.iter()).all(|(a, b)| {
                a.name == b.name
                    && a.index == b.index
                    && a.known_integer == b.known_integer
                    && a.flags.difference(BindingFlags::ACCESSED)
                        == b.flags.difference(BindingFlags::ACCESSED)
            })
    }
}

/// Makes the scopes of a function that was analysed in one place into those of the same function in another.
#[derive(Debug)]
pub struct ScopeCopies {
    /// The scope around the function that was analysed.
    from: Scope,
    /// The scope around the other one.
    to: Scope,
    /// The scopes of the function have larger unique IDs than this.
    after: u32,
    /// What is added to a unique ID and to the index of a scope, both wrapping.
    ids: u32,
    indices: u32,
    /// Whether `to` only stands for `from`, and knows none of its names.
    detached: bool,
    /// By the unique ID of the scope that was copied.
    made: FxHashMap<u32, Scope>,
}

impl ScopeCopies {
    /// `from` is the scope around the function that was analysed, `to` the one around the other. The
    /// analysis gave the function the unique IDs after `after`, up to `until`.
    #[must_use]
    pub fn new(from: Scope, to: Scope, after: u32, until: u32) -> Self {
        let last = &to.inner.context.unique_id_ctr;
        let ids = last.get().wrapping_sub(after);
        last.set(last.get() + (until - after));
        let indices = to.scope_index().wrapping_sub(from.scope_index());
        Self {
            from,
            to,
            after,
            ids,
            indices,
            detached: false,
            made: FxHashMap::default(),
        }
    }

    /// For copies that are kept without the scopes around the function. All in them stays as it is, but an
    /// empty scope stands for `from`: see [`Self::around`]. That one is the `from` of later copies of them.
    #[must_use]
    pub fn detached(from: Scope, after: u32, until: u32) -> Self {
        let inner = &from.inner;
        let to = Scope {
            inner: Rc::new(Inner {
                unique_id: inner.unique_id,
                outer: None,
                index: inner.index.clone(),
                bindings: RefCell::default(),
                function: inner.function,
                parameter_var: inner.parameter_var,
                catch_identifier: inner.catch_identifier,
                open_to_eval: inner.open_to_eval.clone(),
                contains_direct_eval: inner.contains_direct_eval.clone(),
                this_escaped: inner.this_escaped.clone(),
                before_eval: inner.before_eval.clone(),
                context: Rc::new(ScopeContext {
                    unique_id_ctr: Cell::new(until),
                    ..ScopeContext::default()
                }),
            }),
        };
        Self {
            from,
            to,
            after,
            ids: 0,
            indices: 0,
            detached: true,
            made: FxHashMap::default(),
        }
    }

    /// The scope around the copies.
    #[must_use]
    pub fn around(&self) -> &Scope {
        &self.to
    }

    /// About how many bytes the copies hold that were made, with the names in them.
    #[must_use]
    pub fn heap_size(&self) -> usize {
        self.made
            .values()
            .map(|scope| {
                let bindings = scope.inner.bindings.borrow();
                let names: usize = bindings.list.iter().map(|b| b.name.heap_size()).sum();
                size_of::<Inner>()
                    + bindings.list.capacity() * size_of::<Binding>()
                    + bindings.positions.capacity() * (size_of::<usize>() + 1)
                    + names
            })
            .sum()
    }

    /// The copy of `scope`, which is one of the function or the one around it. There is one copy of each.
    /// `None` for any other scope.
    pub fn scope(&mut self, scope: &Scope) -> Option<Scope> {
        let mut missing = Vec::new();
        let mut current = scope;
        let mut copy = loop {
            if Rc::ptr_eq(&current.inner, &self.from.inner) {
                break self.to.clone();
            }
            if current.unique_id() <= self.after {
                return None;
            }
            if let Some(made) = self.made.get(&current.unique_id()) {
                break made.clone();
            }
            missing.push(current);
            current = current.outer()?;
        };
        for scope in missing.into_iter().rev() {
            let inner = &scope.inner;
            copy = Scope {
                inner: Rc::new(Inner {
                    unique_id: inner.unique_id.wrapping_add(self.ids),
                    outer: Some(copy),
                    index: Cell::new(inner.index.get().wrapping_add(self.indices)),
                    bindings: RefCell::new(inner.bindings.borrow().clone()),
                    function: inner.function,
                    parameter_var: inner.parameter_var,
                    catch_identifier: inner.catch_identifier,
                    open_to_eval: inner.open_to_eval.clone(),
                    contains_direct_eval: inner.contains_direct_eval.clone(),
                    this_escaped: inner.this_escaped.clone(),
                    before_eval: inner.before_eval.clone(),
                    context: self.to.inner.context.clone(),
                }),
            };
            self.made.insert(inner.unique_id, copy.clone());
        }
        Some(copy)
    }

    /// The locator that the compiler would have made of `locator` in the other place. `None` if the name
    /// stands for something else there.
    #[must_use]
    pub fn locator(&self, locator: &BindingLocator) -> Option<BindingLocator> {
        if self.detached || locator.is_global() {
            return Some(locator.clone());
        }
        if locator.unique_scope_id > self.after {
            let mut locator = locator.clone();
            locator.scope = locator.scope.wrapping_add(self.indices);
            locator.unique_scope_id = locator.unique_scope_id.wrapping_add(self.ids);
            return Some(locator);
        }
        let found = self
            .to
            .get_identifier_reference(locator.name.clone())
            .locator();
        (!found.is_global()).then_some(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Locators and copies are found by the unique ID, so no two scopes of a tree may share one.
    #[test]
    fn a_scope_made_after_the_copies_has_an_id_of_its_own() {
        let from = Scope::new(Scope::new_global(), true);
        let after = from.last_unique_id();
        let inner = Scope::new(from.clone(), true);
        let to = Scope::new(Scope::new_global(), true);

        let mut copies = ScopeCopies::new(from, to.clone(), after, inner.last_unique_id());
        let copy = copies.scope(&inner).expect("a scope of the function");
        let later = Scope::new(to.clone(), true);

        assert_ne!(copy.unique_id(), to.unique_id());
        assert_ne!(copy.unique_id(), later.unique_id());
    }

    /// What is kept of a function holds nothing of the scopes around it, and is copied as the function is.
    #[test]
    fn detached_copies_let_the_scopes_around_go() {
        let name = JsString::from("a");
        let global = Scope::new_global();
        let from = Scope::new(global.clone(), true);
        let after = from.last_unique_id();
        let inner = Scope::new(from.clone(), true);
        drop(inner.create_mutable_binding(name.clone(), false));
        let until = inner.last_unique_id();

        let mut detached = ScopeCopies::detached(from.clone(), after, until);
        let kept = detached.scope(&inner).expect("a scope of the function");
        let around = detached.around().clone();
        assert!(kept.is_like(&inner));
        assert!(detached.heap_size() > size_of::<Inner>());
        drop(detached);
        assert_eq!(Rc::strong_count(&global.inner), 2);
        // `from` and the scope of the function.
        assert_eq!(Rc::strong_count(&from.inner), 2);

        let to = Scope::new(Scope::new_global(), true);
        let copy = ScopeCopies::new(around, to, after, until)
            .scope(&kept)
            .expect("a scope that was kept");
        assert!(copy.is_like(&inner));
        assert!(copy.has_binding(&name));
    }
}
