//! This module implements the `ForInIterator` object.
//!
//! More information:
//!  - [ECMAScript reference][spec]
//!
//! [spec]: https://tc39.es/ecma262/#sec-for-in-iterator-objects

use crate::{
    Context, JsData, JsResult, JsString, JsValue,
    error::JsNativeError,
    object::{
        JsObject,
        internal_methods::{
            InternalMethodPropertyContext, PrototypeWalk, ordinary_get_own_property,
            ordinary_get_prototype_of, ordinary_own_property_keys,
        },
    },
    property::PropertyKey,
};
use boa_gc::{Finalize, Trace};
use rustc_hash::FxHashSet;

/// The `ForInIterator` object represents an iteration over some specific object.
/// It implements the iterator protocol.
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-for-in-iterator-objects
#[derive(Debug, Clone, Finalize, Trace, JsData)]
pub(crate) struct ForInIterator {
    object: JsValue,
    visited_keys: FxHashSet<JsString>,
    /// The names of `object`; those from `next_key` on are still to come.
    keys: Vec<JsString>,
    next_key: usize,
    object_was_visited: bool,
    /// The names of the first object are not put into `visited_keys` as they are met: they only matter if a
    /// prototype has something to list, and they can be put there then.
    unrecorded: bool,
    /// While `unrecorded`: the places in `keys` whose property was gone at its turn. They hide nothing.
    gone: Vec<usize>,
}

impl ForInIterator {
    fn new(object: JsValue) -> Self {
        // The names of an ordinary object differ from each other.
        let unrecorded = object.as_object().is_some_and(|o| is_ordinary(&o));
        Self {
            object,
            visited_keys: FxHashSet::default(),
            keys: Vec::new(),
            next_key: 0,
            object_was_visited: false,
            unrecorded,
            gone: Vec::new(),
        }
    }

    /// Puts the names of the first object that have been met into `visited_keys`.
    fn record(&mut self) {
        let mut gone = self.gone.iter().copied().peekable();
        for (place, key) in self.keys.iter().enumerate() {
            if gone.next_if_eq(&place).is_none() {
                self.visited_keys.insert(key.clone());
            }
        }
        self.unrecorded = false;
    }

    /// `CreateForInIterator( object )`
    ///
    /// Creates a new iterator over the given object.
    ///
    /// No script ever sees the iterator, so it has no `next` method: the loop calls [`Self::step`].
    ///
    /// More information:
    ///  - [ECMA reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-createforiniterator
    pub(crate) fn create_for_in_iterator(object: JsValue, context: &Context) -> JsObject {
        JsObject::from_proto_and_data_with_shared_shape(
            context.root_shape(),
            context.intrinsics().constructors().iterator().prototype(),
            Self::new(object),
        )
        .upcast()
    }

    /// %ForInIteratorPrototype%.next( )
    ///
    /// Gets the next name in the object: `None` when there is none left.
    ///
    /// More information:
    ///  - [ECMA reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-%foriniteratorprototype%.next
    pub(crate) fn step(iterator: &JsObject, context: &mut Context) -> JsResult<Option<JsValue>> {
        let mut iterator = iterator
            .downcast_mut::<Self>()
            .ok_or_else(|| JsNativeError::typ().with_message("`this` is not a ForInIterator"))?;
        let mut object = iterator.object.to_object(context)?;
        // A proxy can stand in a chain of prototypes, so the chain can be a cycle.
        let mut walk = PrototypeWalk::default();
        loop {
            if !iterator.object_was_visited {
                let keys = object
                    .__own_property_keys__(&mut InternalMethodPropertyContext::new(context))?;
                iterator.keys.clear();
                iterator.keys.reserve(keys.len());
                iterator.next_key = 0;
                for k in keys {
                    match k {
                        PropertyKey::String(ref k) => {
                            iterator.keys.push(k.clone());
                        }
                        PropertyKey::Index(i) => {
                            iterator.keys.push(i.get().into());
                        }
                        PropertyKey::Symbol(_) => {}
                    }
                }
                iterator.object_was_visited = true;
            }
            while let Some(r) = iterator.keys.get(iterator.next_key).cloned() {
                let place = iterator.next_key;
                iterator.next_key += 1;
                if !iterator.unrecorded && iterator.visited_keys.contains(&r) {
                    continue;
                }
                let key = PropertyKey::from(r.clone());
                // A property that is not made yet is not enumerable. It hides one
                // of a prototype all the same.
                if object.is_late_name(&key) {
                    if !iterator.unrecorded {
                        iterator.visited_keys.insert(r);
                    }
                    continue;
                }
                let Some(desc) = object
                    .__get_own_property__(&key, &mut InternalMethodPropertyContext::new(context))?
                else {
                    if iterator.unrecorded {
                        iterator.gone.push(place);
                    }
                    continue;
                };
                if !iterator.unrecorded {
                    iterator.visited_keys.insert(r.clone());
                }
                if desc.expect_enumerable() {
                    return Ok(Some(JsValue::new(r)));
                }
            }
            // The short way: the loop ends here if no prototype has anything to list.
            if iterator.unrecorded {
                if nothing_to_list_above(&object, context)? {
                    return Ok(None);
                }
                iterator.record();
            }
            // `[[GetPrototypeOf]]`, not the object's field: only this asks a proxy.
            match walk.next(&object, context)? {
                Some(o) => {
                    object = o;
                }
                _ => {
                    return Ok(None);
                }
            }
            iterator.object = JsValue::new(object.clone());
            iterator.object_was_visited = false;
        }
    }
}

/// Whether the object answers for its names, its properties and its prototype as ordinary objects do, so that
/// asking runs no code of a script or of the host.
fn is_ordinary(object: &JsObject) -> bool {
    let methods = object.vtable();
    methods.__own_property_keys__ as usize == ordinary_own_property_keys as *const () as usize
        && methods.__get_own_property__ as usize == ordinary_get_own_property as *const () as usize
        && methods.__get_prototype_of__ as usize == ordinary_get_prototype_of as *const () as usize
}

/// Whether all prototypes of the ordinary `object` are ordinary and have no name that a `for`-`in` lists.
///
/// An index on a prototype counts as such a name, also if it is not enumerable: the full way decides.
fn nothing_to_list_above(object: &JsObject, context: &mut Context) -> JsResult<bool> {
    let mut next = object.prototype();
    while let Some(prototype) = next {
        context.check_interrupt()?;
        if !is_ordinary(&prototype) {
            return Ok(false);
        }
        {
            let prototype = prototype.borrow();
            let properties = prototype.properties();
            if properties.index_property_keys().next().is_some()
                || properties.shape.has_enumerable_string_key()
            {
                return Ok(false);
            }
        }
        next = prototype.prototype();
    }
    Ok(true)
}
