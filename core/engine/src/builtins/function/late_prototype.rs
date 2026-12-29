//! The object that is the `prototype` of an ordinary function is made when it is first asked for.
//!
//! The function holds that object, and the object holds the function as its `constructor`: no reference count of the
//! two ever gets to zero, so only a collection frees them. Most functions are never used with `new`, and nobody reads
//! their `prototype`.
//!
//! A new function has the properties `length` and `name` and the internal methods [`LATE_PROTOTYPE_METHODS`]. The
//! three of them that can show the missing property, or its place among the others, make it first ([`make`]). From
//! then on the function has the methods [`CONSTRUCTOR_METHODS`], which are the ordinary ones, and is like one that was
//! made with its `prototype`. No script can see a difference.
//!
//! The shape of such a function is also that of an arrow function, which has no `prototype` at all. What remembers
//! places by the shape has to look at the methods too, and does: the inline caches keep them in each entry, and
//! `reads_by_shape` and `has_ordinary_properties` are false here.
//!
//! Code that goes to the properties of an object without its internal methods has to call
//! `JsObject::complete_properties` before, if it lists them, adds one or looks for `prototype`.

use super::{OrdinaryFunction, function_call, function_construct};
use crate::{
    Context, JsObject, JsResult,
    builtins::OrdinaryObject,
    object::{
        PROTOTYPE,
        internal_methods::{
            InternalMethodPropertyContext, InternalObjectMethods, ORDINARY_INTERNAL_METHODS,
            ordinary_define_own_property, ordinary_get_own_property, ordinary_own_property_keys,
        },
    },
    property::{PropertyDescriptor, PropertyKey},
};

const CONSTRUCTOR: InternalObjectMethods = InternalObjectMethods {
    __call__: function_call,
    __construct__: function_construct,
    ..ORDINARY_INTERNAL_METHODS
};

/// The methods of a function that has its `prototype`.
pub(crate) static CONSTRUCTOR_METHODS: InternalObjectMethods = CONSTRUCTOR;

/// The methods of a function whose `prototype` is not made yet.
pub(crate) static LATE_PROTOTYPE_METHODS: InternalObjectMethods = InternalObjectMethods {
    __get_own_property__: get_own_property,
    __define_own_property__: define_own_property,
    __own_property_keys__: own_property_keys,
    ..CONSTRUCTOR
};

fn get_own_property(
    function: &JsObject,
    key: &PropertyKey,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<Option<PropertyDescriptor>> {
    if matches!(key, PropertyKey::String(key) if *key == PROTOTYPE) {
        make(function);
    }
    ordinary_get_own_property(function, key, context)
}

fn define_own_property(
    function: &JsObject,
    key: &PropertyKey,
    desc: PropertyDescriptor,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<bool> {
    // A new property comes after `prototype`. One that is there (`name`) keeps its place.
    if !function.borrow().properties().contains_key(key) {
        make(function);
    }
    ordinary_define_own_property(function, key, desc, context)
}

fn own_property_keys(function: &JsObject, context: &mut Context) -> JsResult<Vec<PropertyKey>> {
    make(function);
    ordinary_own_property_keys(function, context)
}

/// Makes the `prototype` of a function that has the methods [`LATE_PROTOTYPE_METHODS`].
#[cold]
#[inline(never)]
pub(crate) fn make(function: &JsObject) {
    // The realm of the function, which need not be the one that runs now.
    let Some(realm) = function
        .downcast_ref::<OrdinaryFunction>()
        .map(|function| function.realm.clone())
    else {
        return;
    };
    let templates = realm.intrinsics().templates();
    let prototype = templates
        .function_prototype()
        .create(OrdinaryObject, vec![function.clone().into()]);

    function.set_vtable(&CONSTRUCTOR_METHODS);
    let mut function = function.borrow_mut();
    let properties = function.properties_mut();
    if properties.shape.to_addr_usize() == templates.function().shape().to_addr_usize() {
        properties.shape = templates.function_with_prototype().shape().clone().into();
        properties.storage.push(prototype.into());
    } else {
        // `name` was deleted, the function has another `[[Prototype]]`, or the like. That it may not get new
        // properties any more does not matter: it had this one all the time.
        properties.insert(
            &PROTOTYPE.into(),
            PropertyDescriptor::builder()
                .value(prototype)
                .writable(true)
                .enumerable(false)
                .configurable(false)
                .build(),
        );
    }
}
