//! Remembers where a property stands that was read or written with a computed key: `o[k]`, where `k` is a text.
//!
//! An [inline cache](super::inline_cache) belongs to one place in a script and to one name. `o[k]` has no name of its
//! own, so each use tested whether the text is an index, hashed it and compared it with the key that it found. Scripts
//! that hide their names keep them in an array and read every property that way: `a[names[5]]`.
//!
//! There is one table for a context. An entry is found by two addresses, that of the object's shape and that of the
//! text: the same characters in another text are not found, and are looked up as before.
//!
//! # When an entry is right
//!
//! - **The shape says where its properties stand.** What `inline_cache` says about an entry for an own property
//!   holds here too: every change that moves or takes away a property of an object, or changes its attributes, gives
//!   the object a shape at another address. An entry that says that there is *no* such property is made for shared
//!   shapes only: a unique shape can get a new property and stay where it is.
//! - **An address means the same shape until the collector runs.** The table does not keep the shapes alive, and only
//!   a collection frees one. So the table is empty again after each collection, young or full
//!   ([`boa_gc::control::collections`]). It does keep its texts alive, so the address of a text cannot be used again;
//!   they are short, and few.
//! - **The shape does not say of which kind the object is.** Whoever asks here has made sure that the object finds
//!   its properties by its shape.
//! - No entry is made for a text that is an index, so whoever finds one knows that the text is none.

use std::cell::{Cell, RefCell};

use crate::{
    JsString,
    object::shape::{Shape, slot::SlotAttributes},
    property::PropertyKey,
};

/// How many entries the table has; a power of two.
const ENTRIES: usize = 256;

/// A longer text is not remembered: the table would keep it alive.
const LONGEST: usize = 64;

/// What an object has under a name, as far as its shape says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// A property with a value, at this index of the storage.
    Value { index: u32, writable: bool },
    /// No property of that name.
    Nothing,
    /// A getter or setter. This is never remembered.
    Accessor,
}

#[derive(Debug)]
struct Entry {
    /// The address of the shape; 0 for none.
    shape: usize,
    key: JsString,
    place: Place,
}

/// See the [module](self).
#[derive(Debug, Default)]
pub(crate) struct KeyedCache {
    /// How many collections had run when the table was last empty.
    collections: Cell<usize>,
    /// Empty until the first entry is made.
    entries: RefCell<Vec<Entry>>,
    #[cfg(test)]
    pub(crate) hits: Cell<usize>,
}

impl KeyedCache {
    #[allow(clippy::inline_always)]
    #[inline(always)]
    fn number(shape: usize, key: &JsString) -> usize {
        // Both are addresses of allocations, so the lowest bits say nothing.
        ((shape >> 4) ^ (shape >> 12) ^ (key.address() >> 3)) % ENTRIES
    }

    /// What is remembered of the property `key` of an object with this shape.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    pub(crate) fn find(&self, shape: &Shape, key: &JsString) -> Option<Place> {
        if self.collections.get() != boa_gc::control::collections() {
            return None;
        }
        #[cfg(test)]
        if super::SWITCHED_OFF.get() {
            return None;
        }
        let shape = shape.to_addr_usize();
        let entries = self.entries.borrow();
        let entry = entries.get(Self::number(shape, key))?;
        if entry.shape != shape || entry.key.address() != key.address() {
            return None;
        }
        #[cfg(test)]
        self.hits.set(self.hits.get() + 1);
        Some(entry.place)
    }

    /// Looks up the property `key`, which is not an index, in the shape, and remembers what it finds.
    #[inline(never)]
    pub(crate) fn look_up(&self, shape: &Shape, key: &JsString) -> Place {
        let place = match shape.lookup(&PropertyKey::String(key.clone())) {
            None => Place::Nothing,
            Some(slot) if slot.attributes.is_accessor_descriptor() => Place::Accessor,
            Some(slot) => Place::Value {
                index: slot.index,
                writable: slot.attributes.contains(SlotAttributes::WRITABLE),
            },
        };
        let lasting = match place {
            Place::Value { .. } => true,
            Place::Nothing => shape.is_shared(),
            Place::Accessor => false,
        };
        if lasting && key.len() <= LONGEST {
            self.keep(shape.to_addr_usize(), key, place);
        }
        place
    }

    fn keep(&self, shape: usize, key: &JsString, place: Place) {
        let mut entries = self.entries.borrow_mut();
        let collections = boa_gc::control::collections();
        if self.collections.replace(collections) != collections {
            entries.clear();
        }
        if entries.is_empty() {
            entries.resize_with(ENTRIES, || Entry {
                shape: 0,
                key: JsString::default(),
                place: Place::Nothing,
            });
        }
        entries[Self::number(shape, key)] = Entry {
            shape,
            key: key.clone(),
            place,
        };
    }
}
