//! Objects whose first properties the host makes when they are first asked for.
//!
//! A host has objects with many functions as properties of which script uses few, like the prototype objects of the
//! interfaces of a DOM. Such an object is made with [`object`] and gets the properties that everybody needs. Then
//! [`defer`] takes a [`LateProperties`] and gives it the internal methods [`LATE_METHODS`]. The first of them that
//! runs, but for those of the prototype and of `[[IsExtensible]]`, has the properties made, **before** those the
//! object has, and gives it the ordinary methods back. From then on it is like an object that was made with all of
//! them. No script can see a difference.
//!
//! The object is an ordinary object to everything but `downcast` of `OrdinaryObject`. The inline caches and the
//! other short ways ask for the ordinary methods, so none of them looks at the storage of an object that has not
//! made its properties. Code that goes to the properties without the internal methods has to call
//! `JsObject::complete_properties` before, as for the late `prototype` of a function.

use boa_gc::{Finalize, GcRefCell, Trace};

use super::internal_methods::{
    InternalMethodPropertyContext, InternalObjectMethods, ORDINARY_INTERNAL_METHODS,
    ORDINARY_OBJECT_METHODS, ordinary_define_own_property, ordinary_delete, ordinary_get,
    ordinary_get_own_property, ordinary_has_property, ordinary_own_property_keys,
    ordinary_prevent_extensions, ordinary_set, ordinary_try_get,
};
use super::{JsData, JsObject, JsPrototype};
use crate::property::{PropertyDescriptor, PropertyKey};
use crate::{Context, JsResult, JsValue};

/// Properties that are not made yet.
pub trait LateProperties: Trace {
    /// Adds the properties to `object`, in their order. The object has no other property while this runs. It must
    /// not run script, and it is called once.
    fn make(&self, object: &LateObject<'_>);
}

/// The object that [`LateProperties::make`] adds its properties to.
#[derive(Debug)]
pub struct LateObject<'a> {
    object: &'a JsObject,
}

impl LateObject<'_> {
    /// Adds a property, without a look at whether it may be added. The fields that `property` does not have get
    /// their defaults, as with `[[DefineOwnProperty]]`: an accessor without a setter has `set: undefined`.
    pub fn add<K, P>(&self, key: K, property: P)
    where
        K: Into<PropertyKey>,
        P: Into<PropertyDescriptor>,
    {
        self.object
            .insert_property(key, property.into().complete_property_descriptor());
    }

    /// A property that was added before.
    #[must_use]
    pub fn get(&self, key: &PropertyKey) -> Option<PropertyDescriptor> {
        self.object.borrow().properties().get(key)
    }
}

/// The data of an object that was made with [`object`].
#[derive(Trace, Finalize)]
pub(crate) struct Late {
    pending: GcRefCell<Option<Box<dyn LateProperties>>>,
}

impl JsData for Late {}

/// A new ordinary object with the prototype `prototype`, which [`defer`] can take.
#[must_use]
pub fn object(prototype: JsPrototype) -> JsObject {
    JsObject::from_proto_and_data(
        prototype,
        Late {
            pending: GcRefCell::new(None),
        },
    )
    .upcast()
}

/// Has `properties` made when the properties of `object` are first asked for. They come before those that the object
/// has by then.
///
/// # Panics
///
/// If `object` was not made with [`object`], cannot be extended or was deferred before.
pub fn defer(object: &JsObject, properties: Box<dyn LateProperties>) {
    assert!(object.extensible(), "a late object can get properties");
    {
        let late = object
            .downcast_ref::<Late>()
            .expect("the object was made with `late::object`");
        let mut pending = late.pending.borrow_mut();
        assert!(pending.is_none(), "deferred once");
        *pending = Some(properties);
    }
    object.set_vtable(&LATE_METHODS);
}

/// The methods of an object whose properties are not made yet.
pub(crate) static LATE_METHODS: InternalObjectMethods = InternalObjectMethods {
    __get_own_property__: get_own_property,
    __define_own_property__: define_own_property,
    __has_property__: has_property,
    __get__: get,
    __try_get__: try_get,
    __set__: set,
    __delete__: delete,
    __own_property_keys__: own_property_keys,
    __prevent_extensions__: prevent_extensions,
    ..ORDINARY_INTERNAL_METHODS
};

/// Makes the properties of an object that has the methods [`LATE_METHODS`].
#[cold]
#[inline(never)]
pub(crate) fn make(object: &JsObject) {
    let Some(pending) = object
        .downcast_ref::<Late>()
        .and_then(|late| late.pending.borrow_mut().take())
    else {
        return;
    };
    // First, so that `pending` can add its properties.
    object.set_vtable(&ORDINARY_OBJECT_METHODS);

    // Those that are there go after the new ones.
    let there: Vec<(PropertyKey, PropertyDescriptor)> = {
        let object = object.borrow();
        let properties = object.properties();
        let mut keys: Vec<PropertyKey> = properties
            .index_property_keys()
            .map(PropertyKey::from)
            .collect();
        keys.extend(properties.shape.keys());
        keys.into_iter()
            .map(|key| {
                let property = properties.get(&key).expect("a listed property");
                (key, property)
            })
            .collect()
    };
    for (key, _) in there.iter().rev() {
        object.borrow_mut().remove(key);
    }
    pending.make(&LateObject { object });
    for (key, property) in there {
        object.insert_property(key, property);
    }
}

fn get_own_property(
    object: &JsObject,
    key: &PropertyKey,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<Option<PropertyDescriptor>> {
    make(object);
    ordinary_get_own_property(object, key, context)
}

fn define_own_property(
    object: &JsObject,
    key: &PropertyKey,
    descriptor: PropertyDescriptor,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<bool> {
    make(object);
    ordinary_define_own_property(object, key, descriptor, context)
}

fn has_property(
    object: &JsObject,
    key: &PropertyKey,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<bool> {
    make(object);
    ordinary_has_property(object, key, context)
}

fn get(
    object: &JsObject,
    key: &PropertyKey,
    receiver: JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<JsValue> {
    make(object);
    ordinary_get(object, key, receiver, context)
}

fn try_get(
    object: &JsObject,
    key: &PropertyKey,
    receiver: JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<Option<JsValue>> {
    make(object);
    ordinary_try_get(object, key, receiver, context)
}

fn set(
    object: &JsObject,
    key: PropertyKey,
    value: JsValue,
    receiver: JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<bool> {
    make(object);
    ordinary_set(object, key, value, receiver, context)
}

fn delete(
    object: &JsObject,
    key: &PropertyKey,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<bool> {
    make(object);
    ordinary_delete(object, key, context)
}

fn own_property_keys(object: &JsObject, context: &mut Context) -> JsResult<Vec<PropertyKey>> {
    make(object);
    ordinary_own_property_keys(object, context)
}

fn prevent_extensions(object: &JsObject, context: &mut Context) -> JsResult<bool> {
    make(object);
    ordinary_prevent_extensions(object, context)
}

#[cfg(test)]
mod tests;
