//! This module implements the `ArrayIterator` object.
//!
//! More information:
//!  - [ECMAScript reference][spec]
//!
//! [spec]: https://tc39.es/ecma262/#sec-array-iterator-objects

use crate::{
    Context, JsData, JsResult,
    builtins::{
        Array, BuiltInBuilder, IntrinsicObject, JsValue, iterable::create_iter_result_object,
        typed_array::TypedArray,
    },
    context::intrinsics::Intrinsics,
    error::JsNativeError,
    js_string,
    object::JsObject,
    property::{Attribute, PropertyNameKind},
    realm::Realm,
    symbol::JsSymbol,
};
use boa_gc::{Finalize, Trace};

/// The Array Iterator object represents an iteration over an array. It implements the iterator protocol.
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-array-iterator-objects
#[derive(Debug, Clone, Finalize, Trace, JsData)]
pub(crate) struct ArrayIterator {
    array: JsObject,
    next_index: u64,
    #[unsafe_ignore_trace]
    kind: PropertyNameKind,
    done: bool,
}

impl IntrinsicObject for ArrayIterator {
    fn init(realm: &Realm) {
        let next = BuiltInBuilder::callable_with_object(
            realm,
            realm
                .intrinsics()
                .objects()
                .array_iterator_next()
                .clone()
                .into(),
            Self::next,
        )
        .name(js_string!("next"))
        .build();

        BuiltInBuilder::with_intrinsic::<Self>(realm)
            .prototype(realm.intrinsics().constructors().iterator().prototype())
            .static_property(
                js_string!("next"),
                next,
                Attribute::WRITABLE | Attribute::NON_ENUMERABLE | Attribute::CONFIGURABLE,
            )
            .static_property(
                JsSymbol::to_string_tag(),
                js_string!("Array Iterator"),
                Attribute::CONFIGURABLE,
            )
            .build();
    }

    fn get(intrinsics: &Intrinsics) -> JsObject {
        intrinsics.objects().iterator_prototypes().array()
    }
}

impl ArrayIterator {
    fn new(array: JsObject, kind: PropertyNameKind) -> Self {
        Self {
            array,
            kind,
            next_index: 0,
            done: false,
        }
    }

    /// `CreateArrayIterator( array, kind )`
    ///
    /// Creates a new iterator over the given array.
    ///
    /// More information:
    ///  - [ECMA reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-createarrayiterator
    pub(crate) fn create_array_iterator(
        array: JsObject,
        kind: PropertyNameKind,
        context: &Context,
    ) -> JsValue {
        let array_iterator = JsObject::from_proto_and_data_with_shared_shape(
            context.root_shape(),
            context.intrinsics().objects().iterator_prototypes().array(),
            Self::new(array, kind),
        );
        array_iterator.into()
    }

    /// %ArrayIteratorPrototype%.next( )
    ///
    /// Gets the next result in the array.
    ///
    /// More information:
    ///  - [ECMA reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-%arrayiteratorprototype%.next
    pub(crate) fn next(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        let value = match this.as_object() {
            Some(iterator) => Self::step(&iterator, context)?,
            None => return Err(Self::not_an_iterator().into()),
        };
        let done = value.is_none();
        Ok(create_iter_result_object(
            value.unwrap_or_default(),
            done,
            context,
        ))
    }

    fn not_an_iterator() -> JsNativeError {
        JsNativeError::typ().with_message("`this` is not an ArrayIterator")
    }

    /// What [`Self::next`] does, without an object for the result: `None` when the iterator is done.
    pub(crate) fn step(iterator: &JsObject, context: &mut Context) -> JsResult<Option<JsValue>> {
        // No borrow of the iterator is held below: the length and the elements may be getters,
        // which may read the iterator, write to it or call this method again.
        let (array, kind, done) = {
            let iterator = iterator
                .downcast_ref::<Self>()
                .ok_or_else(Self::not_an_iterator)?;
            (iterator.array.clone(), iterator.kind, iterator.done)
        };
        if done {
            return Ok(None);
        }

        let len = if let Some(f) = array.downcast_ref::<TypedArray>() {
            let buf = f.viewed_array_buffer().as_buffer();
            let Some(buf) = buf
                .bytes(std::sync::atomic::Ordering::SeqCst)
                .filter(|buf| !f.is_out_of_bounds(buf.len()))
            else {
                return Err(JsNativeError::typ()
                    .with_message("Cannot get value from out of bounds typed array")
                    .into());
            };

            f.array_length(buf.len())
        } else {
            array.length_of_array_like(context)?
        };

        // Read after the length, so that a call from its getter is not undone here.
        let index = iterator
            .downcast_ref::<Self>()
            .ok_or_else(Self::not_an_iterator)?
            .next_index;
        if index >= len {
            iterator
                .downcast_mut::<Self>()
                .ok_or_else(Self::not_an_iterator)?
                .done = true;
            return Ok(None);
        }
        // A spread of an array-like of a huge length is a loop that no instruction counts.
        context.check_interrupt_every(index)?;
        iterator
            .downcast_mut::<Self>()
            .ok_or_else(Self::not_an_iterator)?
            .next_index = index + 1;
        match kind {
            PropertyNameKind::Key => Ok(Some(index.into())),
            PropertyNameKind::Value => array.get(index, context).map(Some),
            PropertyNameKind::KeyAndValue => {
                let element_value = array.get(index, context)?;
                let result = Array::create_array_from_list([index.into(), element_value], context);
                Ok(Some(result.into()))
            }
        }
    }
}
