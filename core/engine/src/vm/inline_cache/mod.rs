use arrayvec::ArrayVec;
use itertools::Itertools;
use std::{cell::Cell, fmt};

use boa_gc::{GcRefCell, WeakGc};
use boa_macros::{Finalize, Trace};

use crate::{
    JsObject, JsString,
    object::{
        ErasedVTableObject, Object,
        internal_methods::{InternalObjectMethods, finds_names_by_shape},
        shape::{
            Shape, WeakShape,
            slot::{Slot, SlotAttributes},
            unique_shape::chains_epoch,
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

/// How many prototypes above the object an entry can reach: a `div` of the DOM has six.
const MAX_DEPTH: usize = 8;

// # When an entry is valid
//
// An entry says where in a storage a property stands, and which attributes it has. It is found
// by the shape of the object at which the lookup starts (the object, the home object's
// prototype for `super`, or the prototype of a primitive). The property is one of that object,
// or one of its chain of prototypes (`SlotAttributes::PROTOTYPE`), up to `MAX_DEPTH` above it.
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
// * An entry for a property further up (`Holder::Further`) needs that no object on the way, and
//   not the one that has the property, was changed. A hit does not look at them. Instead, when the
//   entry is made, each of them gets a shape of its own with a note
//   (`PropertyMap::set_on_cached_chain`). Such a shape is replaced by every change in the table
//   below, also by a new property, and replacing it raises a count (`chains_epoch`). The entry
//   keeps the count and is dropped if it is no longer the same. So one change drops the entries of
//   all ways; prototypes are seldom changed once a page runs, and a dropped entry is made again.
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
//
// An entry for a property further up is not made from what the lookup found but from a look at the
// chain after it (`InlineCache::set_further`), so nothing that ran in between can make it wrong. All
// objects of the chain have to look names up by their shape for it (`finds_names_by_shape`): not a
// proxy, an object of the host with methods of its own, a module or the object of a string.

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

/// Which object has the property of an entry. The shapes are the ones that the objects had when the
/// entry was made.
#[derive(Clone, Trace, Finalize)]
pub(crate) enum Holder {
    /// The object at which the lookup starts.
    Object,
    /// Its prototype.
    Prototype(WeakShape),
    /// An object further up, and the count of changes (`chains_epoch`) when the entry was made.
    Further {
        holder: WeakGc<ErasedVTableObject>,
        epoch: u64,
    },
}

// `VTableObject` has no `Debug`, so that nobody prints an object without the guard of `JsObject`.
impl fmt::Debug for Holder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Object => f.write_str("Object"),
            Self::Prototype(shape) => f.debug_tuple("Prototype").field(shape).finish(),
            Self::Further { epoch, .. } => f
                .debug_struct("Further")
                .field("epoch", epoch)
                .finish_non_exhaustive(),
        }
    }
}

/// A cached shape-to-slot mapping for a polymorphic inline cache.
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) struct CacheEntry {
    /// A weak reference is kept to the shape to avoid the shape preventing deallocation.
    pub(crate) shape: WeakShape,
    /// The internal methods of the object: see "When an entry is valid".
    #[unsafe_ignore_trace]
    pub(crate) methods: &'static InternalObjectMethods,
    pub(crate) holder: Holder,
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
        let holder = if slot.attributes.contains(SlotAttributes::PROTOTYPE) {
            let key = PropertyKey::from(self.name.clone());
            if shape.lookup(&key).is_some() {
                return;
            }
            let Some(prototype) = shape.prototype() else {
                return;
            };
            shape.set_inherited_cached();
            Holder::Prototype(WeakShape::from(prototype.borrow().shape()))
        } else {
            Holder::Object
        };
        self.add(CacheEntry {
            shape: shape.into(),
            methods,
            holder,
            slot,
        });
    }

    /// Caches where a prototype further up than the direct one has the property, if that is so. `object` is
    /// where the lookup started. With `accessors_only`, for a write, a data property is not cached: the
    /// write goes to the receiver and not to the prototype.
    pub(crate) fn set_further(&self, object: &JsObject, accessors_only: bool) {
        if self.megamorphic.get() || !finds_names_by_shape(object, &self.name) {
            return;
        }
        let key = PropertyKey::from(self.name.clone());
        let start = object.borrow().shape().clone();
        if start.lookup(&key).is_some() {
            return;
        }

        let mut chain = ArrayVec::<JsObject, MAX_DEPTH>::new();
        let mut next = start.prototype();
        let slot = loop {
            let Some(prototype) = next.take() else {
                return;
            };
            if !finds_names_by_shape(&prototype, &self.name) || chain.is_full() {
                return;
            }
            let found = {
                let object = prototype.borrow();
                let found = object.shape().lookup(&key);
                if found.is_none() {
                    next = object.shape().prototype();
                }
                found
            };
            chain.push(prototype);
            if let Some(slot) = found {
                break slot;
            }
        };
        // The direct prototype is the case of `set`.
        if chain.len() < 2 || (accessors_only && !slot.attributes.is_accessor_descriptor()) {
            return;
        }

        // A new property of the object itself can hide the one that was found.
        start.set_inherited_cached();
        for object in &chain {
            // Native code may hold one of them while it calls script: then nothing is cached.
            let Ok(mut object) = object.try_borrow_mut() else {
                return;
            };
            object.properties_mut().set_on_cached_chain();
        }
        let Some(holder) = chain.pop() else {
            return;
        };
        self.add(CacheEntry {
            shape: WeakShape::from(&start),
            methods: object.vtable(),
            holder: Holder::Further {
                holder: WeakGc::new(holder.inner()),
                epoch: chains_epoch(),
            },
            slot,
        });
    }

    fn add(&self, entry: CacheEntry) {
        let mut entries = self.entries.borrow_mut();

        // A shape that was replaced is never looked up again: its entry does not count towards
        // the shapes that are too many for this site.
        entries.retain(|entry| entry.shape.upgrade().is_some_and(|s| !s.is_retired()));

        // Add a new entry if there's space.
        if entries.try_push(entry).is_err() {
            // Polymorphic cache is full, transition to megamorphic.
            self.megamorphic.set(true);
            entries.clear();
        }
    }

    /// Returns the cached slot for an object of this shape with these internal methods, and the object of
    /// its chain of prototypes if the slot is one of that object's storage.
    ///
    /// Opportunistically cleans up stale weak shape references during lookup.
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

        let mut entries = self.entries.borrow_mut();
        let mut i = 0;
        let shape_addr = shape.to_addr_usize();

        while i < entries.len() {
            let Some(upgraded) = entries[i].shape.upgrade() else {
                // Opportunistically clean up stale weak shapes.
                entries.swap_remove(i);
                continue;
            };
            if upgraded.to_addr_usize() != shape_addr || !std::ptr::eq(entries[i].methods, methods)
            {
                i += 1;
                continue;
            }

            let slot = entries[i].slot;
            match &entries[i].holder {
                Holder::Object => return Some((None, slot)),
                Holder::Prototype(holder) => {
                    if let Some(prototype) = shape.prototype()
                        && holder.to_addr_usize() == prototype.borrow().shape().to_addr_usize()
                    {
                        return Some((Some(prototype), slot));
                    }
                }
                Holder::Further { holder, epoch } => {
                    if *epoch == chains_epoch()
                        && let Some(holder) = holder.upgrade()
                    {
                        return Some((Some(JsObject::from_inner(holder)), slot));
                    }
                }
            }
            // A prototype has changed since.
            entries.swap_remove(i);
            break;
        }

        None
    }
}
