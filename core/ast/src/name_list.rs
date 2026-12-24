//! A list of names that is asked often whether it has a name.

use boa_interner::Sym;
use rustc_hash::FxHashSet;
use std::ops::Deref;

/// Up to this many names are looked through one by one, which is faster than a hash.
const FEW: usize = 16;

/// Names in the order in which they were added.
///
/// The declarations of a script or a function are instantiated name by name, and for each one the
/// specification asks whether a list has it already. Bundled scripts have functions with thousands of
/// variables, so a longer list has a set of its names beside it.
#[derive(Debug, Clone, Default)]
pub struct NameList {
    names: Vec<Sym>,
    /// The same names, or empty while there are at most [`FEW`].
    set: FxHashSet<Sym>,
}

impl NameList {
    /// Creates an empty list. It allocates nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the list has `name`.
    #[must_use]
    pub fn contains(&self, name: &Sym) -> bool {
        if self.names.len() <= FEW {
            self.names.contains(name)
        } else {
            self.set.contains(name)
        }
    }

    /// Adds `name` at the end, also when the list has it already.
    pub fn push(&mut self, name: Sym) {
        self.names.push(name);
        if self.names.len() == FEW + 1 {
            self.set.extend(&self.names);
        } else if self.names.len() > FEW {
            self.set.insert(name);
        }
    }
}

impl From<Vec<Sym>> for NameList {
    fn from(names: Vec<Sym>) -> Self {
        let mut set = FxHashSet::default();
        if names.len() > FEW {
            set.extend(&names);
        }
        Self { names, set }
    }
}

impl Deref for NameList {
    type Target = [Sym];

    fn deref(&self) -> &Self::Target {
        &self.names
    }
}

impl IntoIterator for NameList {
    type Item = Sym;
    type IntoIter = std::vec::IntoIter<Sym>;

    fn into_iter(self) -> Self::IntoIter {
        self.names.into_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::{FEW, NameList};
    use boa_interner::{Interner, Sym};

    fn names(count: usize) -> Vec<Sym> {
        let mut interner = Interner::default();
        (0..count)
            .map(|i| interner.get_or_intern(format!("name{i}").as_str()))
            .collect()
    }

    /// Around the length at which the set is made, a list has what was added and nothing else.
    #[test]
    fn has_what_was_added() {
        let all = names(3 * FEW);
        let mut list = NameList::new();
        for (count, name) in all.iter().enumerate() {
            let made = NameList::from(all[..count].to_vec());
            for (i, other) in all.iter().enumerate() {
                assert_eq!(list.contains(other), i < count, "{i} of {count}, pushed");
                assert_eq!(made.contains(other), i < count, "{i} of {count}, made");
            }
            list.push(*name);
        }
        assert_eq!(&*list, all.as_slice());
        assert_eq!(list.into_iter().collect::<Vec<_>>(), all);
    }

    /// A list that was made from another one goes on in the same way.
    #[test]
    fn goes_on_after_from() {
        let all = names(3 * FEW);
        for start in [0, 1, FEW - 1, FEW, FEW + 1, 2 * FEW] {
            let mut list = NameList::from(all[..start].to_vec());
            for name in &all[start..] {
                assert!(!list.contains(name));
                list.push(*name);
                assert!(list.contains(name));
            }
            assert!(all.iter().all(|name| list.contains(name)), "from {start}");
        }
    }

    /// Parameters may have the same name twice.
    #[test]
    fn keeps_a_name_that_is_there_twice() {
        let mut twice = names(FEW);
        twice.extend(twice.clone());
        let mut list = NameList::from(twice.clone());
        assert_eq!(&*list, twice.as_slice());
        list.push(twice[0]);
        assert_eq!(list.len(), 2 * FEW + 1);
        assert!(twice.iter().all(|name| list.contains(name)));
    }
}
