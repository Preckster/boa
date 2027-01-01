use arrayvec::ArrayVec;
use boa_macros::{Finalize, Trace};

use super::{CacheEntry, PIC_CAPACITY};

/// The first entry, or why there is none. That the place is megamorphic is said here, in a value that the tag of
/// an entry has free: a flag of its own would be a word more in the box of every place.
#[derive(Clone, Debug, Default, Trace, Finalize)]
enum First {
    #[default]
    Empty,
    /// Too many shapes: the place is not cached any more.
    Megamorphic,
    Entry(CacheEntry),
}

impl First {
    #[allow(clippy::inline_always)]
    #[inline(always)]
    fn get(&self) -> Option<&CacheEntry> {
        match self {
            Self::Entry(entry) => Some(entry),
            Self::Empty | Self::Megamorphic => None,
        }
    }

    #[allow(clippy::inline_always)]
    #[inline(always)]
    fn get_mut(&mut self) -> Option<&mut CacheEntry> {
        match self {
            Self::Entry(entry) => Some(entry),
            Self::Empty | Self::Megamorphic => None,
        }
    }
}

/// Up to [`PIC_CAPACITY`] entries. Most places in the code see one shape only, so there is room for one, and for the
/// others when a second one comes.
#[derive(Clone, Debug, Default, Trace, Finalize)]
pub(crate) struct Entries {
    /// `Empty` or `Megamorphic` only if there are no others either.
    first: First,
    others: Option<Box<ArrayVec<CacheEntry, { PIC_CAPACITY - 1 }>>>,
}

impl Entries {
    /// No entries, and none will be added.
    pub(super) fn megamorphic() -> Self {
        Self {
            first: First::Megamorphic,
            others: None,
        }
    }

    pub(super) fn is_megamorphic(&self) -> bool {
        matches!(self.first, First::Megamorphic)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &CacheEntry> {
        let others = self.others.iter().flat_map(|others| others.iter());
        self.first.get().into_iter().chain(others)
    }

    /// The entry at a place. The places in use have no gaps.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    pub(super) fn at(&self, index: usize) -> Option<&CacheEntry> {
        match index.checked_sub(1) {
            None => self.first.get(),
            Some(index) => self.others.as_ref()?.get(index),
        }
    }

    #[allow(clippy::inline_always)]
    #[inline(always)]
    pub(super) fn at_mut(&mut self, index: usize) -> Option<&mut CacheEntry> {
        match index.checked_sub(1) {
            None => self.first.get_mut(),
            Some(index) => self.others.as_mut()?.get_mut(index),
        }
    }

    pub(super) fn is_full(&self) -> bool {
        self.others.as_ref().is_some_and(|others| others.is_full())
    }

    /// Adds an entry as the last one. `false` if there is no room.
    pub(super) fn push(&mut self, entry: CacheEntry) -> bool {
        match self.first {
            First::Empty => {
                self.first = First::Entry(entry);
                return true;
            }
            First::Megamorphic => return false,
            First::Entry(_) => {}
        }
        self.others.get_or_insert_default().try_push(entry).is_ok()
    }

    /// Takes out an entry. The last one gets its place.
    pub(super) fn swap_remove(&mut self, index: usize) {
        debug_assert!(self.at(index).is_some(), "there is an entry at this place");
        let Some(last) = self.others.as_mut().and_then(|others| others.pop()) else {
            self.first = First::Empty;
            return;
        };
        // Without one there, it was the last itself.
        if let Some(place) = self.at_mut(index) {
            *place = last;
        }
    }

    /// Keeps only some of the entries, in their order.
    pub(super) fn retain(&mut self, keep: impl Fn(&CacheEntry) -> bool) {
        if let Some(others) = &mut self.others {
            others.retain(|entry| keep(entry));
        }
        if self.first.get().is_some_and(|entry| !keep(entry)) {
            let next = self.others.as_mut().and_then(|others| others.pop_at(0));
            self.first = next.map_or(First::Empty, First::Entry);
        }
    }

    /// Whether there is room for more than one entry.
    #[cfg(test)]
    pub(super) fn has_room_for_more(&self) -> bool {
        self.others.is_some()
    }
}
