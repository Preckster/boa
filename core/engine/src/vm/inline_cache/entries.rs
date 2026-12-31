use arrayvec::ArrayVec;
use boa_macros::{Finalize, Trace};

use super::{CacheEntry, PIC_CAPACITY};

/// Up to [`PIC_CAPACITY`] entries. Most places in the code see one shape only, so there is room for one, and for the
/// others when a second one comes.
#[derive(Clone, Debug, Default, Trace, Finalize)]
pub(crate) struct Entries {
    /// `None` only if there are no others either.
    first: Option<CacheEntry>,
    others: Option<Box<ArrayVec<CacheEntry, { PIC_CAPACITY - 1 }>>>,
}

impl Entries {
    pub(crate) fn iter(&self) -> impl Iterator<Item = &CacheEntry> {
        let others = self.others.iter().flat_map(|others| others.iter());
        self.first.iter().chain(others)
    }

    /// The entry at a place. The places in use have no gaps.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    pub(super) fn at(&self, index: usize) -> Option<&CacheEntry> {
        match index.checked_sub(1) {
            None => self.first.as_ref(),
            Some(index) => self.others.as_ref()?.get(index),
        }
    }

    #[allow(clippy::inline_always)]
    #[inline(always)]
    pub(super) fn at_mut(&mut self, index: usize) -> Option<&mut CacheEntry> {
        match index.checked_sub(1) {
            None => self.first.as_mut(),
            Some(index) => self.others.as_mut()?.get_mut(index),
        }
    }

    pub(super) fn is_full(&self) -> bool {
        self.others.as_ref().is_some_and(|others| others.is_full())
    }

    /// Adds an entry as the last one. `false` if there is no room.
    pub(super) fn push(&mut self, entry: CacheEntry) -> bool {
        if self.first.is_none() {
            self.first = Some(entry);
            return true;
        }
        self.others
            .get_or_insert_default()
            .try_push(entry)
            .is_ok()
    }

    /// Takes out an entry. The last one gets its place.
    pub(super) fn swap_remove(&mut self, index: usize) {
        debug_assert!(self.at(index).is_some(), "there is an entry at this place");
        let Some(last) = self.others.as_mut().and_then(|others| others.pop()) else {
            self.first = None;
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
        if self.first.as_ref().is_some_and(|entry| !keep(entry)) {
            self.first = self.others.as_mut().and_then(|others| others.pop_at(0));
        }
    }

    /// Whether there is room for more than one entry.
    #[cfg(test)]
    pub(super) fn has_room_for_more(&self) -> bool {
        self.others.is_some()
    }
}
