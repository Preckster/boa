//! The names that a script or module takes from the global scope.
//!
//! This file belongs to the topic `whole-scripts` of the Preckster fork of Boa (see `PRECK.md`). It is not
//! part of Boa 0.22.0.
//!
//! The finished code of a script can be taken for another realm only if the compiler would learn the same
//! of these names there. The analysis of the scopes goes from every use of a name outwards, so it meets them all.

use super::{Key, Scope};
use boa_string::JsString;
use hashbrown::HashTable;
use std::cell::RefCell;

/// What was noted of one script or module.
#[derive(Debug, Default)]
struct Noted {
    /// Each name once, with its hash as in [`Key`].
    names: HashTable<(u64, JsString)>,
    direct_eval: bool,
}

/// `None` while nobody wants to know the names.
#[derive(Debug, Default)]
pub(super) struct Names(RefCell<Option<Noted>>);

/// It says nothing about the scopes.
impl PartialEq for Names {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Names {
    /// Notes a name that no scope has but the global one, if any.
    pub(super) fn note(&self, key: Key<'_>) {
        if let Some(noted) = &mut *self.0.borrow_mut() {
            noted
                .names
                .entry(
                    key.hash,
                    |(hash, name)| *hash == key.hash && name == key.name,
                    |(hash, _)| *hash,
                )
                .or_insert_with(|| (key.hash, key.name.clone()));
        }
    }
}

impl Scope {
    /// Runs `analyze`, which analyses a script or module in this global scope. Gives also the names that reach
    /// this scope, or `None` if there is a direct `eval` in what was analysed: its text can use any name.
    pub fn with_names_outside<T>(&self, analyze: impl FnOnce() -> T) -> (T, Option<Vec<JsString>>) {
        let noted = &self.inner.context.outside.0;
        *noted.borrow_mut() = Some(Noted::default());
        let result = analyze();
        let names = noted
            .borrow_mut()
            .take()
            .filter(|noted| !noted.direct_eval)
            .map(|noted| noted.names.into_iter().map(|(_, name)| name).collect());
        (result, names)
    }

    /// Says that there is a direct `eval` in what is analysed.
    pub(crate) fn note_direct_eval(&self) {
        if let Some(noted) = &mut *self.inner.context.outside.0.borrow_mut() {
            noted.direct_eval = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_that_reach_the_global_scope_are_noted() {
        let global = Scope::new_global();
        let name = |text: &str| JsString::from(text);
        drop(global.create_mutable_binding(name("known"), false));
        let function = Scope::new(global.clone(), true);
        drop(function.create_mutable_binding(name("own"), false));
        function.access_binding(&name("before"), false);
        let ((), names) = global.with_names_outside(|| {
            for text in ["known", "own", "missing", "missing"] {
                function.access_binding(&name(text), false);
            }
        });
        function.access_binding(&name("after"), false);
        let mut names: Vec<_> = names
            .expect("there is no eval")
            .iter()
            .map(JsString::to_std_string_escaped)
            .collect();
        names.sort();
        assert_eq!(names, ["known", "missing"]);
        let ((), names) = global.with_names_outside(|| function.note_direct_eval());
        assert!(names.is_none());
        assert_eq!(global.with_names_outside(|| ()).1, Some(Vec::new()));
    }
}
