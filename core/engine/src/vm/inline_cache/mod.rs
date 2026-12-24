use arrayvec::ArrayVec;
use itertools::Itertools;
use std::{cell::Cell, fmt};

use boa_gc::GcRefCell;
use boa_macros::{Finalize, Trace};

use crate::{
    JsObject, JsString,
    object::{
        Object,
        shape::{
            Shape, WeakShape,
            slot::{Slot, SlotAttributes},
        },
    },
    property::PropertyKey,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
thread_local! {
    /// Lets the tests of this thread compare a program with and without the inline caches.
    pub(crate) static SWITCHED_OFF: Cell<bool> = const { Cell::new(false) };
}

pub(crate) const PIC_CAPACITY: usize = 4;

// # When an entry is valid
//
// An entry says where in a storage a property stands, and which attributes it has. It is found
// by the shape of the object at which the lookup starts (the object, the home object's
// prototype for `super`, or the prototype of a primitive). The property is one of that object,
// or one of its direct prototype (`SlotAttributes::PROTOTYPE`). Nothing further up is cached.
//
// * An entry for an own property is valid while the object has the shape of the entry.
// * An entry for a property of the prototype also needs the prototype to still have the shape it
//   had when the entry was made (`CacheEntry::holder`). The shape of the object says which
//   object the prototype is, and that the object has no property of this name; it says nothing
//   about what was done to the prototype since.
//
// So every change that moves a property, changes its attributes, hides it or takes it away has
// to give the object that changed a shape at another address:
//
// | Change                          | Shared shape  | Unique shape                             |
// | ------------------------------- | ------------- | ---------------------------------------- |
// | delete                          | another shape | another shape                            |
// | define with other attributes:   | another shape | another shape, also if the width of the  |
// | data to accessor and back,      |               | property is the same                     |
// | freeze, seal                    |               |                                          |
// | a new prototype                 | another shape | another shape                            |
// | a new property                  | another shape | the same, as no property moves; another  |
// |                                 |               | one if an entry for a property of the    |
// |                                 |               | prototype starts here (the new property  |
// |                                 |               | can hide that one)                       |
//
// An object has a unique shape if it is built in (the global object, `Math`, the prototypes) or
// has very many properties (`Shape::TRANSITION_COUNT_MAX`). A new value of the same property,
// `preventExtensions` and a new prototype of the prototype change nothing that an entry says.
//
// An entry is made after the property was read or written, and a getter or setter may have
// changed either object by then: `InlineCache::set` takes an entry only if the two shapes, as
// they are now, still say what the slot says.

/// A cached shape-to-slot mapping for a polymorphic inline cache.
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) struct CacheEntry {
    /// A weak reference is kept to the shape to avoid the shape preventing deallocation.
    pub(crate) shape: WeakShape,
    /// The shape of the prototype, for a property of the prototype.
    pub(crate) holder: Option<WeakShape>,
    #[unsafe_ignore_trace]
    pub(crate) slot: Slot,
}

/// An inline cache entry for a property access.
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) struct InlineCache {
    /// The property that is accessed.
    pub(crate) name: JsString,

    /// Multiple cached shape-to-slot entries.
    pub(crate) entries: GcRefCell<ArrayVec<CacheEntry, PIC_CAPACITY>>,

    /// Whether this access site has seen too many shapes and should no longer be cached.
    #[unsafe_ignore_trace]
    pub(crate) megamorphic: Cell<bool>,
}

impl fmt::Display for InlineCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "(name:{} entries:", self.name.display_escaped())?;

        if self.megamorphic.get() {
            return write!(f, "(megamorphic))");
        }

        let entries = self.entries.borrow();
        let entries = entries.iter().map(|e| e.shape.to_addr_usize()).format(", ");

        write!(f, "({entries:#x}))")
    }
}

impl InlineCache {
    pub(crate) fn new(name: JsString) -> Self {
        Self {
            name,
            entries: GcRefCell::new(ArrayVec::new()),
            megamorphic: Cell::new(false),
        }
    }

    /// Caches where `object`, at which the lookup started, or its prototype has the property.
    ///
    /// `slot` is what the lookup found. Nothing is cached if the two objects do not say the same
    /// any more: a getter or setter that ran since may have changed them.
    pub(crate) fn set<T: ?Sized>(&self, object: &Object<T>, slot: Slot) {
        if self.megamorphic.get() {
            return;
        }

        let shape = object.shape();
        let key = PropertyKey::from(self.name.clone());
        let found = Slot {
            index: slot.index,
            attributes: slot
                .attributes
                .difference(SlotAttributes::INLINE_CACHE_BITS),
        };
        let holder = if slot.attributes.contains(SlotAttributes::PROTOTYPE) {
            let Some(prototype) = shape.prototype() else {
                return;
            };
            let prototype = prototype.borrow();
            if shape.lookup(&key).is_some() || prototype.shape().lookup(&key) != Some(found) {
                return;
            }
            shape.set_inherited_cached();
            Some(WeakShape::from(prototype.shape()))
        } else {
            if shape.lookup(&key) != Some(found) {
                return;
            }
            None
        };

        let mut entries = self.entries.borrow_mut();

        // A shape that was replaced is never looked up again: its entry does not count towards
        // the shapes that are too many for this site.
        entries.retain(|entry| entry.shape.upgrade().is_some_and(|s| !s.is_retired()));

        // Add a new entry if there's space.
        if entries
            .try_push(CacheEntry {
                shape: shape.into(),
                holder,
                slot,
            })
            .is_err()
        {
            // Polymorphic cache is full, transition to megamorphic.
            self.megamorphic.set(true);
            entries.clear();
        }
    }

    /// Returns the cached slot for an object of this shape, and the prototype if the slot is
    /// one of the prototype's storage.
    ///
    /// Opportunistically cleans up stale weak shape references during lookup.
    pub(crate) fn get(&self, shape: &Shape) -> Option<(Option<JsObject>, Slot)> {
        if self.megamorphic.get() {
            return None;
        }

        #[cfg(test)]
        if SWITCHED_OFF.get() {
            return None;
        }

        let mut entries = self.entries.borrow_mut();
        let mut i = 0;
        let shape_addr = shape.to_addr_usize();

        while i < entries.len() {
            let Some(upgraded) = entries[i].shape.upgrade() else {
                // Opportunistically clean up stale weak shapes.
                entries.swap_remove(i);
                continue;
            };
            if upgraded.to_addr_usize() != shape_addr {
                i += 1;
                continue;
            }

            let slot = entries[i].slot;
            let Some(holder) = &entries[i].holder else {
                return Some((None, slot));
            };
            if let Some(prototype) = shape.prototype()
                && holder.to_addr_usize() == prototype.borrow().shape().to_addr_usize()
            {
                return Some((Some(prototype), slot));
            }
            // The prototype has changed since.
            entries.swap_remove(i);
            break;
        }

        None
    }
}
