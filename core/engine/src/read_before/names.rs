//! Counts a name once that several kept scripts and functions share.
//!
//! This file belongs to the topic `read-before` of the Preckster fork of Boa (see `PRECK.md`). It is not
//! part of Boa 0.22.0.
//!
//! The functions of a script share the strings of their names: `length` is one string, however many of them ask
//! for it. So its bytes come with the first kept entry that holds it and go with the last one.

use crate::JsString;
use rustc_hash::FxHashMap;
use std::rc::Rc;

/// What a name takes in the table of [`SharedNames`], about.
const PLACE: usize = 32;

/// What a kept script or function takes.
#[derive(Clone, Debug, Default)]
pub(crate) struct Held {
    /// All but the strings of its names.
    bytes: usize,
    /// Each string that it holds, once. While it is kept no other string can have one of their addresses.
    names: Option<Rc<[JsString]>>,
}

impl Held {
    /// `bytes` is all but the strings of the `names`, which may be in there more than once.
    pub(crate) fn new(bytes: usize, mut names: Vec<&JsString>) -> Self {
        names.sort_unstable_by_key(|name| name.address());
        names.dedup_by_key(|name| name.address());
        let names: Rc<[JsString]> = names.into_iter().cloned().collect();
        Self {
            bytes: bytes + size_of_val(&*names) + 2 * size_of::<usize>(),
            names: Some(names),
        }
    }

    /// All but the strings of its names.
    pub(crate) const fn bytes(&self) -> usize {
        self.bytes
    }

    fn names(&self) -> &[JsString] {
        self.names.as_deref().unwrap_or_default()
    }
}

/// How many entries hold a name.
#[derive(Clone, Copy, Debug, Default)]
struct Holders {
    all: u32,
    /// Those of them that have a place.
    placed: u32,
}

/// The names of all that one context keeps, by the addresses of their strings.
#[derive(Debug, Default)]
pub(crate) struct SharedNames(FxHashMap<usize, Holders>);

impl SharedNames {
    fn bytes_of(name: &JsString) -> usize {
        name.heap_size() + PLACE
    }

    /// Whether no entry holds a name.
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Notes one more entry. Gives the bytes of the names that no other one holds.
    pub(crate) fn hold(&mut self, held: &Held) -> usize {
        let mut bytes = 0;
        for name in held.names() {
            let holders = self.0.entry(name.address()).or_default();
            holders.all += 1;
            if holders.all == 1 {
                bytes += Self::bytes_of(name);
            }
        }
        bytes
    }

    /// Takes back [`Self::hold`]. If the entry had a place, [`Self::displace`] comes first.
    pub(crate) fn let_go(&mut self, held: &Held) -> usize {
        let mut bytes = 0;
        for name in held.names() {
            if let Some(holders) = self.0.get_mut(&name.address()) {
                holders.all -= 1;
                if holders.all == 0 {
                    debug_assert_eq!(holders.placed, 0, "the place goes first");
                    self.0.remove(&name.address());
                    bytes += Self::bytes_of(name);
                }
            }
        }
        if self.0.is_empty() {
            self.0 = FxHashMap::default();
        }
        bytes
    }

    /// Notes that an entry has a place now. Gives the bytes of the names that no other one with a place holds.
    pub(crate) fn place(&mut self, held: &Held) -> usize {
        let mut bytes = 0;
        for name in held.names() {
            if let Some(holders) = self.0.get_mut(&name.address()) {
                holders.placed += 1;
                if holders.placed == 1 {
                    bytes += Self::bytes_of(name);
                }
            }
        }
        bytes
    }

    /// Takes back [`Self::place`].
    pub(crate) fn displace(&mut self, held: &Held) -> usize {
        let mut bytes = 0;
        for name in held.names() {
            if let Some(holders) = self.0.get_mut(&name.address()) {
                holders.placed -= 1;
                if holders.placed == 0 {
                    bytes += Self::bytes_of(name);
                }
            }
        }
        bytes
    }

    /// What an entry would add to all that is kept.
    pub(crate) fn added_by(&self, held: &Held) -> usize {
        self.missing(held, |holders| holders.all)
    }

    /// What an entry would add to all that has a place.
    pub(crate) fn placed_by(&self, held: &Held) -> usize {
        self.missing(held, |holders| holders.placed)
    }

    fn missing(&self, held: &Held, count: impl Fn(&Holders) -> u32) -> usize {
        let names: usize = held
            .names()
            .iter()
            .filter(|name| {
                self.0
                    .get(&name.address())
                    .is_none_or(|all| count(all) == 0)
            })
            .map(Self::bytes_of)
            .sum();
        held.bytes + names
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_name_counts_with_its_first_holder_and_goes_with_its_last() {
        let (shared, own) = (
            JsString::from("a shared name"),
            JsString::from("a name of its own"),
        );
        // The same characters in another string take room of their own.
        let other = JsString::from("a shared name");
        assert_ne!(shared.address(), other.address());
        let [a, b, c] = [
            Held::new(100, vec![&shared, &own, &shared]),
            Held::new(200, vec![&shared]),
            Held::new(300, vec![&other]),
        ];
        let bytes = |name: &JsString| SharedNames::bytes_of(name);
        let mut names = SharedNames::default();

        assert_eq!(names.added_by(&a), a.bytes() + bytes(&shared) + bytes(&own));
        assert_eq!(names.hold(&a), bytes(&shared) + bytes(&own));
        assert_eq!(names.added_by(&b), b.bytes());
        assert_eq!(names.hold(&b), 0);
        assert_eq!(names.hold(&c), bytes(&other));

        // Nothing has a place yet.
        assert_eq!(names.placed_by(&b), b.bytes() + bytes(&shared));
        assert_eq!(names.place(&b), bytes(&shared));
        assert_eq!(names.placed_by(&a), a.bytes() + bytes(&own));
        assert_eq!(names.place(&a), bytes(&own));
        assert_eq!(names.displace(&b), 0);
        assert_eq!(names.displace(&a), bytes(&shared) + bytes(&own));

        assert_eq!(names.let_go(&a), bytes(&own));
        assert_eq!(names.let_go(&b), bytes(&shared));
        assert_eq!(names.let_go(&c), bytes(&other));
        assert!(names.0.is_empty());
    }
}
