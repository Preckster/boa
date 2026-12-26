use arrayvec::ArrayVec;
use itertools::Itertools;
use std::{cell::Cell, fmt};
use thin_vec::ThinVec;

use boa_gc::GcRefCell;
use boa_macros::{Finalize, Trace};

use crate::{
    JsObject, JsString, JsValue,
    object::{
        Object,
        internal_methods::{adds_in_the_ordinary_way, finds_names_by_shape, passes_writes_on},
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

/// How many prototypes above the object an entry can reach: a `div` of the DOM has six.
const MAX_DEPTH: usize = 8;

// # When an entry is valid
//
// An entry says where in a storage a property stands, and which attributes it has. It is found
// by the shape of the object at which the lookup starts (the object, the home object's
// prototype for `super`, or the prototype of a primitive). The property is one of that object,
// or one of its chain of prototypes (`SlotAttributes::PROTOTYPE`), up to `MAX_DEPTH` above it.
//
// * An entry for an own property is valid while the object has the shape of the entry.
// * An entry for a property of the prototype also needs the prototype to still have the shape it
//   had when the entry was made (`CacheEntry::holder`). The shape of the object says which
//   object the prototype is, and that the object has no property of this name; it says nothing
//   about what was done to the prototype since.
// * An entry for a property further up needs every prototype on the way, and the one that has the
//   property, to still have its shape (`Holder::Further`). Each shape on the way says for its
//   object what the shape of the object says in the point before.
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
// An entry can also say that a write adds the property (`Holder::Addition`): the object does not have it,
// and no object of the chain of prototypes, of any length up to `MAX_DEPTH`, has it as an accessor or
// read-only. It is valid while the object has the shape of the
// entry and every prototype its shape, and while all of them write in the ordinary way
// (`adds_in_the_ordinary_way`, `passes_writes_on`), which the shapes do not say. Reads skip it.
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
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) enum Holder {
    /// The object at which the lookup starts.
    Object,
    /// Its prototype.
    Prototype(WeakShape),
    /// An object further up: the shapes of all prototypes from the first one to that object.
    Further(ThinVec<WeakShape>),
    /// The object does not have it: a write adds it there.
    Addition(Box<Addition>),
}

/// What an entry knows about a write that adds its property.
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) struct Addition {
    /// The shape that the object has afterwards.
    next: WeakShape,
    /// The shapes of all prototypes, from the first one to the last.
    chain: ThinVec<WeakShape>,
}

/// The object at the end of `chain`, if all prototypes from the one of `shape` up to it have the shapes
/// of `chain`.
fn walk(shape: &Shape, chain: &[WeakShape]) -> Option<JsObject> {
    let (last, between) = chain.split_last()?;
    let mut object = shape.prototype()?;
    for expected in between {
        let next = {
            let object = object.borrow();
            if object.shape().to_addr_usize() != expected.to_addr_usize() {
                return None;
            }
            object.shape().prototype()?
        };
        object = next;
    }
    let same = object.borrow().shape().to_addr_usize() == last.to_addr_usize();
    same.then_some(object)
}

/// A cached shape-to-slot mapping for a polymorphic inline cache.
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) struct CacheEntry {
    /// A weak reference is kept to the shape to avoid the shape preventing deallocation.
    pub(crate) shape: WeakShape,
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
    /// or setter that ran since may have changed the objects: then nothing is cached.
    pub(crate) fn set<T: ?Sized>(&self, object: &Object<T>, slot: Slot, before: Option<Before>) {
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

        let mut chain = ThinVec::new();
        let mut shapes = Vec::new();
        let mut next = start.prototype();
        let slot = loop {
            let Some(prototype) = next.take() else {
                return;
            };
            if chain.len() == MAX_DEPTH || !finds_names_by_shape(&prototype, &self.name) {
                return;
            }
            let shape = prototype.borrow().shape().clone();
            chain.push(WeakShape::from(&shape));
            if let Some(slot) = shape.lookup(&key) {
                break slot;
            }
            next = shape.prototype();
            shapes.push(shape);
        };
        // The direct prototype is the case of `set`.
        if chain.len() < 2 || (accessors_only && !slot.attributes.is_accessor_descriptor()) {
            return;
        }

        // A new property of any of these can hide the one that was found.
        start.set_inherited_cached();
        for shape in &shapes {
            shape.set_inherited_cached();
        }
        self.add(CacheEntry {
            shape: WeakShape::from(&start),
            holder: Holder::Further(chain),
            slot,
        });
    }

    /// Writes `value` as a new property of `object`, if an entry says that the write does nothing else.
    pub(crate) fn add_property(&self, object: &JsObject, value: &JsValue) -> bool {
        #[cfg(test)]
        if SWITCHED_OFF.get() {
            return false;
        }

        let next = {
            let entries = self.entries.borrow();
            if entries.is_empty() {
                return false;
            }
            let shape = object.borrow().shape().clone();
            let Some(addition) = entries.iter().find_map(|entry| match &entry.holder {
                Holder::Addition(addition)
                    if entry.shape.to_addr_usize() == shape.to_addr_usize() =>
                {
                    Some(addition)
                }
                _ => None,
            }) else {
                return false;
            };
            if !adds_in_the_ordinary_way(object) {
                return false;
            }
            let mut prototype = shape.prototype();
            for expected in &addition.chain {
                let Some(current) = prototype else {
                    return false;
                };
                if !passes_writes_on(&current) {
                    return false;
                }
                let current = current.borrow();
                if current.shape().to_addr_usize() != expected.to_addr_usize() {
                    return false;
                }
                prototype = current.shape().prototype();
            }
            if prototype.is_some() {
                return false;
            }
            let Some(next) = addition.next.upgrade() else {
                return false;
            };
            next
        };
        object
            .borrow_mut()
            .properties_mut()
            .add_data_property_with_shape(next, value.clone());
        true
    }

    /// After a write to `object`, which `before` was taken of: caches it, if all that it did was to add the
    /// property.
    pub(crate) fn set_added(&self, object: &JsObject, before: Option<Before>) {
        let Some(before) = before else {
            return;
        };
        if self.megamorphic.get() || !adds_in_the_ordinary_way(object) {
            return;
        }
        let key = PropertyKey::from(self.name.clone());
        let next = object.borrow().shape().clone();
        if !next.is_addition_to(&before.shape, &key) {
            return;
        }

        let mut chain = ThinVec::new();
        let mut shapes = Vec::new();
        let mut prototype = before.shape.prototype();
        while let Some(current) = prototype {
            if chain.len() == MAX_DEPTH || !passes_writes_on(&current) {
                return;
            }
            let shape = current.borrow().shape().clone();
            // Above a writable data property a write adds one to the object, and above a read-only one it is
            // refused and does not get here. An accessor can do anything, also add the property itself.
            if shape
                .lookup(&key)
                .is_some_and(|slot| slot.attributes.is_accessor_descriptor())
            {
                return;
            }
            chain.push(WeakShape::from(&shape));
            prototype = shape.prototype();
            shapes.push(shape);
        }

        // A new property of any of these would take the write.
        for shape in &shapes {
            shape.set_inherited_cached();
        }
        self.add(CacheEntry {
            shape: WeakShape::from(&before.shape),
            holder: Holder::Addition(Box::new(Addition {
                next: WeakShape::from(&next),
                chain,
            })),
            slot: Slot::new(),
        });
    }

    fn add(&self, entry: CacheEntry) {
        let mut entries = self.entries.borrow_mut();

        // A shape that was replaced is never looked up again: its entry does not count towards
        // the shapes that are too many for this site.
        entries.retain(|entry| entry.shape.upgrade().is_some_and(|s| !s.is_retired()));

        // Add a new entry if there's space. An addition never takes the place of another entry, and does not make
        // the site megamorphic; an entry of another kind takes the place of an addition first.
        if entries.is_full() {
            let addition = |entry: &CacheEntry| matches!(entry.holder, Holder::Addition(_));
            if addition(&entry) {
                return;
            }
            if let Some(place) = entries.iter().position(addition) {
                entries.swap_remove(place);
            }
        }
        if entries.try_push(entry).is_err() {
            // Polymorphic cache is full, transition to megamorphic.
            self.megamorphic.set(true);
            entries.clear();
        }
    }

    /// Returns the cached slot for an object of this shape, and the object of its chain of prototypes
    /// if the slot is one of that object's storage.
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
            let holder = match &entries[i].holder {
                // Only for a write: see `add_property`.
                Holder::Addition(_) => {
                    i += 1;
                    continue;
                }
                Holder::Object => return Some((None, slot)),
                Holder::Prototype(holder) => walk(shape, std::slice::from_ref(holder)),
                Holder::Further(chain) => walk(shape, chain),
            };
            if holder.is_some() {
                return Some((holder, slot));
            }
            // A prototype has changed since.
            entries.swap_remove(i);
            break;
        }

        None
    }
}
