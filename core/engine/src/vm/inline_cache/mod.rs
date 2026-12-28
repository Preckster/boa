use arrayvec::ArrayVec;
use itertools::Itertools;
use std::{cell::Cell, fmt};

use boa_gc::GcRefCell;
use boa_macros::{Finalize, Trace};

use crate::{
    JsObject, JsString,
    object::{
        Object,
        internal_methods::InternalObjectMethods,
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
// The shape does not say of which kind the object is. A proxy, an array, a typed array and an
// ordinary object can all have the same one, and each reads and writes in its own way: a proxy asks
// its handler, a new `length` takes elements from an array, and `Infinity` and `NaN` are never
// properties of a typed array. So an entry also keeps the internal methods of the object that it
// was made for (`CacheEntry::methods`), and is one only for objects with the same methods.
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
// changed either object by then. So the shapes of the two objects are kept from before the call
// (`InlineCache::before`), and `InlineCache::set` takes an entry of an accessor only if both
// objects still have them. A data property runs no script, and a write that adds one changes the
// shape itself, so its entry is always taken. One change keeps the shape: a new property of a
// unique shape that has no note yet. It can only hide the property of the prototype, so `set`
// also looks that the object still has none of this name.

/// The shapes of an object and of its prototype before a property of it is read or written. The
/// shapes themselves are kept, not only their addresses, which a new shape could get.
pub(crate) struct Before {
    shape: Shape,
    prototype: Option<Shape>,
}

impl Before {
    /// Whether the object, and for a property of the prototype also the prototype, have the
    /// same shapes as before.
    fn unchanged<T: ?Sized>(&self, object: &Object<T>, slot: Slot) -> bool {
        if self.shape.to_addr_usize() != object.shape().to_addr_usize() {
            return false;
        }
        !slot.attributes.contains(SlotAttributes::PROTOTYPE)
            || self
                .prototype
                .as_ref()
                .zip(object.shape().prototype())
                .is_some_and(|(before, prototype)| {
                    before.to_addr_usize() == prototype.borrow().shape().to_addr_usize()
                })
    }
}

/// A cached shape-to-slot mapping for a polymorphic inline cache.
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) struct CacheEntry {
    /// A weak reference is kept to the shape to avoid the shape preventing deallocation.
    pub(crate) shape: WeakShape,
    /// Where `shape` is. A look-up compares this and asks only then whether the shape is still there: to get a
    /// reference to it from `shape` counts it up and down again, which is a good part of a hit. The address is
    /// that of `shape` as long as that one is there; a later shape can get it.
    pub(crate) shape_addr: usize,
    /// The internal methods of the object: see "When an entry is valid".
    #[unsafe_ignore_trace]
    pub(crate) methods: &'static InternalObjectMethods,
    /// The shape of the prototype, for a property of the prototype.
    pub(crate) holder: Option<WeakShape>,
    /// Where `holder` is, as `shape_addr`. 0 without a holder.
    pub(crate) holder_addr: usize,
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

    /// What `set` needs from before a read or write at `object`, at which the lookup starts.
    /// `None` if this cache takes no entry any more.
    pub(crate) fn before<T: ?Sized>(&self, object: &Object<T>) -> Option<Before> {
        if self.megamorphic.get() {
            return None;
        }
        let shape = object.shape();
        Some(Before {
            shape: shape.clone(),
            prototype: shape
                .prototype()
                .map(|prototype| prototype.borrow().shape().clone()),
        })
    }

    /// Caches where `object`, at which the lookup started, or its prototype has the property.
    ///
    /// `slot` is what the lookup found, `before` what `before` gave before the lookup. A getter
    /// or setter that ran since may have changed the objects: then nothing is cached. `methods` are
    /// those of `object`.
    pub(crate) fn set<T: ?Sized>(
        &self,
        methods: &'static InternalObjectMethods,
        object: &Object<T>,
        slot: Slot,
        before: Option<Before>,
    ) {
        let Some(before) = before else {
            return;
        };
        // A getter or setter may have come to this site often enough to fill it.
        if self.megamorphic.get() {
            return;
        }
        if slot.attributes.is_accessor_descriptor() && !before.unchanged(object, slot) {
            return;
        }

        let shape = object.shape();
        let mut holder_addr = 0;
        let holder = if slot.attributes.contains(SlotAttributes::PROTOTYPE) {
            let key = PropertyKey::from(self.name.clone());
            if shape.lookup(&key).is_some() {
                return;
            }
            let Some(prototype) = shape.prototype() else {
                return;
            };
            shape.set_inherited_cached();
            let prototype = prototype.borrow();
            holder_addr = prototype.shape().to_addr_usize();
            Some(WeakShape::from(prototype.shape()))
        } else {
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
                shape_addr: shape.to_addr_usize(),
                methods,
                holder,
                holder_addr,
                slot,
            })
            .is_err()
        {
            // Polymorphic cache is full, transition to megamorphic.
            self.megamorphic.set(true);
            entries.clear();
        }
    }

    /// Returns the cached slot for an object of this shape with these internal methods, and the
    /// prototype if the slot is one of the prototype's storage.
    ///
    /// An entry of a shape that is gone is taken out if a new shape has got its address.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    pub(crate) fn get(
        &self,
        methods: &'static InternalObjectMethods,
        shape: &Shape,
    ) -> Option<(Option<JsObject>, Slot)> {
        if self.megamorphic.get() {
            return None;
        }

        #[cfg(test)]
        if SWITCHED_OFF.get() {
            return None;
        }

        let shape_addr = shape.to_addr_usize();
        let entries = self.entries.borrow();
        for (i, entry) in entries.iter().enumerate() {
            if entry.shape_addr != shape_addr || !std::ptr::eq(entry.methods, methods) {
                continue;
            }
            // The shape of the entry can be gone and its address be that of `shape` now.
            if !entry.shape.is_upgradable() {
                drop(entries);
                self.remove(i);
                break;
            }

            let Some(holder) = &entry.holder else {
                return Some((None, entry.slot));
            };
            if let Some(prototype) = shape.prototype()
                && entry.holder_addr == prototype.borrow().shape().to_addr_usize()
                && holder.is_upgradable()
            {
                return Some((Some(prototype), entry.slot));
            }
            // The prototype has changed since.
            drop(entries);
            self.remove(i);
            break;
        }

        None
    }

    /// Takes out an entry that no longer holds.
    #[cold]
    #[inline(never)]
    fn remove(&self, index: usize) {
        self.entries.borrow_mut().swap_remove(index);
    }
}
