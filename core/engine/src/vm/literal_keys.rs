//! Object literals whose first names are known go straight to the shape with all of them.
//!
//! `{ a: f(), b: 2 }` gave its object one shape after the other, each looked up by the name in the one before. Now the
//! object starts with the shape that has all names, and with `undefined` in each place, and every value is put in its
//! place when it is known. Nothing of the script can see the object before the literal is complete, also if a value
//! throws, waits or yields: only a register holds it.

use std::{cell::Cell, fmt};

use boa_gc::GcRefCell;
use boa_macros::{Finalize, Trace};
use itertools::Itertools;

use crate::{
    JsString,
    object::shape::{
        SharedShape,
        shared_shape::{TransitionKey, WeakSharedShape},
        slot::SlotAttributes,
    },
};

/// The names with which an object literal starts, and the shape that they made the last time.
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) struct LiteralKeys {
    /// All different, and none an index: the property at a place of this list has the same place in the storage.
    names: Box<[JsString]>,

    /// The shape without the properties, and the one with them. Weak, as in an inline cache: the shapes hold the
    /// prototype, and with it a realm.
    known: GcRefCell<Option<(WeakSharedShape, WeakSharedShape)>>,

    /// Whether the literal ran before. Most run once, and need no shape kept.
    #[unsafe_ignore_trace]
    ran: Cell<bool>,
}

impl LiteralKeys {
    /// A literal with more names than this adds the rest one by one.
    pub(crate) const MAX: usize = 128;

    pub(crate) fn new(names: Vec<JsString>) -> Self {
        Self {
            names: names.into_boxed_slice(),
            known: GcRefCell::new(None),
            ran: Cell::new(false),
        }
    }

    /// The same names for the code of another function, which may be in another realm: without the shape.
    pub(crate) fn without_shape(&self) -> Self {
        Self {
            names: self.names.clone(),
            known: GcRefCell::new(None),
            ran: Cell::new(false),
        }
    }

    #[cfg(debug_assertions)]
    pub(crate) fn names(&self) -> &[JsString] {
        &self.names
    }

    pub(crate) fn len(&self) -> usize {
        self.names.len()
    }

    /// The shape of an object that had the shape `start`, without properties, and got all of the names.
    pub(crate) fn shape(&self, start: &SharedShape) -> SharedShape {
        if let Some((from, to)) = &*self.known.borrow()
            && let Some(from) = from.upgrade()
            && from.to_addr_usize() == start.to_addr_usize()
            && let Some(to) = to.upgrade()
        {
            return to;
        }

        let mut shape = start.clone();
        for name in &self.names {
            shape = shape.insert_property_transition(TransitionKey {
                property_key: name.clone().into(),
                attributes: SlotAttributes::OF_A_NEW_PROPERTY,
            });
        }
        if self.ran.replace(true) {
            *self.known.borrow_mut() = Some((start.into(), (&shape).into()));
        }
        shape
    }
}

impl fmt::Display for LiteralKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = self
            .names
            .iter()
            .map(|name| name.display_escaped())
            .format(", ");
        write!(f, "{names}")
    }
}
