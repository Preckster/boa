//! Objects some of whose properties the host makes one by one, each when its name is first asked for.
//!
//! The global object of a page has a property for each interface of the DOM, and a page names few of them. The host
//! makes the object without them, and [`defer`] gives it internal methods that know a [`LateNames`]. Each method that
//! is given a name first asks whether a property of that name is **waiting**, has it made if so, and goes on in the
//! ordinary way. So a script cannot tell a waiting property from one that is there, but for its place among the names
//! of the object. `late` is for an object whose properties are all made together.
//!
//! # What is remembered by the shape
//!
//! What the shape of such an object names is a property that was made, so an inline cache that has found one is right
//! and costs what it does for any object. That the shape does not name a property says nothing: it may be waiting. The
//! short ways that conclude an absence from the shape (`reads_by_shape`, `looks_up_by_shape`, `adds_by_shape`) compare
//! the internal methods and leave these objects out. An inline cache also keeps where the prototype has a property,
//! which says that the object itself has none of this name. It gets there only after the host was asked for the name,
//! and a name never begins to wait later. The shape is this object's alone, so the entry is never one for
//! another object, where the name still waits.
//!
//! # Listing
//!
//! `[[OwnPropertyKeys]]` lists the waiting names and makes nothing. `Object.keys`, `for`-`in` and their like then ask
//! each name whether it is enumerable. A waiting property never is, so they leave it out
//! without making it (`JsObject::is_late_name`).

use super::JsObject;
use super::internal_methods::{
    InternalMethodPropertyContext, InternalObjectMethods, ORDINARY_INTERNAL_METHODS,
    ORDINARY_OBJECT_METHODS, ordinary_get_from, ordinary_get_own_property,
    ordinary_has_property_above, ordinary_own_property_keys, ordinary_prevent_extensions,
    ordinary_set, ordinary_try_get_from, validate_and_apply_property_descriptor, write_own,
};
use crate::property::{PropertyDescriptor, PropertyKey};
use crate::{Context, JsResult, JsString, JsValue};

/// What a host answers for an object that was given to [`defer`].
///
/// A waiting property is a data property that is writable and configurable and **not enumerable**.
///
/// The realm that is current in a method is that of the code that asks, which need not be the object's.
pub trait LateNames: 'static {
    /// Whether the property `name` of `object` is waiting: the object does not have it, and [`LateNames::make`] was not
    /// called for it.
    ///
    /// Asked for every name that is looked up without an inline cache, so it has to be quick. It must not change the
    /// object. Once it has said no to a name, it says no for ever.
    fn is_waiting(object: &JsObject, name: &JsString) -> bool;

    /// Defines the property `name` of `object`, which is waiting. It can define others with it, and it can define
    /// none, if the host finds that the object is not to have it. The name must stop waiting **before** the property
    /// is defined, as defining it asks again. It must not run script.
    fn make(object: &JsObject, name: &JsString, context: &mut Context);

    /// The names that are waiting, each of which [`LateNames::make`] would define. It must not run script.
    fn waiting(object: &JsObject, context: &mut Context) -> Vec<JsString>;
}

/// Has the properties that `T` knows of made when script first names them.
///
/// # Panics
///
/// If `object` cannot get new properties, or has internal methods that are not the ordinary ones.
pub fn defer<T: LateNames>(object: &JsObject) {
    assert!(object.extensible(), "the names can be defined");
    assert!(
        std::ptr::eq(object.vtable(), &raw const ORDINARY_OBJECT_METHODS),
        "an object with late names is an ordinary one"
    );
    {
        let mut object = object.borrow_mut();
        let own = object.properties().shape.to_own();
        if let Some(own) = own {
            object.properties_mut().shape = own;
        }
    }
    object.set_vtable(methods::<T>());
}

fn methods<T: LateNames>() -> &'static InternalObjectMethods {
    // `[[Delete]]` is the ordinary one: it asks `[[GetOwnProperty]]` first, and so for the name.
    const {
        &InternalObjectMethods {
            __prevent_extensions__: prevent_extensions::<T>,
            __get_own_property__: get_own_property::<T>,
            __define_own_property__: define_own_property::<T>,
            __has_property__: has_property::<T>,
            __get__: get::<T>,
            __try_get__: try_get::<T>,
            __set__: set::<T>,
            __own_property_keys__: own_property_keys::<T>,
            __is_late_name__: Some(is_late_name::<T>),
            ..ORDINARY_INTERNAL_METHODS
        }
    }
}

impl JsObject {
    /// Whether `key` is a property of the object that is not made yet, and so is not enumerable. No script runs.
    #[inline]
    pub(crate) fn is_late_name(&self, key: &PropertyKey) -> bool {
        self.vtable()
            .__is_late_name__
            .is_some_and(|is_late_name| is_late_name(self, key))
    }
}

fn is_late_name<T: LateNames>(object: &JsObject, key: &PropertyKey) -> bool {
    matches!(key, PropertyKey::String(name) if T::is_waiting(object, name))
}

/// Has the property `key` made if it is waiting. What the object stores is the truth about `key` then.
#[inline]
fn ask<T: LateNames>(object: &JsObject, key: &PropertyKey, context: &mut Context) {
    if let PropertyKey::String(name) = key
        && T::is_waiting(object, name)
    {
        make::<T>(object, name, context);
    }
}

#[cold]
#[inline(never)]
fn make<T: LateNames>(object: &JsObject, name: &JsString, context: &mut Context) {
    T::make(object, name, context);
    debug_assert!(!T::is_waiting(object, name), "a name is made once");
}

fn get_own_property<T: LateNames>(
    object: &JsObject,
    key: &PropertyKey,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<Option<PropertyDescriptor>> {
    ask::<T>(object, key, context);
    ordinary_get_own_property(object, key, context)
}

fn define_own_property<T: LateNames>(
    object: &JsObject,
    key: &PropertyKey,
    descriptor: PropertyDescriptor,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<bool> {
    ask::<T>(object, key, context);
    // `ordinary_define_own_property`, which would ask for the name again.
    let current = ordinary_get_own_property(object, key, context)?;
    let extensible = object.extensible();
    Ok(validate_and_apply_property_descriptor(
        Some((object, key)),
        extensible,
        descriptor,
        current,
        context.slot(),
    ))
}

fn has_property<T: LateNames>(
    object: &JsObject,
    key: &PropertyKey,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<bool> {
    ask::<T>(object, key, context);
    let own = object
        .borrow()
        .properties()
        .read_with_slot(key, context.slot())
        .is_some();
    if own {
        return Ok(true);
    }
    ordinary_has_property_above(object, key, context)
}

fn get<T: LateNames>(
    object: &JsObject,
    key: &PropertyKey,
    receiver: JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<JsValue> {
    ask::<T>(object, key, context);
    let own = object
        .borrow()
        .properties()
        .read_with_slot(key, context.slot());
    ordinary_get_from(object, own, key, receiver, context)
}

fn try_get<T: LateNames>(
    object: &JsObject,
    key: &PropertyKey,
    receiver: JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<Option<JsValue>> {
    ask::<T>(object, key, context);
    let own = object
        .borrow()
        .properties()
        .read_with_slot(key, context.slot());
    ordinary_try_get_from(object, own, key, receiver, context)
}

fn set<T: LateNames>(
    object: &JsObject,
    key: PropertyKey,
    value: JsValue,
    receiver: JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<bool> {
    ask::<T>(object, &key, context);
    // The short way of `ordinary_set`, which it takes only for objects with the ordinary methods.
    let is_receiver = receiver.with_object(|receiver| JsObject::equals(object, receiver));
    if is_receiver == Some(true) {
        let found = object.borrow().properties().writable_data_slot(&key);
        if let Some(found) = found {
            write_own(object, found, value, context);
            return Ok(true);
        }
    }
    ordinary_set(object, key, value, receiver, context)
}

/// The waiting names stand after the names of the properties that are there and before the symbols.
fn own_property_keys<T: LateNames>(
    object: &JsObject,
    context: &mut Context,
) -> JsResult<Vec<PropertyKey>> {
    let waiting = T::waiting(object, context);
    let mut keys = ordinary_own_property_keys(object, context)?;
    let place = keys
        .iter()
        .position(|key| matches!(key, PropertyKey::Symbol(_)))
        .unwrap_or(keys.len());
    keys.splice(place..place, waiting.into_iter().map(PropertyKey::String));
    Ok(keys)
}

/// Nothing can be defined afterwards, so all is made first.
fn prevent_extensions<T: LateNames>(object: &JsObject, context: &mut Context) -> JsResult<bool> {
    for name in T::waiting(object, context) {
        // One can have been made with another.
        if T::is_waiting(object, &name) {
            make::<T>(object, &name, context);
        }
    }
    ordinary_prevent_extensions(object, context)
}

#[cfg(test)]
mod tests;
