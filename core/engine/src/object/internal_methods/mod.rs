//! This module defines the object internal methods.
//!
//! More information:
//!  - [ECMAScript reference][spec]
//!
//! [spec]: https://tc39.es/ecma262/#sec-ordinary-object-internal-methods-and-internal-slots

use std::ops::{Deref, DerefMut};

use super::{
    JsPrototype, PROTOTYPE,
    property_map::PropertyRead,
    shape::slot::{Slot, SlotAttributes},
};
use crate::{
    Context, JsNativeError, JsResult, JsString,
    builtins::{
        function::caller::FUNCTION_PROTOTYPE_METHODS, typed_array::typed_array_length_at_once,
    },
    context::intrinsics::{StandardConstructor, StandardConstructors},
    object::{ErasedObject, JsObject},
    property::{PropertyDescriptor, PropertyKey},
    value::JsValue,
    vm::{Place, source_info::NativeSourceInfo},
};
use boa_string::StaticJsStrings;

pub(crate) mod immutable_prototype;
pub(crate) mod string;

/// A lightweight wrapper around [`Context`] used in [`InternalObjectMethods`].
#[derive(Debug)]
pub(crate) struct InternalMethodPropertyContext<'ctx> {
    context: &'ctx mut Context,
    slot: Slot,
}

impl<'ctx> InternalMethodPropertyContext<'ctx> {
    /// Create a new [`InternalMethodPropertyContext`].
    pub(crate) fn new(context: &'ctx mut Context) -> Self {
        Self {
            context,
            slot: Slot::new(),
        }
    }

    /// Gets the [`Slot`] associated with this [`InternalMethodPropertyContext`].
    #[inline]
    pub(crate) fn slot(&mut self) -> &mut Slot {
        &mut self.slot
    }
}

impl Deref for InternalMethodPropertyContext<'_> {
    type Target = Context;

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.context
    }
}

impl DerefMut for InternalMethodPropertyContext<'_> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.context
    }
}

impl<'context> From<&'context mut Context> for InternalMethodPropertyContext<'context> {
    #[inline]
    fn from(context: &'context mut Context) -> Self {
        Self::new(context)
    }
}

/// A lightweight wrapper around [`Context`] used in internal call methods.
#[derive(Debug)]
pub(crate) struct InternalMethodCallContext<'ctx> {
    context: &'ctx mut Context,
    native_source_info: NativeSourceInfo,
}

impl<'ctx> InternalMethodCallContext<'ctx> {
    /// Create a new [`InternalMethodCallContext`].
    #[inline]
    #[cfg_attr(feature = "native-backtrace", track_caller)]
    pub(crate) fn new(context: &'ctx mut Context) -> Self {
        Self {
            context,
            native_source_info: NativeSourceInfo::caller(),
        }
    }

    /// Create a new [`InternalMethodCallContext`].
    #[inline]
    pub(crate) fn with_native_source_info(
        context: &'ctx mut Context,
        native_source_info: NativeSourceInfo,
    ) -> Self {
        Self {
            context,
            native_source_info,
        }
    }

    #[inline]
    pub(crate) fn context(&mut self) -> &mut Context {
        self.context
    }

    #[inline]
    pub(crate) fn native_source_info(&self) -> NativeSourceInfo {
        self.native_source_info
    }
}

impl Deref for InternalMethodCallContext<'_> {
    type Target = Context;

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.context
    }
}

impl DerefMut for InternalMethodCallContext<'_> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.context
    }
}

impl<'context> From<&'context mut Context> for InternalMethodCallContext<'context> {
    #[inline]
    fn from(context: &'context mut Context) -> Self {
        Self::new(context)
    }
}

impl JsObject {
    /// Internal method `[[GetPrototypeOf]]`
    ///
    /// Return either the prototype of this object or null.
    ///
    /// More information:
    ///  - [ECMAScript reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-ordinary-object-internal-methods-and-internal-slots-getprototypeof
    #[track_caller]
    pub(crate) fn __get_prototype_of__(&self, context: &mut Context) -> JsResult<JsPrototype> {
        (self.vtable().__get_prototype_of__)(self, context)
    }

    /// Internal method `[[SetPrototypeOf]]`
    ///
    /// Set the property of a specified object to another object or `null`.
    ///
    /// More information:
    ///  - [ECMAScript reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-ordinary-object-internal-methods-and-internal-slots-setprototypeof-v
    pub(crate) fn __set_prototype_of__(
        &self,
        val: JsPrototype,
        context: &mut Context,
    ) -> JsResult<bool> {
        (self.vtable().__set_prototype_of__)(self, val, context)
    }

    /// Internal method `[[IsExtensible]]`
    ///
    /// Check if the object is extensible.
    ///
    /// More information:
    ///  - [ECMAScript reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-ordinary-object-internal-methods-and-internal-slots-isextensible
    pub(crate) fn __is_extensible__(&self, context: &mut Context) -> JsResult<bool> {
        (self.vtable().__is_extensible__)(self, context)
    }

    /// Internal method `[[PreventExtensions]]`
    ///
    /// Disable extensibility for this object.
    ///
    /// More information:
    ///  - [ECMAScript reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-ordinary-object-internal-methods-and-internal-slots-preventextensions
    pub(crate) fn __prevent_extensions__(&self, context: &mut Context) -> JsResult<bool> {
        (self.vtable().__prevent_extensions__)(self, context)
    }

    /// Internal method `[[GetOwnProperty]]`
    ///
    /// Get the specified property of this object.
    ///
    /// More information:
    ///  - [ECMAScript reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-ordinary-object-internal-methods-and-internal-slots-getownproperty-p
    pub(crate) fn __get_own_property__(
        &self,
        key: &PropertyKey,
        context: &mut InternalMethodPropertyContext<'_>,
    ) -> JsResult<Option<PropertyDescriptor>> {
        (self.vtable().__get_own_property__)(self, key, context)
    }

    /// Internal method `[[DefineOwnProperty]]`
    ///
    /// Define a new property of this object.
    ///
    /// More information:
    ///  - [ECMAScript reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-ordinary-object-internal-methods-and-internal-slots-defineownproperty-p-desc
    pub(crate) fn __define_own_property__(
        &self,
        key: &PropertyKey,
        desc: PropertyDescriptor,
        context: &mut InternalMethodPropertyContext<'_>,
    ) -> JsResult<bool> {
        (self.vtable().__define_own_property__)(self, key, desc, context)
    }

    /// Internal method `[[hasProperty]]`.
    ///
    /// Check if the object or its prototype has the required property.
    ///
    /// More information:
    ///  - [ECMAScript reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-ordinary-object-internal-methods-and-internal-slots-hasproperty-p
    pub(crate) fn __has_property__(
        &self,
        key: &PropertyKey,
        context: &mut InternalMethodPropertyContext<'_>,
    ) -> JsResult<bool> {
        (self.vtable().__has_property__)(self, key, context)
    }

    /// Internal optimization method.
    ///
    /// This method combines the internal methods `[[hasProperty]]` and `[[Get]]`.
    ///
    /// More information:
    ///  - [ECMAScript reference hasProperty][spec0]
    ///  - [ECMAScript reference get][spec1]
    ///
    /// [spec0]: https://tc39.es/ecma262/#sec-ordinary-object-internal-methods-and-internal-slots-hasproperty-p
    /// [spec1]: https://tc39.es/ecma262/#sec-ordinary-object-internal-methods-and-internal-slots-get-p-receiver
    pub(crate) fn __try_get__(
        &self,
        key: &PropertyKey,
        receiver: JsValue,
        context: &mut InternalMethodPropertyContext<'_>,
    ) -> JsResult<Option<JsValue>> {
        (self.vtable().__try_get__)(self, key, receiver, context)
    }

    /// Internal method `[[Get]]`
    ///
    /// Get the specified property of this object or its prototype.
    ///
    /// More information:
    ///  - [ECMAScript reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-ordinary-object-internal-methods-and-internal-slots-get-p-receiver
    pub(crate) fn __get__(
        &self,
        key: &PropertyKey,
        receiver: JsValue,
        context: &mut InternalMethodPropertyContext<'_>,
    ) -> JsResult<JsValue> {
        (self.vtable().__get__)(self, key, receiver, context)
    }

    /// Internal method `[[Set]]`
    ///
    /// Set the specified property of this object or its prototype to the provided value.
    ///
    /// More information:
    ///  - [ECMAScript reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-ordinary-object-internal-methods-and-internal-slots-set-p-v-receiver
    pub(crate) fn __set__(
        &self,
        key: PropertyKey,
        value: JsValue,
        receiver: JsValue,
        context: &mut InternalMethodPropertyContext<'_>,
    ) -> JsResult<bool> {
        (self.vtable().__set__)(self, key, value, receiver, context)
    }

    /// Internal method `[[Delete]]`
    ///
    /// Delete the specified own property of this object.
    ///
    /// More information:
    ///  - [ECMAScript reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-ordinary-object-internal-methods-and-internal-slots-delete-p
    pub(crate) fn __delete__(
        &self,
        key: &PropertyKey,
        context: &mut InternalMethodPropertyContext<'_>,
    ) -> JsResult<bool> {
        (self.vtable().__delete__)(self, key, context)
    }

    /// Internal method `[[OwnPropertyKeys]]`
    ///
    /// Get all the keys of the properties of this object.
    ///
    /// More information:
    ///  - [ECMAScript reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-ordinary-object-internal-methods-and-internal-slots-ownpropertykeys
    #[track_caller]
    pub(crate) fn __own_property_keys__(
        &self,
        context: &mut Context,
    ) -> JsResult<Vec<PropertyKey>> {
        (self.vtable().__own_property_keys__)(self, context)
    }

    /// Internal method `[[Call]]`
    ///
    /// The caller must ensure that the following values are pushed on the stack.
    ///
    /// Stack: `this, function, arg0, arg1, ..., argN`
    ///
    /// More information:
    ///  - [ECMAScript reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-ecmascript-function-objects-call-thisargument-argumentslist
    #[track_caller]
    pub(crate) fn __call__(&self, argument_count: usize) -> CallValue {
        CallValue::Pending {
            func: self.vtable().__call__,
            object: self.clone(),
            argument_count,
            native_source_info: NativeSourceInfo::caller(),
        }
    }

    /// `self.__call__(argument_count).resolve(context)`, without a second reference to the function object.
    #[inline]
    #[track_caller]
    pub(crate) fn call_and_resolve(
        &self,
        argument_count: usize,
        context: &mut Context,
    ) -> JsResult<bool> {
        let call = self.vtable().__call__;
        let native_source_info = NativeSourceInfo::caller();
        call(
            self,
            argument_count,
            &mut InternalMethodCallContext::with_native_source_info(context, native_source_info),
        )?
        .resolve(context)
    }

    /// Internal method `[[Construct]]`
    ///
    /// The caller must ensure that the following values are pushed on the stack.
    ///
    /// Stack: `function, arg0, arg1, ..., argN, new.target`
    ///
    /// More information:
    ///  - [ECMAScript reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-ecmascript-function-objects-construct-argumentslist-newtarget
    #[track_caller]
    pub(crate) fn __construct__(&self, argument_count: usize) -> CallValue {
        CallValue::Pending {
            func: self.vtable().__construct__,
            object: self.clone(),
            argument_count,
            native_source_info: NativeSourceInfo::caller(),
        }
    }
}

/// Definitions of the internal object methods for ordinary objects.
///
/// If you want to implement an exotic object, create a new `static InternalObjectMethods`
/// overriding the desired internal methods with the definitions of the spec
/// and set all other methods to the default ordinary values, if necessary.
///
/// E.g. `string::STRING_EXOTIC_INTERNAL_METHODS`
///
/// Then, reference this static in the creation phase of an `ObjectData`.
///
/// E.g. `ObjectData::string`
pub(crate) const ORDINARY_INTERNAL_METHODS: InternalObjectMethods = InternalObjectMethods {
    __get_prototype_of__: ordinary_get_prototype_of,
    __set_prototype_of__: ordinary_set_prototype_of,
    __is_extensible__: ordinary_is_extensible,
    __prevent_extensions__: ordinary_prevent_extensions,
    __get_own_property__: ordinary_get_own_property,
    __define_own_property__: ordinary_define_own_property,
    __has_property__: ordinary_has_property,
    __try_get__: ordinary_try_get,
    __get__: ordinary_get,
    __set__: ordinary_set,
    __delete__: ordinary_delete,
    __own_property_keys__: ordinary_own_property_keys,
    __prototype_if_ordinary__: |_| None,
    __is_late_name__: None,
    __call__: non_existent_call,
    __construct__: non_existent_construct,
};

/// The methods of every ordinary object, at one address: the inline caches tell kinds of objects apart by it, and a
/// reference to the constant above can have another address at each place that makes one.
pub(crate) static ORDINARY_OBJECT_METHODS: InternalObjectMethods = ORDINARY_INTERNAL_METHODS;

/// The internal representation of the internal methods of a `JsObject`.
///
/// This struct allows us to dynamically dispatch exotic objects with their
/// exclusive definitions of the internal methods, without having to
/// resort to `dyn Object`.
///
/// For a guide on how to implement exotic internal methods, see `ORDINARY_INTERNAL_METHODS`.
#[derive(Debug, Clone, Copy)]
#[allow(clippy::type_complexity, clippy::struct_field_names)]
pub struct InternalObjectMethods {
    pub(crate) __get_prototype_of__: fn(&JsObject, &mut Context) -> JsResult<JsPrototype>,
    pub(crate) __set_prototype_of__: fn(&JsObject, JsPrototype, &mut Context) -> JsResult<bool>,
    pub(crate) __is_extensible__: fn(&JsObject, &mut Context) -> JsResult<bool>,
    pub(crate) __prevent_extensions__: fn(&JsObject, &mut Context) -> JsResult<bool>,
    pub(crate) __get_own_property__: fn(
        &JsObject,
        &PropertyKey,
        &mut InternalMethodPropertyContext<'_>,
    ) -> JsResult<Option<PropertyDescriptor>>,
    pub(crate) __define_own_property__: fn(
        &JsObject,
        &PropertyKey,
        PropertyDescriptor,
        &mut InternalMethodPropertyContext<'_>,
    ) -> JsResult<bool>,
    pub(crate) __has_property__:
        fn(&JsObject, &PropertyKey, &mut InternalMethodPropertyContext<'_>) -> JsResult<bool>,
    pub(crate) __get__: fn(
        &JsObject,
        &PropertyKey,
        JsValue,
        &mut InternalMethodPropertyContext<'_>,
    ) -> JsResult<JsValue>,
    pub(crate) __try_get__: fn(
        &JsObject,
        &PropertyKey,
        JsValue,
        &mut InternalMethodPropertyContext<'_>,
    ) -> JsResult<Option<JsValue>>,
    pub(crate) __set__: fn(
        &JsObject,
        PropertyKey,
        JsValue,
        JsValue,
        &mut InternalMethodPropertyContext<'_>,
    ) -> JsResult<bool>,
    pub(crate) __delete__:
        fn(&JsObject, &PropertyKey, &mut InternalMethodPropertyContext<'_>) -> JsResult<bool>,
    pub(crate) __own_property_keys__:
        fn(&JsObject, context: &mut Context) -> JsResult<Vec<PropertyKey>>,
    /// The prototype of an object whose `__get_prototype_of__` is not [`ordinary_get_prototype_of`] but does the
    /// same (`HostExotic::prototype_if_ordinary`). `None`: it does something else, or it is that function.
    pub(crate) __prototype_if_ordinary__: fn(&JsObject) -> Option<JsPrototype>,
    /// Whether a name that `__own_property_keys__` gives is one of a property that is not made yet, which is never
    /// enumerable (`late_names`). `None`: the object has no such properties.
    pub(crate) __is_late_name__: Option<fn(&JsObject, &PropertyKey) -> bool>,
    pub(crate) __call__: fn(
        &JsObject,
        argument_count: usize,
        context: &mut InternalMethodCallContext<'_>,
    ) -> JsResult<CallValue>,
    pub(crate) __construct__: fn(
        &JsObject,
        argument_count: usize,
        context: &mut InternalMethodCallContext<'_>,
    ) -> JsResult<CallValue>,
}

/// The return value of an internal method (`[[Call]]` or `[[Construct]]`).
///
/// This is done to avoid recursion.
#[allow(variant_size_differences)]
pub(crate) enum CallValue {
    /// Calling is ready, the frames have been setup.
    ///
    /// Requires calling [`Context::run()`].
    Ready,

    /// Further processing is needed.
    Pending {
        func: fn(
            &JsObject,
            argument_count: usize,
            context: &mut InternalMethodCallContext<'_>,
        ) -> JsResult<CallValue>,
        object: JsObject,
        argument_count: usize,
        native_source_info: NativeSourceInfo,
    },

    /// The value has been computed and is the first element on the stack.
    Complete,
}

impl CallValue {
    /// Resolves the [`CallValue`], and return if the value is complete.
    #[cfg_attr(feature = "native-backtrace", track_caller)]
    pub(crate) fn resolve(mut self, context: &mut Context) -> JsResult<bool> {
        loop {
            match self {
                CallValue::Ready => return Ok(false),
                CallValue::Complete => return Ok(true),
                CallValue::Pending {
                    func,
                    object,
                    argument_count,
                    native_source_info,
                } => {
                    self = func(
                        &object,
                        argument_count,
                        &mut InternalMethodCallContext::with_native_source_info(
                            context,
                            native_source_info,
                        ),
                    )?;
                }
            }
        }
    }
}

/// Abstract operation `OrdinaryGetPrototypeOf`.
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-ordinarygetprototypeof
#[allow(clippy::unnecessary_wraps)]
pub(crate) fn ordinary_get_prototype_of(
    obj: &JsObject,
    _context: &mut Context,
) -> JsResult<JsPrototype> {
    // 1. Return O.[[Prototype]].
    Ok(obj.prototype().clone())
}

/// Abstract operation `OrdinarySetPrototypeOf`.
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-ordinarysetprototypeof
#[allow(clippy::unnecessary_wraps)]
pub(crate) fn ordinary_set_prototype_of(
    obj: &JsObject,
    val: JsPrototype,
    _: &mut Context,
) -> JsResult<bool> {
    // 1. Assert: Either Type(V) is Object or Type(V) is Null.
    // 2. Let current be O.[[Prototype]].
    let current = obj.prototype();

    // 3. If SameValue(V, current) is true, return true.
    if val == current {
        return Ok(true);
    }

    // 4. Let extensible be O.[[Extensible]].
    // 5. If extensible is false, return false.
    if !obj.extensible() {
        return Ok(false);
    }

    // 6. to 8.
    if would_make_a_circle(obj, &val) {
        return Ok(false);
    }

    // 9. Set O.[[Prototype]] to V.
    obj.set_prototype(val);

    // 10. Return true.
    Ok(true)
}

/// Steps 6 to 8 of `OrdinarySetPrototypeOf`: whether `obj` is on the chain of prototypes that begins with `val`, as far
/// as the chain can be followed without running a method that is not the ordinary one.
pub(crate) fn would_make_a_circle(obj: &JsObject, val: &JsPrototype) -> bool {
    // 6. Let p be V.
    let mut p = val.clone();

    // 7. Let done be false.
    // 8. Repeat, while done is false,
    // a. If p is null, set done to true.
    while let Some(proto) = p {
        // b. Else if SameValue(p, O) is true, return false.
        if &proto == obj {
            return true;
        }
        // c. Else,
        let methods = proto.vtable();
        p = if methods.__get_prototype_of__ as usize
            == ordinary_get_prototype_of as *const () as usize
        {
            // ii. Else, set p to p.[[Prototype]].
            proto.prototype()
        } else {
            // i. If p.[[GetPrototypeOf]] is not the ordinary object internal method defined
            // in 10.1.1, set done to true.
            match (methods.__prototype_if_ordinary__)(&proto) {
                Some(prototype) => prototype,
                None => return false,
            }
        };
    }
    false
}

/// How many prototypes one [`PrototypeWalk`] takes from methods that are not the ordinary one.
const MAX_ASKED_PROTOTYPES: usize = 100_000;

/// A loop up a chain of prototypes with `[[GetPrototypeOf]]`.
///
/// A proxy can close a circle of prototypes, or name another prototype each time it is asked, and the loops of the
/// standard then never end. A chain of ordinary objects always ends, so only the other objects are counted.
#[derive(Debug, Default)]
pub(crate) struct PrototypeWalk {
    asked: usize,
}

impl PrototypeWalk {
    /// `object.[[GetPrototypeOf]]()`, or a `RangeError` if the walk is too long.
    pub(crate) fn next(
        &mut self,
        object: &JsObject,
        context: &mut Context,
    ) -> JsResult<JsPrototype> {
        context.check_interrupt()?;
        if object.vtable().__get_prototype_of__ as usize
            == ordinary_get_prototype_of as *const () as usize
        {
            return Ok(object.prototype());
        }
        if self.asked == MAX_ASKED_PROTOTYPES {
            return Err(JsNativeError::range()
                .with_message("the chain of prototypes is a circle or too long")
                .into());
        }
        self.asked += 1;
        object.__get_prototype_of__(context)
    }
}

/// Abstract operation `OrdinaryIsExtensible`.
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-ordinaryisextensible
#[allow(clippy::unnecessary_wraps)]
pub(crate) fn ordinary_is_extensible(obj: &JsObject, _context: &mut Context) -> JsResult<bool> {
    // 1. Return O.[[Extensible]].
    Ok(obj.borrow().extensible)
}

/// Abstract operation `OrdinaryPreventExtensions`.
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-ordinarypreventextensions
#[allow(clippy::unnecessary_wraps)]
pub(crate) fn ordinary_prevent_extensions(
    obj: &JsObject,
    _context: &mut Context,
) -> JsResult<bool> {
    // 1. Set O.[[Extensible]] to false.
    obj.borrow_mut().extensible = false;

    // 2. Return true.
    Ok(true)
}

/// Abstract operation `OrdinaryGetOwnProperty`.
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-ordinarygetownproperty
#[allow(clippy::unnecessary_wraps)]
pub(crate) fn ordinary_get_own_property(
    obj: &JsObject,
    key: &PropertyKey,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<Option<PropertyDescriptor>> {
    // 1. Assert: IsPropertyKey(P) is true.
    // 2. If O does not have an own property with key P, return undefined.
    // 3. Let D be a newly created Property Descriptor with no fields.
    // 4. Let X be O's own property whose key is P.
    // 5. If X is a data property, then
    //      a. Set D.[[Value]] to the value of X's [[Value]] attribute.
    //      b. Set D.[[Writable]] to the value of X's [[Writable]] attribute.
    // 6. Else,
    //      a. Assert: X is an accessor property.
    //      b. Set D.[[Get]] to the value of X's [[Get]] attribute.
    //      c. Set D.[[Set]] to the value of X's [[Set]] attribute.
    // 7. Set D.[[Enumerable]] to the value of X's [[Enumerable]] attribute.
    // 8. Set D.[[Configurable]] to the value of X's [[Configurable]] attribute.
    // 9. Return D.
    Ok(obj.borrow().properties.get_with_slot(key, context.slot()))
}

/// Abstract operation `OrdinaryDefineOwnProperty`.
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-ordinarydefineownproperty
pub(crate) fn ordinary_define_own_property(
    obj: &JsObject,
    key: &PropertyKey,
    desc: PropertyDescriptor,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<bool> {
    // 1. Let current be ? O.[[GetOwnProperty]](P).
    let current = obj.__get_own_property__(key, context)?;

    // 2. Let extensible be ? IsExtensible(O).
    let extensible = obj.__is_extensible__(context)?;

    // 3. Return ValidateAndApplyPropertyDescriptor(O, P, extensible, Desc, current).
    Ok(validate_and_apply_property_descriptor(
        Some((obj, key)),
        extensible,
        desc,
        current,
        context.slot(),
    ))
}

/// Abstract operation `OrdinaryHasProperty`.
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-ordinaryhasproperty
pub(crate) fn ordinary_has_property(
    obj: &JsObject,
    key: &PropertyKey,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<bool> {
    // 1. Assert: IsPropertyKey(P) is true.
    // 2. Let hasOwn be ? O.[[GetOwnProperty]](P).
    // 3. If hasOwn is not undefined, return true.
    if obj.__get_own_property__(key, context)?.is_some() {
        return Ok(true);
    }
    ordinary_has_property_above(obj, key, context)
}

/// `OrdinaryHasProperty` from step 4 on: `obj` itself does not have the property.
#[allow(clippy::inline_always)]
#[inline(always)]
pub(crate) fn ordinary_has_property_above(
    obj: &JsObject,
    key: &PropertyKey,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<bool> {
    // 4. Let parent be ? O.[[GetPrototypeOf]]().
    let mut parent = obj.__get_prototype_of__(context)?;

    // A chain of prototypes can have any length, so this is a loop for as long as the parent's
    // method is this one.
    loop {
        context.slot().set_not_cacheable_if_already_prototype();
        context.slot().attributes |= SlotAttributes::PROTOTYPE;

        // 5. If parent is not null, then
        // 6. Return false.
        let Some(obj) = parent else {
            return Ok(false);
        };

        // a. Return ? parent.[[HasProperty]](P).
        if obj.vtable().__has_property__ as usize != ordinary_has_property as *const () as usize {
            return crate::recursion::guard(|| obj.__has_property__(key, context));
        }
        if obj.__get_own_property__(key, context)?.is_some() {
            return Ok(true);
        }
        parent = obj.__get_prototype_of__(context)?;
    }
}

/// `O.[[GetOwnProperty]](P)` for a read, which needs only the value or the getter of the property.
///
/// OPTIMIZATION: Where the method is the ordinary one, no descriptor is made.
fn read_own_property(
    obj: &JsObject,
    key: &PropertyKey,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<Option<PropertyRead>> {
    if obj.vtable().__get_own_property__ as usize == ordinary_get_own_property as *const () as usize
    {
        return Ok(obj.borrow().properties.read_with_slot(key, context.slot()));
    }
    let desc = obj.__get_own_property__(key, context)?;
    Ok(desc.as_ref().map(PropertyRead::from))
}

/// The usual case of `O.[[Get]](P, O)`: `obj` and the objects of its chain of prototypes that are asked read their
/// properties in the ordinary way, and what is found is no getter. No script runs then. `None` if it is another
/// case; nothing was done.
#[inline]
pub(crate) fn get_at_once(obj: &JsObject, key: &PropertyKey) -> Option<JsValue> {
    // `Err` is the next object to ask.
    let ask = |obj: &JsObject| -> Option<Result<JsValue, JsPrototype>> {
        if !reads_by_shape(obj) {
            return None;
        }
        let object = obj.borrow();
        match object.properties.read_with_slot(key, &mut Slot::new()) {
            Some(PropertyRead::Value(value)) => Some(Ok(value)),
            Some(PropertyRead::Getter(_)) => None,
            None => Some(Err(object.prototype())),
        }
    };

    let mut next = ask(obj)?;
    loop {
        match next {
            Ok(value) => return Some(value),
            Err(None) => return Some(JsValue::undefined()),
            Err(Some(proto)) => next = ask(&proto)?,
        }
    }
}

/// Whether a read asks nothing but the properties of the object and its prototype.
#[allow(clippy::inline_always)]
#[inline(always)]
pub(crate) fn reads_by_shape(obj: &JsObject) -> bool {
    let methods = obj.vtable();
    // `Function.prototype` differs only in what its accessor `caller` gives, and a read by shape
    // leaves accessors to `__get__`.
    (methods.__get__ as usize == ordinary_get as *const () as usize
        || std::ptr::eq(methods, &raw const FUNCTION_PROTOTYPE_METHODS))
        && methods.__get_own_property__ as usize == ordinary_get_own_property as *const () as usize
        && methods.__get_prototype_of__ as usize == ordinary_get_prototype_of as *const () as usize
}

/// [`get_at_once`] for a key that is a text: where the property stands is remembered ([`KeyedCache`]). The `receiver`
/// is another value than `obj` in `super[key]`; only a getter can tell.
#[inline]
pub(crate) fn get_text_at_once(
    obj: &JsObject,
    receiver: &JsValue,
    key: &JsString,
    context: &Context,
) -> Option<JsValue> {
    if !reads_by_shape(obj) {
        // The keys of a typed array that are numbers are texts too, but `length` is none. Its getter runs on the
        // receiver.
        return if *key == StaticJsStrings::LENGTH
            && receiver.with_object(|receiver| JsObject::equals(receiver, obj)) == Some(true)
        {
            typed_array_length_at_once(obj, context)
        } else {
            None
        };
    }
    let cache = &context.vm.keyed_cache;
    // `Err` is the next object to ask.
    let read = |object: &ErasedObject, place| match place {
        Place::Value { index, .. } => Some(Ok(object.properties.storage[index as usize].clone())),
        Place::Nothing => Some(Err(object.prototype())),
        Place::Accessor => None,
    };

    let object = obj.borrow();
    let place = if let Some(place) = cache.find(object.shape(), key) {
        place
    } else if let Some(index) = PropertyKey::index_of_text(key) {
        drop(object);
        return get_at_once(obj, &index);
    } else {
        cache.look_up(object.shape(), key)
    };
    let mut next = read(&object, place)?;
    drop(object);
    loop {
        match next {
            Ok(value) => return Some(value),
            Err(None) => return Some(JsValue::undefined()),
            Err(Some(proto)) => {
                if !reads_by_shape(&proto) {
                    return None;
                }
                let object = proto.borrow();
                let place = cache
                    .find(object.shape(), key)
                    .unwrap_or_else(|| cache.look_up(object.shape(), key));
                next = read(&object, place)?;
            }
        }
    }
}

/// The usual case of `O.[[Set]](P, V, O)`: `obj` itself has the property, it is a writable data property, and all
/// that is left is to change its value. `false` if it is another case; nothing was done.
#[inline]
pub(crate) fn set_at_once(obj: &JsObject, key: &PropertyKey, value: &JsValue) -> bool {
    if obj.vtable().__set__ as usize != ordinary_set as *const () as usize {
        return false;
    }
    if let PropertyKey::Index(index) = key {
        // An element that is stored densely is writable, and writing it does not touch the `length` of an array.
        return (obj.is_array() || has_ordinary_properties(obj))
            && obj
                .borrow_mut()
                .properties
                .set_dense_property(index.get(), value);
    }
    // Not for an array: a new `length` removes elements.
    if !has_ordinary_properties(obj) {
        return false;
    }
    let mut object = obj.borrow_mut();
    let Some(slot) = object.properties.writable_data_slot(key) else {
        return false;
    };
    object.properties.storage[slot.index as usize] = value.clone();
    true
}

/// The usual case of `array[index] = value` for an element that comes right after the dense elements: nothing on the
/// way up the prototypes has that index, so `OrdinarySet` ends in a new data property of the array and a longer
/// `length`. The caller knows that `obj` is an extensible array and the receiver too. `false` if it is another case;
/// nothing was done.
pub(crate) fn append_at_once(
    obj: &JsObject,
    key: &PropertyKey,
    value: &JsValue,
    context: &Context,
) -> bool {
    #[cfg(test)]
    if crate::vm::SWITCHED_OFF.get() {
        return false;
    }
    let PropertyKey::Index(index) = key else {
        return false;
    };
    let mut next = {
        let object = obj.borrow();
        // The cheapest question first: most writes that come here are not appends.
        if !object.properties.appends_at(index.get()) {
            return false;
        }
        // With this shape `length` is the first property and writable, and the prototype is this realm's own.
        let template = context.intrinsics().templates().array().shape();
        if object.shape().to_addr_usize() != template.to_addr_usize() {
            return false;
        }
        object.prototype()
    };
    // `Array.prototype` and `Object.prototype`, unless a script has put more in between. A longer way takes the
    // full write.
    for _ in 0..4 {
        let Some(prototype) = next else {
            let appended = obj
                .borrow_mut()
                .properties
                .append_element(index.get(), value);
            #[cfg(test)]
            if appended {
                crate::vm::APPENDS_AT_ONCE.set(crate::vm::APPENDS_AT_ONCE.get() + 1);
            }
            return appended;
        };
        // A proxy, a typed array and their like answer a write in their own way.
        let methods = prototype.vtable();
        if methods.__set__ as usize != ordinary_set as *const () as usize
            || methods.__get_own_property__ as usize
                != ordinary_get_own_property as *const () as usize
            || methods.__get_prototype_of__ as usize
                != ordinary_get_prototype_of as *const () as usize
        {
            return false;
        }
        let object = prototype.borrow();
        if object.properties.contains_key(key) {
            return false;
        }
        next = object.prototype();
    }
    false
}

/// [`set_at_once`] for a key that is a text: where the property stands is remembered ([`KeyedCache`]).
#[inline]
pub(crate) fn set_text_at_once(
    obj: &JsObject,
    key: &JsString,
    value: &JsValue,
    context: &Context,
) -> bool {
    if obj.vtable().__set__ as usize != ordinary_set as *const () as usize {
        return false;
    }
    // Not for an array: a new `length` removes elements.
    if !has_ordinary_properties(obj) {
        return PropertyKey::index_of_text(key)
            .is_some_and(|index| set_at_once(obj, &index, value));
    }
    let cache = &context.vm.keyed_cache;
    let mut object = obj.borrow_mut();
    let place = if let Some(place) = cache.find(object.shape(), key) {
        place
    } else if let Some(index) = PropertyKey::index_of_text(key) {
        drop(object);
        return set_at_once(obj, &index, value);
    } else {
        cache.look_up(object.shape(), key)
    };
    let Place::Value {
        index,
        writable: true,
    } = place
    else {
        return false;
    };
    object.properties.storage[index as usize] = value.clone();
    true
}

/// Abstract operation `OrdinaryGet`.
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-ordinaryget
pub(crate) fn ordinary_get(
    obj: &JsObject,
    key: &PropertyKey,
    receiver: JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<JsValue> {
    // 1. Assert: IsPropertyKey(P) is true.
    // 2. Let desc be ? O.[[GetOwnProperty]](P).
    let desc = read_own_property(obj, key, context)?;
    ordinary_get_from(obj, desc, key, receiver, context)
}

/// `OrdinaryGet` from step 3 on: `desc` is what `obj` itself has.
#[allow(clippy::inline_always)]
#[inline(always)]
pub(crate) fn ordinary_get_from(
    obj: &JsObject,
    mut desc: Option<PropertyRead>,
    key: &PropertyKey,
    receiver: JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<JsValue> {
    // 3. If desc is undefined, then
    if desc.is_none() {
        // a. Let parent be ? O.[[GetPrototypeOf]]().
        let mut parent = obj.__get_prototype_of__(context)?;

        // A chain of prototypes can have any length, so this is a loop for as long as the parent's
        // method is this one.
        while desc.is_none() {
            // b. If parent is null, return undefined.
            let Some(obj) = parent.take() else {
                return Ok(JsValue::undefined());
            };
            context.slot().set_not_cacheable_if_already_prototype();
            context.slot().attributes |= SlotAttributes::PROTOTYPE;

            // c. Return ? parent.[[Get]](P, Receiver).
            if obj.vtable().__get__ as usize != ordinary_get as *const () as usize {
                return crate::recursion::guard(|| obj.__get__(key, receiver, context));
            }
            desc = read_own_property(&obj, key, context)?;
            if desc.is_none() {
                parent = obj.__get_prototype_of__(context)?;
            }
        }
    }

    match desc {
        // 4. If IsDataDescriptor(desc) is true, return desc.[[Value]].
        // 7. If getter is undefined, return undefined.
        Some(PropertyRead::Value(value)) => Ok(value),
        // 5. Assert: IsAccessorDescriptor(desc) is true.
        // 6. Let getter be desc.[[Get]].
        Some(PropertyRead::Getter(get)) => {
            // 8. Return ? Call(getter, Receiver).
            get.call(&context.accessor_receiver(&get, receiver), &[], context)
        }
        // The loop ends only with a property.
        None => Ok(JsValue::undefined()),
    }
}

/// Abstract optimization operation.
///
/// This operation combines the abstract operations `OrdinaryHasProperty` and `OrdinaryGet`.
///
/// More information:
///  - [ECMAScript reference OrdinaryHasProperty][spec0]
///  - [ECMAScript reference OrdinaryGet][spec1]
///
/// [spec0]: https://tc39.es/ecma262/#sec-ordinaryhasproperty
/// [spec1]: https://tc39.es/ecma262/#sec-ordinaryget
pub(crate) fn ordinary_try_get(
    obj: &JsObject,
    key: &PropertyKey,
    receiver: JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<Option<JsValue>> {
    // 1. Assert: IsPropertyKey(P) is true.
    // 2. Let desc be ? O.[[GetOwnProperty]](P).
    let desc = read_own_property(obj, key, context)?;
    ordinary_try_get_from(obj, desc, key, receiver, context)
}

/// [`ordinary_try_get`] from step 3 on: `desc` is what `obj` itself has.
#[allow(clippy::inline_always)]
#[inline(always)]
pub(crate) fn ordinary_try_get_from(
    obj: &JsObject,
    mut desc: Option<PropertyRead>,
    key: &PropertyKey,
    receiver: JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<Option<JsValue>> {
    // 3. If desc is undefined, then
    if desc.is_none() {
        // a. Let parent be ? O.[[GetPrototypeOf]]().
        let mut parent = obj.__get_prototype_of__(context)?;

        // A chain of prototypes can have any length, so this is a loop for as long as the parent's
        // method is this one.
        while desc.is_none() {
            // b. If parent is null, return undefined.
            let Some(obj) = parent.take() else {
                return Ok(None);
            };
            context.slot().set_not_cacheable_if_already_prototype();
            context.slot().attributes |= SlotAttributes::PROTOTYPE;

            // c. Return ? parent.[[Get]](P, Receiver).
            if obj.vtable().__try_get__ as usize != ordinary_try_get as *const () as usize {
                return crate::recursion::guard(|| obj.__try_get__(key, receiver, context));
            }
            desc = read_own_property(&obj, key, context)?;
            if desc.is_none() {
                parent = obj.__get_prototype_of__(context)?;
            }
        }
    }

    match desc {
        // 4. If IsDataDescriptor(desc) is true, return desc.[[Value]].
        // 7. If getter is undefined, return undefined.
        Some(PropertyRead::Value(value)) => Ok(Some(value)),
        // 5. Assert: IsAccessorDescriptor(desc) is true.
        // 6. Let getter be desc.[[Get]].
        Some(PropertyRead::Getter(get)) => {
            // 8. Return ? Call(getter, Receiver).
            let receiver = context.accessor_receiver(&get, receiver);
            get.call(&receiver, &[], context).map(Some)
        }
        // The loop ends only with a property.
        None => Ok(None),
    }
}

/// Whether `[[GetOwnProperty]]` and `[[DefineOwnProperty]]` of the object are the ordinary ones. Not so for
/// an array (its `length`), a string, a typed array, a mapped `arguments` object, a module and a proxy.
fn has_ordinary_properties(obj: &JsObject) -> bool {
    let methods = obj.vtable();
    methods.__get_own_property__ as usize == ordinary_get_own_property as *const () as usize
        && methods.__define_own_property__ as usize
            == ordinary_define_own_property as *const () as usize
}

/// Whether `[[DefineOwnProperty]]` of `obj` has nothing to refuse for `key` and runs no script: the object can get
/// new properties, does not have this one, and defines its properties in the ordinary way or as an array does.
fn is_new_and_allowed(obj: &JsObject, key: &PropertyKey) -> bool {
    if !(has_ordinary_properties(obj) || obj.is_array())
        || obj.vtable().__is_extensible__ as usize != ordinary_is_extensible as *const () as usize
    {
        return false;
    }
    let object = obj.borrow();
    object.extensible && !object.properties.contains_key(key)
}

/// Adds a writable, enumerable and configurable property that `obj` does not have. Nothing is done and the result
/// is `false` if the `length` of an array would have to grow and is not writable.
fn add_at_once(obj: &JsObject, key: &PropertyKey, value: &JsValue) -> bool {
    let mut object = obj.borrow_mut();
    if obj.is_array() {
        return object.properties.add_to_array(key, value);
    }
    object.properties.add_data_property(key, value);
    true
}

/// The usual case of `CreateDataProperty`: the property is new and nothing can refuse it. Otherwise nothing is
/// done, the result is `false`, and `[[DefineOwnProperty]]` decides.
pub(crate) fn create_at_once(obj: &JsObject, key: &PropertyKey, value: &JsValue) -> bool {
    is_new_and_allowed(obj, key) && add_at_once(obj, key, value)
}

/// Whether an object of a chain of prototypes looks a name up by its shape, and then asks the prototype of its shape,
/// when a property is written to an object below it.
pub(crate) fn looks_up_by_shape(obj: &JsObject) -> bool {
    let methods = obj.vtable();
    methods.__set__ as usize == ordinary_set as *const () as usize
        && methods.__get_own_property__ as usize == ordinary_get_own_property as *const () as usize
        && methods.__get_prototype_of__ as usize == ordinary_get_prototype_of as *const () as usize
}

/// Whether a write of a name that is nowhere on the chain of prototypes adds it to `obj` as its last property, if the
/// object can get new ones.
pub(crate) fn adds_by_shape(obj: &JsObject) -> bool {
    looks_up_by_shape(obj)
        && (has_ordinary_properties(obj) || obj.is_array())
        && obj.vtable().__is_extensible__ as usize == ordinary_is_extensible as *const () as usize
}

/// Whether a write to `obj` can add the property `key` to it at once: the object can get new properties, neither
/// it nor an object of its chain of prototypes has the property, and all of them look it up in the ordinary way.
/// Then no script runs and `[[DefineOwnProperty]]` has nothing to refuse.
pub(crate) fn can_add_at_once(obj: &JsObject, key: &PropertyKey) -> bool {
    if !is_new_and_allowed(obj, key)
        || obj.vtable().__get_prototype_of__ as usize
            != ordinary_get_prototype_of as *const () as usize
    {
        return false;
    }
    let mut parent = obj.borrow().prototype();
    while let Some(proto) = parent {
        if !looks_up_by_shape(&proto) {
            return false;
        }
        let object = proto.borrow();
        if object.properties.contains_key(key) {
            return false;
        }
        let next = object.prototype();
        drop(object);
        parent = next;
    }
    true
}

/// Writes `value` to the writable data property of `obj` that stands at `found`. `obj` is the receiver of the write.
#[allow(clippy::inline_always)]
#[inline(always)]
pub(crate) fn write_own(
    obj: &JsObject,
    found: Slot,
    value: JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) {
    obj.borrow_mut().properties.storage[found.index as usize] = value;

    // The write can come from an object below this one: `super.x = v`, where `this` is a prototype of
    // the object at which it started. The slot is not one of that object's shape then.
    let slot = context.slot();
    let from_below = slot.attributes.contains(SlotAttributes::PROTOTYPE);
    slot.index = found.index;
    slot.attributes = (slot.attributes & SlotAttributes::INLINE_CACHE_BITS)
        | found.attributes
        | SlotAttributes::FOUND;
    slot.attributes
        .set(SlotAttributes::NOT_CACHEABLE, from_below);
}

/// Abstract operation `OrdinarySet`.
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-ordinaryset
pub(crate) fn ordinary_set(
    obj: &JsObject,
    key: PropertyKey,
    value: JsValue,
    receiver: JsValue,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<bool> {
    // 1. Assert: IsPropertyKey(P) is true.
    // 2. Let ownDesc be ? O.[[GetOwnProperty]](P).
    // 3. Return OrdinarySetWithOwnDescriptor(O, P, V, Receiver, ownDesc).

    // OrdinarySetWithOwnDescriptor ( O, P, V, Receiver, ownDesc )
    // https://tc39.es/ecma262/multipage/ordinary-and-exotic-objects-behaviours.html#sec-ordinarysetwithowndescriptor

    // OPTIMIZATION: The usual write is to an own, writable data property of an object that reads and defines
    // its properties in the ordinary way. All steps below then come to writing its value.
    let obj_is_receiver = receiver
        .as_object()
        .is_some_and(|receiver| JsObject::equals(obj, &receiver));
    if obj_is_receiver && has_ordinary_properties(obj) {
        // Only looked up at first: before a setter runs, the object is borrowed no more than without this way.
        let found = obj.borrow().properties.writable_data_slot(&key);
        if let Some(found) = found {
            write_own(obj, found, value, context);
            return Ok(true);
        }
    }

    // OPTIMIZATION: An element of an array that is stored densely is writable, enumerable and configurable, and
    // writing it does not touch the `length`.
    if obj_is_receiver
        && obj.is_array()
        && let PropertyKey::Index(index) = &key
        && obj
            .borrow_mut()
            .properties
            .set_dense_property(index.get(), &value)
    {
        return Ok(true);
    }

    // OPTIMIZATION: The second usual write adds a property that is nowhere on the chain of prototypes. All steps
    // below then come to `CreateDataProperty`, which has nothing left to check. The slot stays without `FOUND`, so
    // no cache takes it.
    if obj_is_receiver && can_add_at_once(obj, &key) && add_at_once(obj, &key, &value) {
        return Ok(true);
    }

    let mut has_own_desc = false;

    // 1. Assert: IsPropertyKey(P) is true.
    let mut own_desc = obj.__get_own_property__(&key, context)?;
    // The prototype of `obj` that `ownDesc` is looked for on, if not `obj` itself.
    let mut holder = None;
    if own_desc.is_some() {
        has_own_desc = true;
    } else {
        // 2. If ownDesc is undefined, then
        // a. Let parent be ? O.[[GetPrototypeOf]]().
        let mut parent = obj.__get_prototype_of__(context)?;

        // b. If parent is not null, then
        // A chain of prototypes can have any length, so this is a loop for as long as the parent's
        // method is this one.
        while let Some(proto) = parent.take() {
            context.slot().set_not_cacheable_if_already_prototype();
            context.slot().attributes |= SlotAttributes::PROTOTYPE;

            // i. Return ? parent.[[Set]](P, V, Receiver).
            if proto.vtable().__set__ as usize != ordinary_set as *const () as usize {
                return crate::recursion::guard(|| proto.__set__(key, value, receiver, context));
            }
            own_desc = proto.__get_own_property__(&key, context)?;
            if own_desc.is_some() {
                has_own_desc = true;
            } else {
                parent = proto.__get_prototype_of__(context)?;
            }
            holder = Some(proto);
        }
    }
    let obj = holder.as_ref().unwrap_or(obj);
    // The write can come from an object below this one, through this loop or through another object's
    // `[[Set]]`; the slot is not one of that object's shape then. Read before the mark is removed below.
    let from_below = context
        .slot()
        .attributes
        .contains(SlotAttributes::PROTOTYPE);

    // c. Else,
    let own_desc = if let Some(desc) = own_desc {
        desc
    } else {
        // It's not on prototype chain.
        context
            .slot()
            .attributes
            .remove(SlotAttributes::PROTOTYPE | SlotAttributes::NOT_CACHEABLE);

        // i. Set ownDesc to the PropertyDescriptor { [[Value]]: undefined, [[Writable]]: true,
        // [[Enumerable]]: true, [[Configurable]]: true }.
        PropertyDescriptor::builder()
            .value(JsValue::undefined())
            .writable(true)
            .enumerable(true)
            .configurable(true)
            .build()
    };

    // 3. If IsDataDescriptor(ownDesc) is true, then
    if own_desc.is_data_descriptor() {
        // a. If ownDesc.[[Writable]] is false, return false.
        if !own_desc.expect_writable() {
            return Ok(false);
        }

        // b. If Type(Receiver) is not Object, return false.
        let Some(receiver) = receiver.as_object() else {
            return Ok(false);
        };

        let obj_is_receiver = JsObject::equals(obj, &receiver);

        // NOTE(HaledOdat): If the object and receiver are not the same then it's not inline cacheable for now.
        context.slot().attributes.set(
            SlotAttributes::NOT_CACHEABLE,
            !obj_is_receiver || from_below,
        );

        // The `length` of an array is a data property in the shape, but setting it truncates the
        // elements: a cached write of the slot would skip that, so it is never cached.
        if obj_is_receiver
            && obj.is_array()
            && matches!(&key, PropertyKey::String(s) if *s == StaticJsStrings::LENGTH)
        {
            context.slot().attributes |= SlotAttributes::NOT_CACHEABLE;
        }

        // OPTIMIZATION: If obj and receiver are the same, there's no need to call [[GetOwnProperty]](P)
        //              again because it was already performed above.
        let existing_descriptor = if has_own_desc && obj_is_receiver {
            Some(own_desc)
        } else {
            // c. Let existingDescriptor be ? Receiver.[[GetOwnProperty]](P).
            receiver.__get_own_property__(&key, context)?
        };

        // d. If existingDescriptor is not undefined, then
        if let Some(ref existing_desc) = existing_descriptor {
            // i. If IsAccessorDescriptor(existingDescriptor) is true, return false.
            if existing_desc.is_accessor_descriptor() {
                return Ok(false);
            }

            // ii. If existingDescriptor.[[Writable]] is false, return false.
            if !existing_desc.expect_writable() {
                return Ok(false);
            }

            // iii. Let valueDesc be the PropertyDescriptor { [[Value]]: V }.
            // iv. Return ? Receiver.[[DefineOwnProperty]](P, valueDesc).
            return receiver.__define_own_property__(
                &key,
                PropertyDescriptor::builder().value(value).build(),
                context,
            );
        }

        // e. Else
        // i. Assert: Receiver does not currently have a property P.
        // ii. Return ? CreateDataProperty(Receiver, P, V).
        return receiver.create_data_property_with_slot(key, value, context);
    }

    // 4. Assert: IsAccessorDescriptor(ownDesc) is true.
    debug_assert!(own_desc.is_accessor_descriptor());

    // 5. Let setter be ownDesc.[[Set]].
    match own_desc.set() {
        Some(set) if !set.is_undefined() => {
            // 7. Perform ? Call(setter, Receiver, « V »).
            let receiver = context.accessor_receiver(set, receiver);
            set.call(&receiver, &[value], context)?;

            // 8. Return true.
            Ok(true)
        }
        // 6. If setter is undefined, return false.
        _ => Ok(false),
    }
}

/// Abstract operation `OrdinaryDelete`.
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-ordinarydelete
pub(crate) fn ordinary_delete(
    obj: &JsObject,
    key: &PropertyKey,
    context: &mut InternalMethodPropertyContext<'_>,
) -> JsResult<bool> {
    // 1. Assert: IsPropertyKey(P) is true.
    Ok(
        // 2. Let desc be ? O.[[GetOwnProperty]](P).
        match obj.__get_own_property__(key, context)? {
            // 4. If desc.[[Configurable]] is true, then
            Some(desc) if desc.expect_configurable() => {
                // a. Remove the own property with name P from O.
                obj.borrow_mut().remove(key);
                // b. Return true.
                true
            }
            // 5. Return false.
            Some(_) => false,
            // 3. If desc is undefined, return true.
            None => true,
        },
    )
}

/// Abstract operation `OrdinaryOwnPropertyKeys`.
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-ordinaryownpropertykeys
#[allow(clippy::unnecessary_wraps)]
pub(crate) fn ordinary_own_property_keys(
    obj: &JsObject,
    _context: &mut Context,
) -> JsResult<Vec<PropertyKey>> {
    // 1. Let keys be a new empty List.
    let mut keys = Vec::new();

    let ordered_indexes = {
        let mut indexes: Vec<_> = obj.borrow().properties.index_property_keys().collect();
        indexes.sort_unstable();
        indexes
    };

    // 2. For each own property key P of O such that P is an array index, in ascending numeric index order, do
    // a. Add P as the last element of keys.
    keys.extend(ordered_indexes.into_iter().map(Into::into));

    // 3. For each own property key P of O such that Type(P) is String and P is not an array index, in ascending chronological order of property creation, do
    //     a. Add P as the last element of keys.
    //
    // 4. For each own property key P of O such that Type(P) is Symbol, in ascending chronological order of property creation, do
    //     a. Add P as the last element of keys.
    keys.extend(obj.borrow().properties.shape.keys());

    // 5. Return keys.
    Ok(keys)
}

/// Abstract operation `IsCompatiblePropertyDescriptor`
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-iscompatiblepropertydescriptor
pub(crate) fn is_compatible_property_descriptor(
    extensible: bool,
    desc: PropertyDescriptor,
    current: Option<PropertyDescriptor>,
) -> bool {
    // 1. Return ValidateAndApplyPropertyDescriptor(undefined, undefined, Extensible, Desc, Current).
    validate_and_apply_property_descriptor(None, extensible, desc, current, &mut Slot::new())
}

/// Abstract operation `ValidateAndApplyPropertyDescriptor`
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-validateandapplypropertydescriptor
pub(crate) fn validate_and_apply_property_descriptor(
    obj_and_key: Option<(&JsObject, &PropertyKey)>,
    extensible: bool,
    desc: PropertyDescriptor,
    current: Option<PropertyDescriptor>,
    slot: &mut Slot,
) -> bool {
    // 1. Assert: If O is not undefined, then IsPropertyKey(P) is true.

    let Some(mut current) = current else {
        // 2. If current is undefined, then
        // a. If extensible is false, return false.
        if !extensible {
            return false;
        }

        // b. Assert: extensible is true.

        if let Some((obj, key)) = obj_and_key {
            obj.borrow_mut().properties.insert_with_slot(
                key,
                // c. If IsGenericDescriptor(Desc) is true or IsDataDescriptor(Desc) is true, then
                if desc.is_generic_descriptor() || desc.is_data_descriptor() {
                    // i. If O is not undefined, create an own data property named P of
                    // object O whose [[Value]], [[Writable]], [[Enumerable]], and
                    // [[Configurable]] attribute values are described by Desc.
                    // If the value of an attribute field of Desc is absent, the attribute
                    // of the newly created property is set to its default value.
                    desc.into_data_defaulted()
                }
                // d. Else,
                else {
                    // i. Assert: ! IsAccessorDescriptor(Desc) is true.

                    // ii. If O is not undefined, create an own accessor property named P
                    // of object O whose [[Get]], [[Set]], [[Enumerable]], and [[Configurable]]
                    // attribute values are described by Desc. If the value of an attribute field
                    // of Desc is absent, the attribute of the newly created property is set to
                    // its default value.
                    desc.into_accessor_defaulted()
                },
                slot,
            );
        }

        // e. Return true.
        return true;
    };

    // 3. If every field in Desc is absent, return true.
    if desc.is_empty() {
        return true;
    }

    // 4. If current.[[Configurable]] is false, then
    if !current.expect_configurable() {
        // a. If Desc.[[Configurable]] is present and its value is true, return false.
        if matches!(desc.configurable(), Some(true)) {
            return false;
        }

        // b. If Desc.[[Enumerable]] is present and ! SameValue(Desc.[[Enumerable]], current.[[Enumerable]])
        // is false, return false.
        if matches!(desc.enumerable(), Some(desc_enum) if desc_enum != current.expect_enumerable())
        {
            return false;
        }
    }

    // 5. If ! IsGenericDescriptor(Desc) is true, then
    if desc.is_generic_descriptor() {
        // a. NOTE: No further validation is required.
    }
    // 6. Else if ! SameValue(! IsDataDescriptor(current), ! IsDataDescriptor(Desc)) is false, then
    else if current.is_data_descriptor() != desc.is_data_descriptor() {
        // a. If current.[[Configurable]] is false, return false.
        if !current.expect_configurable() {
            return false;
        }

        if obj_and_key.is_some() {
            // b. If IsDataDescriptor(current) is true, then
            if current.is_data_descriptor() {
                // i. If O is not undefined, convert the property named P of object O from a data
                // property to an accessor property. Preserve the existing values of the converted
                // property's [[Configurable]] and [[Enumerable]] attributes and set the rest of
                // the property's attributes to their default values.
                current = current.into_accessor_defaulted();
            }
            // c. Else,
            else {
                // i. If O is not undefined, convert the property named P of object O from an
                // accessor property to a data property. Preserve the existing values of the
                // converted property's [[Configurable]] and [[Enumerable]] attributes and set
                // the rest of the property's attributes to their default values.
                current = current.into_data_defaulted();
            }
        }
    }
    // 7. Else if IsDataDescriptor(current) and IsDataDescriptor(Desc) are both true, then
    else if current.is_data_descriptor() && desc.is_data_descriptor() {
        // a. If current.[[Configurable]] is false and current.[[Writable]] is false, then
        if !current.expect_configurable() && !current.expect_writable() {
            // i. If Desc.[[Writable]] is present and Desc.[[Writable]] is true, return false.
            if matches!(desc.writable(), Some(true)) {
                return false;
            }
            // ii. If Desc.[[Value]] is present and SameValue(Desc.[[Value]], current.[[Value]]) is false, return false.
            if matches!(desc.value(), Some(value) if !JsValue::same_value(value, current.expect_value()))
            {
                return false;
            }
            // iii. Return true.
            return true;
        }
    }
    // 8. Else,
    // a. Assert: ! IsAccessorDescriptor(current) and ! IsAccessorDescriptor(Desc) are both true.
    // b. If current.[[Configurable]] is false, then
    else if !current.expect_configurable() {
        // i. If Desc.[[Set]] is present and SameValue(Desc.[[Set]], current.[[Set]]) is false, return false.
        if matches!(desc.set(), Some(set) if !JsValue::same_value(set, current.expect_set())) {
            return false;
        }

        // ii. If Desc.[[Get]] is present and SameValue(Desc.[[Get]], current.[[Get]]) is false, return false.
        if matches!(desc.get(), Some(get) if !JsValue::same_value(get, current.expect_get())) {
            return false;
        }
        // iii. Return true.
        return true;
    }

    // 9. If O is not undefined, then
    if let Some((obj, key)) = obj_and_key {
        // a. For each field of Desc that is present, set the corresponding attribute of the
        // property named P of object O to the value of the field.
        current.fill_with(desc);
        obj.borrow_mut()
            .properties
            .insert_with_slot(key, current, slot);
        slot.attributes |= SlotAttributes::FOUND;
    }

    // 10. Return true.
    true
}

/// Abstract operation `GetPrototypeFromConstructor`
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-getprototypefromconstructor
#[track_caller]
pub(crate) fn get_prototype_from_constructor<F>(
    constructor: &JsValue,
    default: F,
    context: &mut Context,
) -> JsResult<JsObject>
where
    F: FnOnce(&StandardConstructors) -> &StandardConstructor,
{
    // 1. Assert: intrinsicDefaultProto is this specification's name of an intrinsic
    // object.
    // The corresponding object must be an intrinsic that is intended to be used
    // as the [[Prototype]] value of an object.
    // 2. Let proto be ? Get(constructor, "prototype").
    let realm = if let Some(constructor) = constructor.as_object() {
        if let Some(proto) = constructor.get(PROTOTYPE, context)?.as_object() {
            return Ok(proto.clone());
        }
        // 3. If Type(proto) is not Object, then
        // a. Let realm be ? GetFunctionRealm(constructor).
        constructor.get_function_realm(context)?
    } else {
        context.realm().clone()
    };
    // b. Set proto to realm's intrinsic object named intrinsicDefaultProto.
    Ok(default(realm.intrinsics().constructors()).prototype())
}

fn non_existent_call(
    _obj: &JsObject,
    _argument_count: usize,
    context: &mut InternalMethodCallContext<'_>,
) -> JsResult<CallValue> {
    Err(JsNativeError::typ()
        .with_message("not a callable function")
        .with_realm(context.realm().clone())
        .into())
}

fn non_existent_construct(
    _obj: &JsObject,
    _argument_count: usize,
    context: &mut InternalMethodCallContext<'_>,
) -> JsResult<CallValue> {
    Err(JsNativeError::typ()
        .with_message("not a constructor")
        .with_realm(context.realm().clone())
        .into())
}
