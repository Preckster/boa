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
    ///
    /// Whether `this` escapes is left out: only the analysis of the function itself reads that, before it is
    /// compiled. An arrow function in it that is compiled later can still set it.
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

/// The unique IDs that the scopes of one function, script or module got. Others can have been made between its
/// parse and its compile: those are not in here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScopeIds {
    /// Each has the IDs after the first number, up to the second. The second one begins where the first one ends
    /// or later.
    parts: [(u32, u32); 2],
}

impl ScopeIds {
    /// The IDs after `after`, up to `until`.
    #[must_use]
    pub const fn new(after: u32, until: u32) -> Self {
        Self::of_two((after, until), (until, until))
    }

    /// The IDs of `first` and those of `second`, which were given later: each after the first number, up to the
    /// second.
    #[must_use]
    pub const fn of_two(first: (u32, u32), second: (u32, u32)) -> Self {
        Self {
            parts: [first, second],
        }
    }

    /// How many there are.
    #[must_use]
    pub const fn count(self) -> u32 {
        let [first, second] = self.parts;
        (first.1 - first.0) + (second.1 - second.0)
    }

    /// Which of them `id` is, counted from 1. `None` if it is of something else.
    const fn position(self, id: u32) -> Option<u32> {
        let [first, second] = self.parts;
        if id > first.0 && id <= first.1 {
            Some(id - first.0)
        } else if id > second.0 && id <= second.1 {
            Some((first.1 - first.0) + (id - second.0))
        } else {
            None
        }
    }
}

/// Makes the scopes of a function that was analysed in one place into those of the same function in another.
#[derive(Debug)]
pub struct ScopeCopies {
    /// The scope around the function that was analysed.
    from: Scope,
    /// The scope around the other one.
    to: Scope,
    /// The unique IDs of the scopes of the function.
    ids: ScopeIds,
    /// The copies get the unique IDs after this, without a gap.
    last: u32,
    /// What is added to the index of a scope, wrapping.
    indices: u32,
    /// Whether `to` only stands for `from`, and knows none of its names.
    detached: bool,
    /// By the unique ID of the scope that was copied.
    made: FxHashMap<u32, Scope>,
}

impl ScopeCopies {
    /// `from` is the scope around the function that was analysed, `to` the one around the other. The scopes of
    /// the function have the unique IDs `ids`. `None` if there are not so many left for `to`.
    #[must_use]
    pub fn new(from: Scope, to: Scope, ids: ScopeIds) -> Option<Self> {
        let counter = &to.inner.context.unique_id_ctr;
        let last = counter.get();
        counter.set(last.checked_add(ids.count())?);
        let indices = to.scope_index().wrapping_sub(from.scope_index());
        Some(Self {
            from,
            to,
            ids,
            last,
            indices,
            detached: false,
            made: FxHashMap::default(),
        })
    }

    /// For copies that are kept without the scopes around the function. All in them stays as it is, but an
    /// empty scope stands for `from`: see [`Self::around`]. That one is the `from` of later copies of them.
    #[must_use]
    pub fn detached(from: Scope, ids: ScopeIds) -> Self {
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
                    unique_id_ctr: Cell::new(ids.parts[1].1),
                    ..ScopeContext::default()
                }),
            }),
        };
        Self {
            from,
            to,
            ids,
            last: 0,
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

    /// The unique ID of the copy of the scope with the unique ID `id`. `None` if that one is not of the function.
    fn id(&self, id: u32) -> Option<u32> {
        let position = self.ids.position(id)?;
        Some(if self.detached {
            id
        } else {
            self.last + position
        })
    }

    /// About how many bytes the copies hold that were made, without the names in them: see [`Self::names`].
    #[must_use]
    pub fn heap_size(&self) -> usize {
        self.made
            .values()
            .map(|scope| {
                let bindings = scope.inner.bindings.borrow();
                size_of::<Inner>()
                    + bindings.list.capacity() * size_of::<Binding>()
                    + bindings.positions.capacity() * (size_of::<usize>() + 1)
            })
            .sum()
    }

    /// The names in the copies that were made. One that is in several scopes comes several times.
    #[must_use]
    pub fn names(&self) -> Vec<JsString> {
        let mut names = Vec::new();
        for scope in self.made.values() {
            let bindings = scope.inner.bindings.borrow();
            names.extend(bindings.list.iter().map(|binding| binding.name.clone()));
        }
        names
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
            let id = self.id(current.unique_id())?;
            if let Some(made) = self.made.get(&current.unique_id()) {
                break made.clone();
            }
            missing.push((current, id));
            current = current.outer()?;
        };
        for (scope, unique_id) in missing.into_iter().rev() {
            let inner = &scope.inner;
            copy = Scope {
                inner: Rc::new(Inner {
                    unique_id,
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
        if let Some(id) = self.id(locator.unique_scope_id) {
            let mut locator = locator.clone();
            locator.scope = locator.scope.wrapping_add(self.indices);
            locator.unique_scope_id = id;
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

        let ids = ScopeIds::new(after, inner.last_unique_id());
        let mut copies = ScopeCopies::new(from, to.clone(), ids).expect("there are IDs left");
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
        let ids = ScopeIds::new(after, inner.last_unique_id());

        let mut detached = ScopeCopies::detached(from.clone(), ids);
        let kept = detached.scope(&inner).expect("a scope of the function");
        let around = detached.around().clone();
        assert!(kept.is_like(&inner));
        assert!(detached.heap_size() > size_of::<Inner>());
        assert_eq!(detached.names(), std::slice::from_ref(&name));
        drop(detached);
        assert_eq!(Rc::strong_count(&global.inner), 2);
        // `from` and the scope of the function.
        assert_eq!(Rc::strong_count(&from.inner), 2);

        let to = Scope::new(Scope::new_global(), true);
        let copy = ScopeCopies::new(around, to, ids)
            .expect("there are IDs left")
            .scope(&kept)
            .expect("a scope that was kept");
        assert!(copy.is_like(&inner));
        assert!(copy.has_binding(&name));
    }

    /// What was made between the parse and the compile of a text is not of the text, and its copies take no IDs
    /// for it.
    #[test]
    fn scopes_made_in_between_are_not_copied() {
        let from = Scope::new_global();
        let parsed = Scope::new(from.clone(), true);
        let until = parsed.last_unique_id();
        let others: Vec<_> = (0..5).map(|_| Scope::new(from.clone(), true)).collect();
        let after = from.last_unique_id();
        let compiled = Scope::new(parsed.clone(), false);
        let ids = ScopeIds::of_two((0, until), (after, from.last_unique_id()));
        assert_eq!(ids.count(), 2);

        let to = Scope::new_global();
        let before = Scope::new(to.clone(), true).unique_id();
        let mut copies = ScopeCopies::new(from, to.clone(), ids).expect("there are IDs left");
        assert_eq!(to.last_unique_id(), before + 2);
        let copy = copies.scope(&compiled).expect("a scope of the text");
        let outer = copies.scope(&parsed).expect("a scope of the text");
        assert_eq!(copy.outer().map(Scope::unique_id), Some(before + 1));
        assert_eq!(outer.unique_id(), before + 1);
        assert_eq!(copy.unique_id(), before + 2);
        for other in &others {
            assert!(copies.scope(other).is_none());
        }
    }

    /// Two scopes with one ID could be taken for each other, so nothing is copied when the IDs run out.
    #[test]
    fn nothing_is_copied_when_the_ids_run_out() {
        let from = Scope::new_global();
        let ids = ScopeIds::new(0, Scope::new(from.clone(), true).unique_id());
        let to = Scope::new_global();
        to.inner.context.unique_id_ctr.set(u32::MAX - 1);
        assert!(ScopeCopies::new(from.clone(), to.clone(), ids).is_some());
        assert_eq!(to.last_unique_id(), u32::MAX);
        assert!(ScopeCopies::new(from, to.clone(), ids).is_none());
        assert_eq!(to.last_unique_id(), u32::MAX);
    }
}
