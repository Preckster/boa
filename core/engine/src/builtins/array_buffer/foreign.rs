//! The data block of an `ArrayBuffer`: bytes that Boa owns, or bytes that the host lends it.

use std::{
    fmt,
    ops::{Deref, DerefMut},
    ptr::NonNull,
};

use super::AlignedVec;
use crate::{Context, JsResult, JsValue};

/// How the host resizes a resizable buffer over its memory, the `HostResizeArrayBuffer` of the
/// standard: it is called by `ArrayBuffer.prototype.resize` with the buffer's detach key, the new
/// length in bytes (at most the buffer's maximum) and the context. No borrow of the buffer is held,
/// so the host can grow its memory and then give the new length with
/// [`JsArrayBuffer::set_foreign_len`](crate::object::builtins::JsArrayBuffer::set_foreign_len).
/// An error is thrown to the script.
///
/// It is a function pointer and holds nothing: what it has to know, it finds through the key, which
/// the collector follows.
pub type HostResize = fn(&JsValue, u64, &mut Context) -> JsResult<()>;

/// The `[[ArrayBufferData]]` of an `ArrayBuffer` that is not detached.
#[derive(Debug)]
pub(crate) enum Block {
    Owned(AlignedVec<u8>),
    Foreign(ForeignBlock),
}

impl Block {
    /// The bytes as a vector that Boa owns. Bytes of the host are copied, and then given back to it.
    pub(crate) fn into_vec(self) -> AlignedVec<u8> {
        match self {
            Self::Owned(vec) => vec,
            Self::Foreign(foreign) => {
                let vec = AlignedVec::from_slice(64, &foreign);
                boa_gc::external_memory::allocated(vec.capacity());
                vec
            }
        }
    }

    /// How many of the bytes Boa has allocated, and told the collector of.
    pub(crate) fn owned_len(&self) -> usize {
        match self {
            Self::Owned(vec) => vec.len(),
            Self::Foreign(_) => 0,
        }
    }

    /// As [`Self::into_vec`], with room for `len` bytes. If there is not the memory for that, the
    /// block comes back as it was: bytes of the host are not given back to it.
    pub(crate) fn try_into_vec(self, len: usize) -> Result<AlignedVec<u8>, Self> {
        match self {
            Self::Owned(mut vec) => match vec.try_reserve_exact(len.saturating_sub(vec.len())) {
                Ok(()) => Ok(vec),
                Err(_) => Err(Self::Owned(vec)),
            },
            Self::Foreign(foreign) => {
                let mut vec = AlignedVec::new(64);
                if vec.try_reserve_exact(len).is_err() {
                    return Err(Self::Foreign(foreign));
                }
                vec.extend_from_slice(&foreign[..len.min(foreign.len())]);
                Ok(vec)
            }
        }
    }

    /// The vector, for a resize. Bytes of the host cannot be resized.
    pub(crate) fn vec_mut(&mut self) -> Option<&mut AlignedVec<u8>> {
        match self {
            Self::Owned(vec) => Some(vec),
            Self::Foreign(_) => None,
        }
    }
}

/// A copy of a block is always owned: there is one owner of the host's bytes.
impl Clone for Block {
    fn clone(&self) -> Self {
        Self::Owned(AlignedVec::from_slice(64, self))
    }
}

impl Deref for Block {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::Owned(vec) => vec,
            Self::Foreign(foreign) => foreign,
        }
    }
}

impl DerefMut for Block {
    fn deref_mut(&mut self) -> &mut [u8] {
        match self {
            Self::Owned(vec) => vec,
            Self::Foreign(foreign) => foreign,
        }
    }
}

/// Bytes that the host lends to an `ArrayBuffer`. Dropping the block gives them back.
pub(crate) struct ForeignBlock {
    start: NonNull<u8>,
    len: usize,
    release: Option<Box<dyn FnOnce()>>,
    /// `Some` for a resizable buffer.
    resize: Option<HostResize>,
}

impl ForeignBlock {
    /// # Safety
    /// As for [`JsArrayBuffer::from_foreign`](crate::object::builtins::JsArrayBuffer::from_foreign).
    pub(crate) unsafe fn new(start: NonNull<u8>, len: usize, release: Box<dyn FnOnce()>) -> Self {
        Self {
            start,
            len,
            release: Some(release),
            resize: None,
        }
    }

    /// Lets script resize the buffer, through the host.
    pub(crate) fn set_host_resize(&mut self, resize: HostResize) {
        self.resize = Some(resize);
    }

    pub(crate) fn host_resize(&self) -> Option<HostResize> {
        self.resize
    }

    /// # Safety
    /// As for
    /// [`JsArrayBuffer::set_foreign_len`](crate::object::builtins::JsArrayBuffer::set_foreign_len).
    pub(crate) unsafe fn set_len(&mut self, len: usize) {
        self.len = len;
    }
}

impl Deref for ForeignBlock {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        // SAFETY: the caller of `new` promised that the bytes are valid until `release` runs, which is
        // when `self` is dropped, and the slice cannot outlive `self`.
        unsafe { std::slice::from_raw_parts(self.start.as_ptr(), self.len) }
    }
}

impl DerefMut for ForeignBlock {
    fn deref_mut(&mut self) -> &mut [u8] {
        // SAFETY: as for `deref`; the caller of `new` also promised that nothing else reads or writes
        // the bytes while a borrow of the buffer is held or a built-in works on them, and `&mut self`
        // makes this the only slice of the engine.
        unsafe { std::slice::from_raw_parts_mut(self.start.as_ptr(), self.len) }
    }
}

impl Drop for ForeignBlock {
    fn drop(&mut self) {
        if let Some(release) = self.release.take() {
            release();
        }
    }
}

impl fmt::Debug for ForeignBlock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ForeignBlock")
            .field("len", &self.len)
            .finish_non_exhaustive()
    }
}
