use arrayvec::ArrayVec;
use itertools::Itertools;
use std::{cell::Cell, fmt};

use boa_gc::{GcRefCell, WeakGc};
use boa_macros::{Finalize, Trace};

use crate::{
    JsObject, JsString,
    object::{
        ErasedVTableObject, Object,
        internal_methods::{
            InternalObjectMethods, adds_by_shape, finds_names_by_shape, looks_up_by_shape,
        },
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
//
// # A write that adds a property
//
// `Holder::Added` says: an object with the shape of the entry gets the property as its last one, writable,
// enumerable and configurable, and has the shape `next` then. Only shapes that are shared have such an entry: a
// unique shape stays the same when a property is added, so it does not say that the property is missing.
//
// The shape says that the object does not have the property, and which prototype it has. The rest is:
//
// * No object of the chain of prototypes has the property, or the first that has it has a writable value, which the
//   new property hides. A setter would be called, and a property that is not writable refuses the write. None of the
//   objects up to there is a proxy or another one that answers for itself. When the entry is made, each of them gets
//   a shape of its own with a note (`PropertyMap::set_on_cached_chain`). Such a shape is replaced by every change in
//   the table above, also by a new property, and replacing it raises a count (`chains_epoch`). The entry keeps the
//   count. If it is another one now, the chain is looked at again: one change anywhere raises it for all entries.
// * The object can get new properties. That is not in the shape, so it is looked at for each write.
// * The object adds properties in the ordinary way: `adds_by_shape` looks at its methods when the entry is made,
//   and like every entry it is one only for objects with the same methods.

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
    /// None: a write adds the property to the object. No read is answered from such an entry.
    Added {
        /// The shape of the object with the property.
        next: WeakShape,
        /// The count of changes (`chains_epoch`) when the chain of prototypes was last looked at.
        epoch: u64,
    },
    /// An object further up, and the count of changes (`chains_epoch`) when the entry was made.
    Further {
        holder: WeakGc<ErasedVTableObject>,
        epoch: u64,
    },
}

/// What a write to an object does, by the entries of a cache.
pub(crate) enum CachedWrite {
    /// It changes the value at this place of the object's storage.
    Own(usize),
    /// It adds the property, and the object gets this shape.
    Added(Shape),
}

/// Whether a write of the property `key` to an object below this chain of prototypes adds it to that object: the first
/// one of the chain that has it, if any, has it as a writable value, and all up to there say so by their shape. Each
/// of these gets a note then, so that a change of it raises `chains_epoch`.
fn chain_lets_add(first: Option<JsObject>, key: &PropertyKey) -> bool {
    let mut chain = ArrayVec::<JsObject, MAX_DEPTH>::new();
    let mut next = first;
    while let Some(prototype) = next {
        if !looks_up_by_shape(&prototype) {
            return false;
        }
        next = {
            let object = prototype.borrow();
            match object.shape().lookup(key) {
                None => object.shape().prototype(),
                Some(slot)
                    if slot.attributes.contains(SlotAttributes::WRITABLE)
                        && !slot.attributes.is_accessor_descriptor() =>
                {
                    None
                }
                Some(_) => return false,
            }
        };
        if chain.try_push(prototype).is_err() {
            return false;
        }
    }
    for prototype in &chain {
        // Native code may hold one of them while it calls script: then nothing is cached.
        let Ok(mut object) = prototype.try_borrow_mut() else {
            return false;
        };
        object.properties_mut().set_on_cached_chain();
    }
    true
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
            Self::Added { epoch, .. } => f
                .debug_struct("Added")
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
    /// Which object has the property.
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

        // A write that adds a property gives its place to one that does not: a full cache is given up for good.
        if entries.is_full()
            && let Some(place) = entries
                .iter()
                .position(|entry| matches!(entry.holder, Holder::Added { .. }))
        {
            entries.swap_remove(place);
        }

        // Add a new entry if there's space.
        if entries.try_push(entry).is_err() {
            // Polymorphic cache is full, transition to megamorphic.
            self.megamorphic.set(true);
            entries.clear();
        }
    }

    /// Caches that a write of `object.name` added the property, if that is what happened since `before`.
    ///
    /// Nothing that ran in between can make the entry wrong: it is made from what the objects are now.
    pub(crate) fn set_added(&self, object: &JsObject, before: Option<Before>) {
        let Some(before) = before else {
            return;
        };
        if self.megamorphic.get() || !adds_by_shape(object) {
            return;
        }
        let next = object.borrow().shape().clone();
        let key = PropertyKey::from(self.name.clone());
        if !next.is_one_more_than(&before.shape, &key) {
            return;
        }

        let mut entries = self.entries.borrow_mut();
        let methods = object.vtable();
        let address = before.shape.to_addr_usize();
        entries.retain(|entry| {
            entry.shape.upgrade().is_some_and(|shape| {
                // An entry for the same objects is of no use any more, or this write had not come here.
                let same = shape.to_addr_usize() == address
                    && std::ptr::eq(entry.methods, methods)
                    && matches!(entry.holder, Holder::Added { .. });
                !shape.is_retired() && !same
            })
        });
        // A place where many kinds of objects get the property goes on without a new entry.
        if entries.is_full() || !chain_lets_add(before.shape.prototype(), &key) {
            return;
        }
        entries.push(CacheEntry {
            shape: WeakShape::from(&before.shape),
            methods,
            holder: Holder::Added {
                next: WeakShape::from(&next),
                epoch: chains_epoch(),
            },
            slot: Slot::new(),
        });
    }

    /// What a write to `object`, which is the receiver too, does. `None` if the cache does not know it, or if it
    /// calls a setter.
    pub(crate) fn write(&self, object: &JsObject) -> Option<CachedWrite> {
        if self.megamorphic.get() {
            return None;
        }

        #[cfg(test)]
        if SWITCHED_OFF.get() {
            return None;
        }

        let target = object.borrow();
        let address = target.shape().to_addr_usize();
        let methods = object.vtable();
        let mut entries = self.entries.borrow_mut();
        let mut i = 0;
        while i < entries.len() {
            let entry = &mut entries[i];
            let Some(shape) = entry.shape.upgrade() else {
                entries.swap_remove(i);
                continue;
            };
            if shape.to_addr_usize() != address || !std::ptr::eq(entry.methods, methods) {
                i += 1;
                continue;
            }
            match &mut entry.holder {
                Holder::Object if !entry.slot.attributes.is_accessor_descriptor() => {
                    return Some(CachedWrite::Own(entry.slot.index as usize));
                }
                Holder::Object | Holder::Prototype(_) | Holder::Further { .. } => return None,
                Holder::Added { next, epoch } => {
                    if !target.extensible {
                        i += 1;
                        continue;
                    }
                    if let Some(next) = next.upgrade()
                        && (*epoch == chains_epoch()
                            || chain_lets_add(shape.prototype(), &self.name.clone().into()))
                    {
                        *epoch = chains_epoch();
                        return Some(CachedWrite::Added(next));
                    }
                    entries.swap_remove(i);
                }
            }
        }
        None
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
                Holder::Added { .. } => {
                    i += 1;
                    continue;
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
