//! Objects whose internal methods the host writes.
//!
//! Some objects of a host cannot be made of a `Proxy`, which ECMAScript holds to invariants against its target:
//! HTML's `WindowProxy` and `Location` break them on purpose. An object made with the data [`Exotic`] has the
//! internal methods that its [`HostExotic`] writes. Each one that is not written is the ordinary one, on the
//! properties and the prototype that the object itself stores.
//!
//! The functions of this module call the internal methods of any object, so that a host's object can forward to
//! another one.
//!
//! # What the host answers for
//!
//! - The answers must make sense to the engine; nothing checks them against the invariants of ECMAScript.
//! - Private elements (`#x`) are not read or added through the internal methods: script whose class returns the
//!   object from the constructor of a base class can give it some. A host that must not allow that refuses it in
//!   `HostHooks::ensure_can_add_private_element`.
//! - [`JsObject::prototype`] and [`JsObject::set_prototype`] are of the stored prototype; no method here runs.
//!
//! No answer of such an object is kept in an inline cache: every read and write by script runs the method again.

use boa_gc::{Finalize, Trace};

use super::{
    JsData, JsObject, JsPrototype,
    internal_methods::{
        self, InternalMethodPropertyContext, InternalObjectMethods, ORDINARY_INTERNAL_METHODS,
        ordinary_define_own_property, ordinary_delete, ordinary_get, ordinary_get_own_property,
        ordinary_get_prototype_of, ordinary_has_property, ordinary_is_extensible,
        ordinary_own_property_keys, ordinary_prevent_extensions, ordinary_set,
        ordinary_set_prototype_of,
    },
    shape::slot::SlotAttributes,
};
use crate::{
    Context, JsResult, JsValue,
    property::{PropertyDescriptor, PropertyKey},
};

/// The internal methods of a host's object. `object` is the object that was made with [`Exotic<Self>`].
///
/// The realm that is current in a method is that of the code that asks.
///
/// Do not hold a borrow of the object (`downcast_ref`, `downcast_mut`) across a call into the engine: script can
/// run there and reach the same object. What a method changes belongs in a cell of its own in `Self`.
pub trait HostExotic: Trace + Sized + 'static {
    /// `[[GetPrototypeOf]]`
    fn get_prototype_of(object: &JsObject, context: &mut Context) -> JsResult<JsPrototype> {
        ordinary_get_prototype_of(object, context)
    }

    /// `[[SetPrototypeOf]]`
    fn set_prototype_of(
        object: &JsObject,
        prototype: JsPrototype,
        context: &mut Context,
    ) -> JsResult<bool> {
        ordinary_set_prototype_of(object, prototype, context)
    }

    /// The prototype of `object`, if its `[[GetPrototypeOf]]` is what the specification calls the ordinary one, however
    /// it is written: it gives what is stored somewhere, to everybody, and runs no script. `None`, which is what the
    /// one written here says, if it is not.
    ///
    /// `[[SetPrototypeOf]]` of another object follows a chain of prototypes through `object` only with this, and so
    /// finds a circle that goes through it. A host that writes this refuses a circle in its own `set_prototype_of`
    /// too, with [`would_make_a_circle`](self::would_make_a_circle).
    #[must_use]
    fn prototype_if_ordinary(_object: &JsObject) -> Option<JsPrototype> {
        None
    }

    /// `[[IsExtensible]]`
    fn is_extensible(object: &JsObject, context: &mut Context) -> JsResult<bool> {
        ordinary_is_extensible(object, context)
    }

    /// `[[PreventExtensions]]`
    fn prevent_extensions(object: &JsObject, context: &mut Context) -> JsResult<bool> {
        ordinary_prevent_extensions(object, context)
    }

    /// `[[GetOwnProperty]]`
    fn get_own_property(
        object: &JsObject,
        key: &PropertyKey,
        context: &mut Context,
    ) -> JsResult<Option<PropertyDescriptor>> {
        ordinary_get_own_property(
            object,
            key,
            &mut InternalMethodPropertyContext::new(context),
        )
    }

    /// `[[DefineOwnProperty]]`
    fn define_own_property(
        object: &JsObject,
        key: &PropertyKey,
        descriptor: PropertyDescriptor,
        context: &mut Context,
    ) -> JsResult<bool> {
        ordinary_define_own_property(
            object,
            key,
            descriptor,
            &mut InternalMethodPropertyContext::new(context),
        )
    }

    /// `[[HasProperty]]`. The ordinary one asks `get_own_property`, then the prototype.
    fn has_property(object: &JsObject, key: &PropertyKey, context: &mut Context) -> JsResult<bool> {
        ordinary_has_property(
            object,
            key,
            &mut InternalMethodPropertyContext::new(context),
        )
    }

    /// `[[Get]]`. The ordinary one asks `get_own_property`, then the prototype.
    fn get(
        object: &JsObject,
        key: &PropertyKey,
        receiver: JsValue,
        context: &mut Context,
    ) -> JsResult<JsValue> {
        ordinary_get(
            object,
            key,
            receiver,
            &mut InternalMethodPropertyContext::new(context),
        )
    }

    /// `[[HasProperty]]` and `[[Get]]` in one, `None` if there is no such property. The engine asks it for names
    /// and in built-ins that read what may be missing. The one written here asks `has_property`, then `get`.
    fn try_get(
        object: &JsObject,
        key: &PropertyKey,
        receiver: JsValue,
        context: &mut Context,
    ) -> JsResult<Option<JsValue>> {
        if !Self::has_property(object, key, context)? {
            return Ok(None);
        }
        Self::get(object, key, receiver, context).map(Some)
    }

    /// `[[Set]]`. The ordinary one asks `get_own_property`, then the prototype.
    fn set(
        object: &JsObject,
        key: PropertyKey,
        value: JsValue,
        receiver: JsValue,
        context: &mut Context,
    ) -> JsResult<bool> {
        ordinary_set(
            object,
            key,
            value,
            receiver,
            &mut InternalMethodPropertyContext::new(context),
        )
    }

    /// `[[Delete]]`
    fn delete(object: &JsObject, key: &PropertyKey, context: &mut Context) -> JsResult<bool> {
        ordinary_delete(
            object,
            key,
            &mut InternalMethodPropertyContext::new(context),
        )
    }

    /// `[[OwnPropertyKeys]]`
    fn own_property_keys(object: &JsObject, context: &mut Context) -> JsResult<Vec<PropertyKey>> {
        ordinary_own_property_keys(object, context)
    }

    /// Whether `key`, which `own_property_keys` gave, is the name of a property that is not enumerable and that
    /// `get_own_property` would have to make first ([`late_names`](super::late_names)). `Object.keys`, `for`-`in` and
    /// their like leave it out then and do not ask for the property. An object that forwards to another one asks
    /// [`self::is_late_name`] of that one, if who asks may know. It must not run script.
    #[must_use]
    fn is_late_name(_object: &JsObject, _key: &PropertyKey) -> bool {
        false
    }
}

/// The data of an object with the internal methods of `T`. Make the object with [`Exotic::object`], and reach
/// `T` with `object.downcast_ref::<Exotic<T>>()` and [`Exotic::host`].
///
/// Only this module can build one, so that such an object always has a shape of its own. The inline caches find
/// what they keep by the shape, before any internal method runs: with a shape that it shared with an ordinary
/// object, a read or write that the ordinary one had made would be answered without the host.
///
/// ```compile_fail,E0423
/// use boa_engine::object::host::{Exotic, HostExotic};
/// use boa_gc::{Finalize, Trace};
///
/// #[derive(Trace, Finalize)]
/// struct Host;
/// impl HostExotic for Host {}
///
/// let data = Exotic(Host);
/// ```
#[derive(Debug, Trace, Finalize)]
pub struct Exotic<T: HostExotic>(T);

impl<T: HostExotic> Exotic<T> {
    /// A new object with the internal methods of `T` and the stored prototype `prototype`.
    #[must_use]
    pub fn object(prototype: JsPrototype, host: T) -> JsObject {
        // Not one of the constructors that give a shared shape: see above.
        JsObject::from_proto_and_data(prototype, Self(host)).upcast()
    }

    /// The host's data.
    #[must_use]
    pub const fn host(&self) -> &T {
        &self.0
    }
}

impl<T: HostExotic> JsData for Exotic<T> {
    fn internal_methods(&self) -> &'static InternalObjectMethods {
        // None of these may be an ordinary method itself: the engine's short ways look at the storage of an object
        // whose methods are the ordinary ones.
        const {
            &InternalObjectMethods {
                __get_prototype_of__: get_prototype_of_of::<T>,
                __set_prototype_of__: set_prototype_of_of::<T>,
                __is_extensible__: is_extensible_of::<T>,
                __prevent_extensions__: prevent_extensions_of::<T>,
                __get_own_property__: get_own_property_of::<T>,
                __define_own_property__: define_own_property_of::<T>,
                __has_property__: has_property_of::<T>,
                __get__: get_of::<T>,
                __try_get__: try_get_of::<T>,
                __set__: set_of::<T>,
                __delete__: delete_of::<T>,
                __own_property_keys__: own_property_keys_of::<T>,
                __prototype_if_ordinary__: T::prototype_if_ordinary,
                __is_late_name__: Some(T::is_late_name),
                ..ORDINARY_INTERNAL_METHODS
            }
        }
    }
}

/// Runs a method of the host that is given a property: one level of a recursion, and nothing for a cache.
fn uncached<R>(
    context: &mut InternalMethodPropertyContext<'_>,
    method: impl FnOnce(&mut Context) -> JsResult<R>,
) -> JsResult<R> {
    let result = crate::recursion::guard(|| method(context));
    context.slot().attributes |= SlotAttributes::NOT_CACHEABLE;
    result
}

fn get_prototype_of_of<T: HostExotic>(
    object: &JsObject,
    context: &mut Context,
) -> JsResult<JsPrototype> {
    crate::recursion::guard(|| T::get_prototype_of(object, context))
}

fn set_prototype_of_of<T: HostExotic>(
    object: &JsObject,
    prototype: JsPrototype,
    context: &mut Context,
) -> JsResult<bool> {
    crate::recursion::guard(|| T::set_prototype_of(object, prototype, context))
}

fn is_extensible_of<T: HostExotic>(object: &JsObject, context: &mut Context) -> JsResult<bool> {
    crate::recursion::guard(|| T::is_extensible(object, context))
}

fn prevent_extensions_of<T: HostExotic>(
    object: &JsObject,
    context: &mut Context,
) -> JsResult<bool> {
    crate::recursion::guard(|| T::prevent_extensions(object, context))
}

fn get_own_property_of<T: HostExotic>(
    object: &JsObject,
    key: &PropertyKey,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<Option<PropertyDescriptor>> {
    uncached(context, |context| T::get_own_property(object, key, context))
}

fn define_own_property_of<T: HostExotic>(
    object: &JsObject,
    key: &PropertyKey,
    descriptor: PropertyDescriptor,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<bool> {
    uncached(context, |context| {
        T::define_own_property(object, key, descriptor, context)
    })
}

fn has_property_of<T: HostExotic>(
    object: &JsObject,
    key: &PropertyKey,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<bool> {
    uncached(context, |context| T::has_property(object, key, context))
}

fn get_of<T: HostExotic>(
    object: &JsObject,
    key: &PropertyKey,
    receiver: JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<JsValue> {
    uncached(context, |context| T::get(object, key, receiver, context))
}

fn try_get_of<T: HostExotic>(
    object: &JsObject,
    key: &PropertyKey,
    receiver: JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<Option<JsValue>> {
    uncached(context, |context| {
        T::try_get(object, key, receiver, context)
    })
}

fn set_of<T: HostExotic>(
    object: &JsObject,
    key: PropertyKey,
    value: JsValue,
    receiver: JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<bool> {
    uncached(context, |context| {
        T::set(object, key, value, receiver, context)
    })
}

fn delete_of<T: HostExotic>(
    object: &JsObject,
    key: &PropertyKey,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<bool> {
    uncached(context, |context| T::delete(object, key, context))
}

fn own_property_keys_of<T: HostExotic>(
    object: &JsObject,
    context: &mut Context,
) -> JsResult<Vec<PropertyKey>> {
    crate::recursion::guard(|| T::own_property_keys(object, context))
}

/// `object.[[GetPrototypeOf]]()`
pub fn get_prototype_of(object: &JsObject, context: &mut Context) -> JsResult<JsPrototype> {
    object.__get_prototype_of__(context)
}

/// `object.[[SetPrototypeOf]](prototype)`
pub fn set_prototype_of(
    object: &JsObject,
    prototype: JsPrototype,
    context: &mut Context,
) -> JsResult<bool> {
    object.__set_prototype_of__(prototype, context)
}

/// Whether `object` would be on its own chain of prototypes with the prototype `prototype`: the question of
/// `OrdinarySetPrototypeOf` (steps 6 to 8), which refuses it then. As there, the chain ends at an object whose
/// `[[GetPrototypeOf]]` is not the ordinary one (a `Proxy`). No script runs.
#[must_use]
pub fn would_make_a_circle(object: &JsObject, prototype: &JsPrototype) -> bool {
    internal_methods::would_make_a_circle(object, prototype)
}

/// `object.[[IsExtensible]]()`
pub fn is_extensible(object: &JsObject, context: &mut Context) -> JsResult<bool> {
    object.__is_extensible__(context)
}

/// `object.[[PreventExtensions]]()`
pub fn prevent_extensions(object: &JsObject, context: &mut Context) -> JsResult<bool> {
    object.__prevent_extensions__(context)
}

/// `object.[[GetOwnProperty]](key)`
pub fn get_own_property(
    object: &JsObject,
    key: &PropertyKey,
    context: &mut Context,
) -> JsResult<Option<PropertyDescriptor>> {
    object.__get_own_property__(key, &mut InternalMethodPropertyContext::new(context))
}

/// `object.[[DefineOwnProperty]](key, descriptor)`
pub fn define_own_property(
    object: &JsObject,
    key: &PropertyKey,
    descriptor: PropertyDescriptor,
    context: &mut Context,
) -> JsResult<bool> {
    object.__define_own_property__(
        key,
        descriptor,
        &mut InternalMethodPropertyContext::new(context),
    )
}

/// `object.[[HasProperty]](key)`
pub fn has_property(object: &JsObject, key: &PropertyKey, context: &mut Context) -> JsResult<bool> {
    object.__has_property__(key, &mut InternalMethodPropertyContext::new(context))
}

/// `object.[[Get]](key, receiver)`
pub fn get(
    object: &JsObject,
    key: &PropertyKey,
    receiver: JsValue,
    context: &mut Context,
) -> JsResult<JsValue> {
    object.__get__(
        key,
        receiver,
        &mut InternalMethodPropertyContext::new(context),
    )
}

/// `object.[[Set]](key, value, receiver)`
pub fn set(
    object: &JsObject,
    key: PropertyKey,
    value: JsValue,
    receiver: JsValue,
    context: &mut Context,
) -> JsResult<bool> {
    object.__set__(
        key,
        value,
        receiver,
        &mut InternalMethodPropertyContext::new(context),
    )
}

/// `object.[[Delete]](key)`
pub fn delete(object: &JsObject, key: &PropertyKey, context: &mut Context) -> JsResult<bool> {
    object.__delete__(key, &mut InternalMethodPropertyContext::new(context))
}

/// `object.[[OwnPropertyKeys]]()`
pub fn own_property_keys(object: &JsObject, context: &mut Context) -> JsResult<Vec<PropertyKey>> {
    object.__own_property_keys__(context)
}

/// Whether `key` is the name of a property of `object` that is not enumerable and not made yet
/// ([`late_names`](super::late_names)). Nothing is made.
#[must_use]
pub fn is_late_name(object: &JsObject, key: &PropertyKey) -> bool {
    object.is_late_name(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A host that writes nothing: its adapters are the likeliest to compile to the same code as an ordinary method.
    #[derive(Trace, Finalize)]
    struct Nothing;

    impl HostExotic for Nothing {}

    /// A host that writes every method, each as short as it can be.
    #[derive(Trace, Finalize)]
    struct Everything;

    impl HostExotic for Everything {
        fn get_prototype_of(_: &JsObject, _: &mut Context) -> JsResult<JsPrototype> {
            Ok(None)
        }
        fn set_prototype_of(_: &JsObject, _: JsPrototype, _: &mut Context) -> JsResult<bool> {
            Ok(false)
        }
        fn is_extensible(_: &JsObject, _: &mut Context) -> JsResult<bool> {
            Ok(true)
        }
        fn prevent_extensions(_: &JsObject, _: &mut Context) -> JsResult<bool> {
            Ok(false)
        }
        fn get_own_property(
            _: &JsObject,
            _: &PropertyKey,
            _: &mut Context,
        ) -> JsResult<Option<PropertyDescriptor>> {
            Ok(None)
        }
        fn define_own_property(
            _: &JsObject,
            _: &PropertyKey,
            _: PropertyDescriptor,
            _: &mut Context,
        ) -> JsResult<bool> {
            Ok(false)
        }
        fn has_property(_: &JsObject, _: &PropertyKey, _: &mut Context) -> JsResult<bool> {
            Ok(false)
        }
        fn get(_: &JsObject, _: &PropertyKey, _: JsValue, _: &mut Context) -> JsResult<JsValue> {
            Ok(JsValue::undefined())
        }
        fn try_get(
            _: &JsObject,
            _: &PropertyKey,
            _: JsValue,
            _: &mut Context,
        ) -> JsResult<Option<JsValue>> {
            Ok(None)
        }
        fn set(
            _: &JsObject,
            _: PropertyKey,
            _: JsValue,
            _: JsValue,
            _: &mut Context,
        ) -> JsResult<bool> {
            Ok(false)
        }
        fn delete(_: &JsObject, _: &PropertyKey, _: &mut Context) -> JsResult<bool> {
            Ok(false)
        }
        fn own_property_keys(_: &JsObject, _: &mut Context) -> JsResult<Vec<PropertyKey>> {
            Ok(Vec::new())
        }
    }

    /// The engine tells an ordinary object by the addresses of its methods. An optimised build can give two
    /// functions with the same code one address, so this test has to pass in such a build too.
    #[test]
    fn no_property_method_has_the_address_of_an_ordinary_one() {
        macro_rules! address {
            ($methods:ident . $name:ident) => {
                $methods.$name as *const () as usize
            };
        }
        macro_rules! differ {
            ($host:ident, $ordinary:ident, $($name:ident),*) => {
                $(assert_ne!(address!($host.$name), address!($ordinary.$name), stringify!($name));)*
            };
        }
        let ordinary = &ORDINARY_INTERNAL_METHODS;
        for host in [
            Exotic(Nothing).internal_methods(),
            Exotic(Everything).internal_methods(),
        ] {
            differ!(
                host,
                ordinary,
                __get_prototype_of__,
                __set_prototype_of__,
                __is_extensible__,
                __prevent_extensions__,
                __get_own_property__,
                __define_own_property__,
                __has_property__,
                __get__,
                __try_get__,
                __set__,
                __delete__,
                __own_property_keys__
            );
            // Not callable: `is_callable` compares these two addresses with the ordinary ones.
            assert_eq!(address!(host.__call__), address!(ordinary.__call__));
            assert_eq!(
                address!(host.__construct__),
                address!(ordinary.__construct__)
            );
        }
    }
}
