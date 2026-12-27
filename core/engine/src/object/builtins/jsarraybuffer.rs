//! A Rust API wrapper for Boa's `ArrayBuffer` Builtin ECMAScript Object
use crate::{
    Context, JsResult, JsValue,
    builtins::array_buffer::{ArrayBuffer, HostResize, foreign::ForeignBlock},
    context::intrinsics::StandardConstructors,
    error::JsNativeError,
    object::{JsObject, internal_methods::get_prototype_from_constructor},
    value::TryFromJs,
};
use boa_gc::{Finalize, GcRef, GcRefMut, Trace};
use std::{ops::Deref, ptr::NonNull};

#[doc(inline)]
pub use crate::builtins::array_buffer::AlignedVec;

/// `JsArrayBuffer` provides a wrapper for Boa's implementation of the ECMAScript `ArrayBuffer` object
#[derive(Debug, Clone, Trace, Finalize)]
#[boa_gc(unsafe_no_drop)]
pub struct JsArrayBuffer {
    inner: JsObject<ArrayBuffer>,
}

impl From<JsArrayBuffer> for JsObject<ArrayBuffer> {
    #[inline]
    fn from(value: JsArrayBuffer) -> Self {
        value.inner
    }
}

impl From<JsObject<ArrayBuffer>> for JsArrayBuffer {
    #[inline]
    fn from(value: JsObject<ArrayBuffer>) -> Self {
        Self { inner: value }
    }
}

// TODO: Add constructors that also take the `detach_key` as argument.
impl JsArrayBuffer {
    /// Create a new array buffer with byte length.
    ///
    /// ```
    /// # use boa_engine::{
    /// # object::builtins::JsArrayBuffer,
    /// # Context, JsResult, JsValue
    /// # };
    /// # fn main() -> JsResult<()> {
    /// # // Initialize context
    /// # let context = &mut Context::default();
    /// // Creates a blank array buffer of n bytes
    /// let array_buffer = JsArrayBuffer::new(4, context)?;
    ///
    /// assert_eq!(
    ///     array_buffer.detach(&JsValue::undefined())?.as_slice(),
    ///     &[0u8, 0, 0, 0]
    /// );
    ///
    /// # Ok(())
    /// # }
    /// ```
    #[inline]
    pub fn new(byte_length: usize, context: &mut Context) -> JsResult<Self> {
        let inner = ArrayBuffer::allocate(
            &context
                .intrinsics()
                .constructors()
                .array_buffer()
                .constructor()
                .into(),
            byte_length as u64,
            None,
            context,
        )?;

        Ok(Self { inner })
    }

    /// Create a new array buffer from byte block.
    ///
    /// This uses the passed byte block as the internal storage, it does not clone it!
    ///
    /// The `byte_length` will be set to `byte_block.len()`.
    ///
    /// ```
    /// # use boa_engine::{
    /// # object::builtins::{JsArrayBuffer, AlignedVec},
    /// # Context, JsResult, JsValue,
    /// # };
    /// # fn main() -> JsResult<()> {
    /// # // Initialize context
    /// # let context = &mut Context::default();
    ///
    /// // Create a buffer from a chunk of data
    /// let data_block = AlignedVec::from_iter(0, 0..5);
    /// let array_buffer = JsArrayBuffer::from_byte_block(data_block, context)?;
    ///
    /// assert_eq!(
    ///     array_buffer.detach(&JsValue::undefined())?.as_slice(),
    ///     &[0u8, 1, 2, 3, 4]
    /// );
    /// # Ok(())
    /// # }
    /// ```
    pub fn from_byte_block(byte_block: AlignedVec<u8>, context: &mut Context) -> JsResult<Self> {
        boa_gc::external_memory::allocated(byte_block.capacity());
        Self::from_detached(byte_block, context)
    }

    /// As [`Self::from_byte_block`], for a block that [`Self::detach`] gave: the bytes move from one
    /// buffer to another.
    ///
    /// The collector was told of them when they were allocated and is not told again. With
    /// [`Self::from_byte_block`], moving a large block brings a collection each time, although
    /// nothing became garbage.
    ///
    /// # Errors
    ///
    /// As [`Self::from_byte_block`].
    pub fn from_detached(byte_block: AlignedVec<u8>, context: &mut Context) -> JsResult<Self> {
        let constructor = context
            .intrinsics()
            .constructors()
            .array_buffer()
            .constructor()
            .into();

        // 1. Let obj be ? OrdinaryCreateFromConstructor(constructor, "%ArrayBuffer.prototype%", « [[ArrayBufferData]], [[ArrayBufferByteLength]], [[ArrayBufferDetachKey]] »).
        let prototype = get_prototype_from_constructor(
            &constructor,
            StandardConstructors::array_buffer,
            context,
        )?;

        // 2. Let block be ? CreateByteDataBlock(byteLength).
        //
        // NOTE: We skip step 2. because we already have the block
        // that is passed to us as a function argument.
        let block = byte_block;

        // 3. Set obj.[[ArrayBufferData]] to block.
        // 4. Set obj.[[ArrayBufferByteLength]] to byteLength.
        let obj = JsObject::new(
            context.root_shape(),
            prototype,
            ArrayBuffer::from_data(block, JsValue::undefined()),
        );

        Ok(Self { inner: obj })
    }

    /// Create a new array buffer over `len` bytes that the host owns, without a copy.
    ///
    /// `release` is called exactly once, when the engine is done with the bytes: the buffer is
    /// detached ([`Self::detach`], [`Self::discard`], `transfer` in script) or collected, the heap of
    /// the thread is freed, or this function fails. After it ran, no code of the engine reads or writes
    /// the bytes. A host whose memory is about to move or go away detaches the buffer first, with
    /// [`Self::discard`].
    ///
    /// A `detach_key` other than `undefined` keeps script from detaching the buffer.
    ///
    /// The buffer cannot be resized ([`Self::from_foreign_resizable`] makes one that can), and a copy of it (`slice`, `transfer`) owns its bytes.
    ///
    /// With a `len` of 0, `start` is not used and may be any pointer that is not null, such as that
    /// of an empty `Vec`.
    ///
    /// # Errors
    ///
    /// Throws a `TypeError` if `len` is not 0 and `start` is not aligned to 8 bytes.
    ///
    /// # Safety
    ///
    /// - `start` must be valid for reads and writes of `len` bytes until `release` is called, and
    ///   `len` must not be above `isize::MAX`.
    /// - While a borrow of the buffer is held ([`Self::data`], [`Self::data_mut`]) or a built-in of
    ///   the engine works on the bytes, nothing else may read or write them, on this thread or
    ///   another. Code of the host that script calls may, if it holds no borrow of the buffer: a
    ///   built-in holds none across a call into script.
    /// - No two buffers that are not detached may cover the same bytes. After one is detached, a
    ///   new one may be made over them.
    /// - `release` may run while the collector sweeps: it must not panic, use the context or the
    ///   collector's heap, or hold any value of them.
    pub unsafe fn from_foreign(
        start: NonNull<u8>,
        len: usize,
        release: impl FnOnce() + 'static,
        detach_key: JsValue,
        context: &mut Context,
    ) -> JsResult<Self> {
        // No bytes: nothing is read through `start`, which may then have any alignment.
        let start = if len == 0 {
            NonNull::<u64>::dangling().cast()
        } else {
            start
        };
        // SAFETY: the caller's promise, or no bytes at an aligned address. Made first, so that every
        // way out of here releases.
        let block = unsafe { ForeignBlock::new(start, len, Box::new(release)) };

        // The typed arrays read their elements in place.
        if !start.as_ptr().addr().is_multiple_of(8) {
            return Err(JsNativeError::typ()
                .with_message("the memory of an array buffer must be aligned to 8 bytes")
                .into());
        }

        let prototype = context
            .intrinsics()
            .constructors()
            .array_buffer()
            .prototype();
        let obj = JsObject::new(
            context.root_shape(),
            prototype,
            ArrayBuffer::from_foreign_block(block, detach_key),
        );

        Ok(Self { inner: obj })
    }

    /// Create a resizable array buffer over memory that the host owns: as [`Self::from_foreign`],
    /// with `len` bytes now and at most `max_len`.
    ///
    /// `ArrayBuffer.prototype.resize` calls `resize` and changes nothing itself. The host changes
    /// the length with [`Self::set_foreign_len`], then and whenever its memory grows by other
    /// means.
    ///
    /// The bytes do not move, so `start` is used also when `len` is 0.
    ///
    /// # Errors
    ///
    /// Throws a `TypeError` if `start` is not aligned to 8 bytes, and a `RangeError` if `len` is
    /// above `max_len`.
    ///
    /// # Safety
    ///
    /// As for [`Self::from_foreign`], where `len` is the buffer's current length: `len`, or what
    /// was last given to [`Self::set_foreign_len`]. `start` must be aligned as said above, or the
    /// function fails.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn from_foreign_resizable(
        start: NonNull<u8>,
        len: usize,
        max_len: u64,
        release: impl FnOnce() + 'static,
        resize: HostResize,
        detach_key: JsValue,
        context: &mut Context,
    ) -> JsResult<Self> {
        // SAFETY: the caller's promise. Made first, so that every way out of here releases.
        let block = unsafe { ForeignBlock::new(start, len, Box::new(release)) };

        if !start.as_ptr().addr().is_multiple_of(8) {
            return Err(JsNativeError::typ()
                .with_message("the memory of an array buffer must be aligned to 8 bytes")
                .into());
        }
        if len as u64 > max_len {
            return Err(JsNativeError::range()
                .with_message("the length exceeds buffer's maximum byte length")
                .into());
        }

        let prototype = context
            .intrinsics()
            .constructors()
            .array_buffer()
            .prototype();
        let obj = JsObject::new(
            context.root_shape(),
            prototype,
            ArrayBuffer::from_resizable_foreign_block(block, max_len, resize, detach_key),
        );

        Ok(Self { inner: obj })
    }

    /// Gives a buffer of [`Self::from_foreign_resizable`] its new length. Views that follow the
    /// buffer's length see it; a view that no longer fits is out of bounds.
    ///
    /// # Errors
    ///
    /// Throws a `TypeError` for another key than the buffer's, or if the buffer is detached or is
    /// no resizable buffer over memory of the host, and a `RangeError` for a length above the
    /// buffer's maximum.
    ///
    /// # Panics
    ///
    /// Panics if a borrow of the buffer is held ([`Self::data`], [`Self::data_mut`]).
    ///
    /// # Safety
    ///
    /// The `start` that the buffer was made with must be valid for reads and writes of `len` bytes
    /// until `release` is called.
    pub unsafe fn set_foreign_len(&self, len: usize, detach_key: &JsValue) -> JsResult<()> {
        // SAFETY: the caller's promise.
        unsafe {
            self.inner
                .borrow_mut()
                .data_mut()
                .set_foreign_len(len, detach_key)
        }
    }

    /// Detaches the buffer and drops its bytes, without reading them. A detached buffer stays so.
    ///
    /// # Errors
    ///
    /// Throws an error if the provided detach key is invalid.
    ///
    /// # Panics
    ///
    /// Panics if a borrow of the buffer is held ([`Self::data`], [`Self::data_mut`]).
    pub fn discard(&self, detach_key: &JsValue) -> JsResult<()> {
        self.inner.borrow_mut().data_mut().discard(detach_key)
    }

    /// Whether the buffer has a detach key, that is, `[[ArrayBufferDetachKey]]` is not `undefined`.
    /// A detached buffer says `false`.
    #[must_use]
    pub fn has_detach_key(&self) -> bool {
        self.inner.borrow().data().has_detach_key()
    }

    /// Set a maximum length for the underlying array buffer.
    ///
    /// A buffer over memory of the host ([`Self::from_foreign`],
    /// [`Self::from_foreign_resizable`]) is resized by the host alone and stays as it is.
    #[inline]
    #[must_use]
    pub fn with_max_byte_length(self, max_byte_len: u64) -> Self {
        self.inner
            .borrow_mut()
            .data_mut()
            .set_max_byte_length(max_byte_len);
        self
    }

    /// Create a [`JsArrayBuffer`] from a [`JsObject`], if the object is not an array buffer throw a `TypeError`.
    ///
    /// This does not clone the fields of the array buffer, it only does a shallow clone of the object.
    #[inline]
    pub fn from_object(object: JsObject) -> JsResult<Self> {
        object
            .downcast::<ArrayBuffer>()
            .map(|inner| Self { inner })
            .map_err(|_| {
                JsNativeError::typ()
                    .with_message("object is not an ArrayBuffer")
                    .into()
            })
    }

    /// Returns the byte length of the array buffer.
    ///
    /// ```
    /// # use boa_engine::{
    /// # object::builtins::{JsArrayBuffer, AlignedVec},
    /// # Context, JsResult,
    /// # };
    /// # fn main() -> JsResult<()> {
    /// # // Initialize context
    /// # let context = &mut Context::default();
    /// // Create a buffer from a chunk of data
    /// let data_block = AlignedVec::from_iter(0, 0..5);
    /// let array_buffer = JsArrayBuffer::from_byte_block(data_block, context)?;
    ///
    /// // Take the inner buffer
    /// let buffer_length = array_buffer.byte_length();
    ///
    /// assert_eq!(buffer_length, 5);
    /// # Ok(())
    /// # }
    ///  ```
    #[inline]
    #[must_use]
    pub fn byte_length(&self) -> usize {
        self.inner.borrow().data().len()
    }

    /// Take the inner `ArrayBuffer`'s `array_buffer_data` field and replace it with `None`
    ///
    /// # Note
    ///
    /// This tries to detach the pre-existing `JsArrayBuffer`, meaning the original detach
    /// key is required. By default, the key is set to `undefined`.
    ///
    /// ```
    /// # use boa_engine::{
    /// # object::builtins::{JsArrayBuffer, AlignedVec},
    /// # Context, JsResult, JsValue
    /// # };
    /// # fn main() -> JsResult<()> {
    /// # // Initialize context
    /// # let context = &mut Context::default();
    /// // Create a buffer from a chunk of data
    /// let data_block = AlignedVec::from_iter(0, 0..5);
    /// let array_buffer = JsArrayBuffer::from_byte_block(data_block, context)?;
    ///
    /// // Take the inner buffer
    /// let internal_buffer = array_buffer.detach(&JsValue::undefined())?;
    ///
    /// assert_eq!(internal_buffer.as_slice(), &[0u8, 1, 2, 3, 4]);
    ///
    /// // Anymore interaction with the buffer will return an error
    /// let detached_err = array_buffer.detach(&JsValue::undefined());
    /// assert!(detached_err.is_err());
    /// # Ok(())
    /// # }
    /// ```
    #[inline]
    pub fn detach(&self, detach_key: &JsValue) -> JsResult<AlignedVec<u8>> {
        self.inner
            .borrow_mut()
            .data_mut()
            .detach(detach_key)?
            .ok_or_else(|| {
                JsNativeError::typ()
                    .with_message("ArrayBuffer was already detached")
                    .into()
            })
    }

    /// Get an immutable reference to the [`JsArrayBuffer`]'s data.
    ///
    /// Returns `None` if detached.
    ///
    /// ```
    /// # use boa_engine::{
    /// # object::builtins::{JsArrayBuffer, AlignedVec},
    /// # Context, JsResult, JsValue,
    /// # };
    /// # fn main() -> JsResult<()> {
    /// # // Initialize context
    /// # let context = &mut Context::default();
    /// // Create a buffer from a chunk of data
    /// let data_block = AlignedVec::from_iter(0, 0..5);
    /// let array_buffer = JsArrayBuffer::from_byte_block(data_block, context)?;
    ///
    /// // Get a reference to the data.
    /// let internal_buffer = array_buffer.data();
    ///
    /// assert_eq!(internal_buffer.as_deref(), Some(&[0u8, 1, 2, 3, 4][..]));
    /// # Ok(())
    /// # }
    /// ```
    #[inline]
    #[must_use]
    pub fn data(&self) -> Option<GcRef<'_, [u8]>> {
        GcRef::try_map(self.inner.borrow(), |o| o.data().bytes())
    }

    /// Copies the contents of this [`JsArrayBuffer`] into a new [`Vec<u8>`].
    ///
    /// Returns `None` if the buffer has been detached.
    ///
    /// See also [`crate::object::builtins::JsUint8Array::to_vec`] and
    /// [`crate::object::builtins::JsSharedArrayBuffer::to_vec`].
    ///
    /// # Example
    ///
    /// ```
    /// # use boa_engine::object::builtins::{AlignedVec, JsArrayBuffer};
    /// # use boa_engine::{Context, JsResult, JsValue};
    /// # fn main() -> JsResult<()> {
    /// let context = &mut Context::default();
    /// let data = AlignedVec::from_iter(0, [1u8, 2, 3, 4]);
    /// let buffer = JsArrayBuffer::from_byte_block(data, context)?;
    /// assert_eq!(buffer.to_vec(), Some(vec![1u8, 2, 3, 4]));
    ///
    /// buffer.detach(&JsValue::undefined())?;
    /// assert_eq!(buffer.to_vec(), None);
    /// # Ok(())
    /// # }
    /// ```
    #[inline]
    #[must_use]
    pub fn to_vec(&self) -> Option<Vec<u8>> {
        self.data().map(|data| data.to_vec())
    }

    /// Get a mutable reference to the [`JsArrayBuffer`]'s data.
    ///
    /// Returns `None` if detached.
    ///
    /// ```
    /// # use boa_engine::{
    /// # object::builtins::{JsArrayBuffer, AlignedVec},
    /// # Context, JsResult, JsValue
    /// # };
    /// # fn main() -> JsResult<()> {
    /// # // Initialize context
    /// # let context = &mut Context::default();
    /// // Create a buffer from a chunk of data
    /// let data_block = AlignedVec::from_iter(0, 0..5);
    /// let array_buffer = JsArrayBuffer::from_byte_block(data_block, context)?;
    ///
    /// // Get a reference to the data.
    /// let mut internal_buffer = array_buffer
    ///     .data_mut()
    ///     .expect("the buffer should not be detached");
    ///
    /// internal_buffer.fill(10);
    ///
    /// assert_eq!(&*internal_buffer, &[10u8, 10, 10, 10, 10]);
    /// # Ok(())
    /// # }
    /// ```
    #[inline]
    #[must_use]
    pub fn data_mut(&self) -> Option<GcRefMut<'_, [u8]>> {
        GcRefMut::try_map(self.inner.borrow_mut(), |o| o.data_mut().bytes_mut())
    }
}

impl From<JsArrayBuffer> for JsObject {
    #[inline]
    fn from(o: JsArrayBuffer) -> Self {
        o.inner.upcast()
    }
}

impl From<JsArrayBuffer> for JsValue {
    #[inline]
    fn from(o: JsArrayBuffer) -> Self {
        o.inner.upcast().into()
    }
}

impl Deref for JsArrayBuffer {
    type Target = JsObject<ArrayBuffer>;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl TryFromJs for JsArrayBuffer {
    fn try_from_js(value: &JsValue, _context: &mut Context) -> JsResult<Self> {
        if let Some(o) = value.as_object() {
            Self::from_object(o.clone())
        } else {
            Err(JsNativeError::typ()
                .with_message("value is not an ArrayBuffer object")
                .into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Context, JsValue};

    #[test]
    fn array_buffer_to_vec_roundtrip_and_detach() {
        let context = &mut Context::default();

        let data = AlignedVec::from_iter(0, [1u8, 2, 3, 4, 5]);
        let buffer = JsArrayBuffer::from_byte_block(data, context).unwrap();

        assert_eq!(buffer.to_vec(), Some(vec![1u8, 2, 3, 4, 5]));

        buffer.detach(&JsValue::undefined()).unwrap();
        assert_eq!(buffer.to_vec(), None);
    }

    #[test]
    fn array_buffer_to_vec_empty() {
        let context = &mut Context::default();

        let data = AlignedVec::from_iter(0, []);
        let buffer = JsArrayBuffer::from_byte_block(data, context).unwrap();

        assert_eq!(buffer.to_vec(), Some(Vec::new()));
    }
}
