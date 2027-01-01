use arrayvec::ArrayVec;
use itertools::Itertools;
use std::{cell::OnceCell, fmt};

use boa_gc::{GcRefCell, GcRefMut};
use boa_macros::{Finalize, Trace};

use crate::{
    JsObject, JsString,
    object::{
        Object,
        internal_methods::{InternalObjectMethods, adds_by_shape, looks_up_by_shape},
        shape::{
            Shape, WeakShape,
            shared_shape::WeakSharedShape,
            slot::{Slot, SlotAttributes},
            unique_shape::{WeakUniqueShape, chains_epoch},
        },
    },
    property::PropertyKey,
};

mod entries;
#[cfg(test)]
mod tests;

use entries::Entries;

#[cfg(test)]
use std::cell::Cell;

#[cfg(test)]
thread_local! {
    /// Lets the tests of this thread compare a program with and without the inline caches.
    pub(crate) static SWITCHED_OFF: Cell<bool> = const { Cell::new(false) };
}

pub(crate) const PIC_CAPACITY: usize = 4;

/// How many prototypes an object can have above it for a write that adds a property to be cached.
const MAX_DEPTH: usize = 8;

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
//   had when the entry was made (`CacheEntry::holder`, `CacheEntry::holder_word`). The shape of the object says which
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
//
// # A write that adds a property
//
// `Holder::Added` says: an object with the shape of the entry gets the property as its last one, writable,
// enumerable and configurable, and has the shape of the holder then. Only shapes that are shared have such an entry: a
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

/// Which object has the property of an entry. The shapes are the ones that the objects had when the entry was
/// made.
///
/// The two kinds of shape are told apart here and not by a [`WeakShape`] inside, which has a tag of its own: so a
/// holder is two words, not three.
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) enum Holder {
    /// The object at which the lookup starts.
    Object,
    /// Its prototype, which has a shared shape.
    SharedPrototype(WeakSharedShape),
    /// Its prototype, which has a unique shape.
    UniquePrototype(WeakUniqueShape),
    /// None: a write adds the property to the object, which has this shape then. Only shared shapes have such an
    /// entry. No read is answered from it.
    Added(WeakSharedShape),
}

const _: () = assert!(size_of::<Holder>() == 2 * size_of::<usize>());

impl Holder {
    /// The holder that is a prototype with this shape.
    fn prototype(shape: &Shape) -> Self {
        // `WeakShape` can not be taken apart by value, as it has a `Drop`.
        match &WeakShape::from(shape) {
            WeakShape::Shared(shape) => Self::SharedPrototype(shape.clone()),
            WeakShape::Unique(shape) => Self::UniquePrototype(shape.clone()),
        }
    }

    /// Whether this is a prototype whose shape is still there.
    #[allow(clippy::inline_always)]
    #[inline(always)]
    fn prototype_is_there(&self) -> bool {
        match self {
            Self::SharedPrototype(shape) => shape.is_upgradable(),
            Self::UniquePrototype(shape) => shape.is_upgradable(),
            Self::Object | Self::Added(_) => false,
        }
    }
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
    /// Which object has the property.
    pub(crate) holder: Holder,
    /// One word that says more of `holder`, as no kind of holder needs both.
    ///
    /// * A prototype: where its shape is, as `shape_addr`.
    /// * `Added`: the count of changes (`chains_epoch`) when the chain of prototypes was last looked at.
    /// * `Object`: 0.
    pub(crate) holder_word: u64,
    #[unsafe_ignore_trace]
    pub(crate) slot: Slot,
}

// Most of the memory of the inline caches is one box of `Seen` for each place that ran. Allocators round its size
// up to steps of 16 bytes.
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<CacheEntry>() == 64 && size_of::<Seen>() == 80);

/// The inline cache of one place in the code that reads or writes a property by name.
///
/// Every function has one for each such place from the moment it is compiled or copied for another realm, and many
/// places never run. So until the first entry comes this is the name and one word.
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) struct InlineCache {
    /// The property that is accessed.
    pub(crate) name: JsString,

    /// What the place has seen. Made with the first entry.
    seen: OnceCell<Box<Seen>>,
}

const _: () = assert!(size_of::<OnceCell<Box<Seen>>>() == size_of::<usize>());

/// What a place in the code has seen.
#[derive(Clone, Debug, Default, Trace, Finalize)]
struct Seen {
    /// Multiple cached shape-to-slot entries, or that there were too many shapes for this place.
    entries: GcRefCell<Entries>,
}

impl fmt::Display for InlineCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "(name:{} entries:", self.name.display_escaped())?;

        if self.is_megamorphic() {
            return write!(f, "(megamorphic))");
        }

        let entries = self.seen.get().map(|seen| seen.entries.borrow());
        let entries = entries.iter().flat_map(|entries| entries.iter());
        let entries = entries.map(|e| e.shape.to_addr_usize()).format(", ");

        write!(f, "({entries:#x}))")
    }
}

impl InlineCache {
    pub(crate) fn new(name: JsString) -> Self {
        Self {
            name,
            seen: OnceCell::new(),
        }
    }

    /// Whether this place has seen too many shapes and takes no entry any more.
    pub(crate) fn is_megamorphic(&self) -> bool {
        self.seen
            .get()
            .is_some_and(|seen| seen.entries.borrow().is_megamorphic())
    }

    /// The entries, to add one.
    fn entries_mut(&self) -> GcRefMut<'_, Entries> {
        self.seen.get_or_init(Box::default).entries.borrow_mut()
    }

    /// The entries as they are now.
    #[cfg(test)]
    pub(crate) fn entries(&self) -> Vec<CacheEntry> {
        let entries = self.seen.get().map(|seen| seen.entries.borrow());
        entries
            .iter()
            .flat_map(|entries| entries.iter().cloned())
            .collect()
    }

    /// What `set` needs from before a read or write at `object`, at which the lookup starts.
    /// `None` if this cache takes no entry any more.
    pub(crate) fn before<T: ?Sized>(&self, object: &Object<T>) -> Option<Before> {
        if self.is_megamorphic() {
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
        if self.is_megamorphic() {
            return;
        }
        if slot.attributes.is_accessor_descriptor() && !before.unchanged(object, slot) {
            return;
        }

        let shape = object.shape();
        let mut holder_word = 0;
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
            holder_word = prototype.shape().to_addr_usize() as u64;
            Holder::prototype(prototype.shape())
        } else {
            Holder::Object
        };

        let mut entries = self.entries_mut();

        // A shape that was replaced is never looked up again: its entry does not count towards
        // the shapes that are too many for this site.
        entries.retain(|entry| entry.shape.upgrade().is_some_and(|s| !s.is_retired()));

        // A write that adds a property gives its place to one that does not: a full cache is given up for good.
        if entries.is_full() {
            let place = entries
                .iter()
                .position(|entry| matches!(entry.holder, Holder::Added(_)));
            if let Some(place) = place {
                entries.swap_remove(place);
            }
        }

        // Add a new entry if there's space.
        let added = entries.push(CacheEntry {
            shape: shape.into(),
            shape_addr: shape.to_addr_usize(),
            methods,
            holder,
            holder_word,
            slot,
        });
        if !added {
            // Polymorphic cache is full, transition to megamorphic.
            *entries = Entries::megamorphic();
        }
    }

    /// Caches that a write of `object.name` added the property, if that is what happened since `before`.
    ///
    /// Nothing that ran in between can make the entry wrong: it is made from what the objects are now.
    pub(crate) fn set_added(&self, object: &JsObject, before: Option<Before>) {
        let Some(before) = before else {
            return;
        };
        if self.is_megamorphic() || !adds_by_shape(object) {
            return;
        }
        let next = object.borrow().shape().clone();
        let key = PropertyKey::from(self.name.clone());
        if !next.is_one_more_than(&before.shape, &key) {
            return;
        }

        let methods = object.vtable();
        let address = before.shape.to_addr_usize();
        if let Some(seen) = self.seen.get() {
            let mut entries = seen.entries.borrow_mut();
            entries.retain(|entry| {
                entry.shape.upgrade().is_some_and(|shape| {
                    // An entry for the same objects is of no use any more, or this write had not come here.
                    let same = shape.to_addr_usize() == address
                        && std::ptr::eq(entry.methods, methods)
                        && matches!(entry.holder, Holder::Added(_));
                    !shape.is_retired() && !same
                })
            });
            // A place where many kinds of objects get the property goes on without a new entry.
            if entries.is_full() {
                return;
            }
        }
        if !chain_lets_add(before.shape.prototype(), &key) {
            return;
        }
        // It is shared: `is_one_more_than` says so.
        let WeakShape::Shared(next) = &WeakShape::from(&next) else {
            return;
        };
        self.entries_mut().push(CacheEntry {
            shape: WeakShape::from(&before.shape),
            shape_addr: before.shape.to_addr_usize(),
            methods,
            holder: Holder::Added(next.clone()),
            holder_word: chains_epoch(),
            slot: Slot::new(),
        });
    }

    /// What a write to `object`, which is the receiver too, does. `None` if the cache does not know it, or if it
    /// calls a setter.
    pub(crate) fn write(&self, object: &JsObject) -> Option<CachedWrite> {
        let seen = self.seen.get()?;

        #[cfg(test)]
        if SWITCHED_OFF.get() {
            return None;
        }

        let target = object.borrow();
        let address = target.shape().to_addr_usize();
        let methods = object.vtable();
        let mut entries = seen.entries.borrow_mut();
        let mut i = 0;
        while let Some(entry) = entries.at_mut(i) {
            if entry.shape_addr != address || !std::ptr::eq(entry.methods, methods) {
                i += 1;
                continue;
            }
            if !entry.shape.is_upgradable() {
                entries.swap_remove(i);
                continue;
            }
            match &entry.holder {
                Holder::Object if !entry.slot.attributes.is_accessor_descriptor() => {
                    return Some(CachedWrite::Own(entry.slot.index as usize));
                }
                Holder::Object | Holder::SharedPrototype(_) | Holder::UniquePrototype(_) => {
                    return None;
                }
                Holder::Added(next) => {
                    if !target.extensible {
                        i += 1;
                        continue;
                    }
                    if let Some(next) = next.upgrade()
                        && let Some(shape) = entry.shape.upgrade()
                        && (entry.holder_word == chains_epoch()
                            || chain_lets_add(shape.prototype(), &self.name.clone().into()))
                    {
                        entry.holder_word = chains_epoch();
                        return Some(CachedWrite::Added(next.into()));
                    }
                    entries.swap_remove(i);
                }
            }
        }
        None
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
        let seen = self.seen.get()?;

        #[cfg(test)]
        if SWITCHED_OFF.get() {
            return None;
        }

        let shape_addr = shape.to_addr_usize();
        let entries = seen.entries.borrow();
        let mut i = 0;
        while let Some(entry) = entries.at(i) {
            if entry.shape_addr != shape_addr || !std::ptr::eq(entry.methods, methods) {
                i += 1;
                continue;
            }
            // The shape of the entry can be gone and its address be that of `shape` now.
            if !entry.shape.is_upgradable() {
                drop(entries);
                seen.remove(i);
                break;
            }

            let slot = entry.slot;
            match &entry.holder {
                Holder::Object => return Some((None, slot)),
                Holder::SharedPrototype(_) | Holder::UniquePrototype(_) => {
                    if let Some(prototype) = shape.prototype()
                        && entry.holder_word == prototype.borrow().shape().to_addr_usize() as u64
                        && entry.holder.prototype_is_there()
                    {
                        return Some((Some(prototype), slot));
                    }
                }
                Holder::Added(_) => {
                    i += 1;
                    continue;
                }
            }
            // The prototype has changed since.
            drop(entries);
            seen.remove(i);
            break;
        }

        None
    }
}

impl Seen {
    /// Takes out an entry that no longer holds.
    #[cold]
    #[inline(never)]
    fn remove(&self, index: usize) {
        self.entries.borrow_mut().swap_remove(index);
    }
}
