use crate::iter::CodePointsIter;
use crate::vtable::JsStringVTable;
use crate::{JsStr, JsString, JsStringKind};
use std::cell::Cell;
use std::process::abort;
use std::ptr::NonNull;

/// Every slice of a text of at most this many code units shares its characters.
pub(crate) const ALWAYS_SHARED_LEN: usize = 1024;

/// A slice of a longer text shares its characters only if it is at least this
/// fraction (one in so many) of that text; a smaller slice is a copy.
pub(crate) const SHARED_FRACTION: usize = 8;

/// Whether a slice of `len` code units keeps the text of `owner_len` code units
/// that it is cut from, instead of copying its part.
///
/// This bounds what a slice keeps alive: at most [`ALWAYS_SHARED_LEN`] code units,
/// or about [`SHARED_FRACTION`] times its own length. It also keeps the work of
/// cutting a long text piece by piece linear: the rest of a text is only copied
/// when it has become [`SHARED_FRACTION`] times shorter.
#[inline]
pub(crate) const fn is_shared(owner_len: usize, len: usize) -> bool {
    owner_len <= ALWAYS_SHARED_LEN || len >= owner_len / SHARED_FRACTION
}

/// A slice of an existing string.
#[repr(C)]
pub(crate) struct SliceString {
    /// Embedded `VTable` - must be the first field for vtable dispatch.
    vtable: JsStringVTable,
    // Keep this for refcounting the original string. It is never a slice itself:
    // a chain of slices would be dropped recursively and overflow the stack.
    owned: JsString,
    // Pointer to the data itself. This is guaranteed to be safe as long as `owned` is
    // owned.
    inner: JsStr<'static>,
    // Refcount for this string as we need to clone/drop it as well.
    refcount: Cell<usize>,
}

impl SliceString {
    /// Create a new slice string given its members.
    ///
    /// `owned` must be the text that owns the characters ([`Self::owner_of`]).
    ///
    /// # Safety
    /// The caller is responsible for ensuring start and end are safe (`start` <= `end`,
    /// `start` >= 0, `end` <= `owned.len()`).
    #[inline]
    #[must_use]
    pub(crate) unsafe fn new(owned: &JsString, inner: JsStr<'_>) -> Self {
        debug_assert_ne!(owned.kind(), JsStringKind::Slice);
        SliceString {
            vtable: JsStringVTable {
                clone: slice_clone,
                drop: slice_drop,
                as_str: slice_as_str,
                code_points: slice_code_points,
                refcount: slice_refcount,
                len: inner.len(),
                kind: JsStringKind::Slice,
            },
            owned: owned.clone(),
            // SAFETY: this inner's lifetime is tied to the owned string above.
            inner: unsafe { inner.as_static() },
            refcount: Cell::new(1),
        }
    }

    /// Returns the string that owns the characters of `data`: the one that `data`
    /// was cut from if it is a slice, else `data` itself.
    #[inline]
    #[must_use]
    pub(crate) fn owner_of(data: &JsString) -> &JsString {
        if data.kind() == JsStringKind::Slice {
            // SAFETY: Just verified the kind.
            let slice: &SliceString = unsafe { data.as_inner() };
            &slice.owned
        } else {
            data
        }
    }

    /// Returns the owned string as a const reference.
    #[inline]
    #[must_use]
    pub(crate) fn owned(&self) -> &JsString {
        &self.owned
    }
}

#[inline]
pub(super) fn slice_clone(vtable: NonNull<JsStringVTable>) -> JsString {
    // SAFETY: This is part of the correct vtable which is validated on construction.
    let this: &SliceString = unsafe { vtable.cast().as_ref() };
    let Some(strong) = this.refcount.get().checked_add(1) else {
        abort();
    };
    this.refcount.set(strong);
    // SAFETY: validated the string outside this function.
    unsafe { JsString::from_ptr(vtable) }
}

#[inline]
fn slice_drop(vtable: NonNull<JsStringVTable>) {
    // SAFETY: This is part of the correct vtable which is validated on construction.
    let this: &SliceString = unsafe { vtable.cast().as_ref() };
    let Some(new) = this.refcount.get().checked_sub(1) else {
        abort();
    };
    this.refcount.set(new);
    if new != 0 {
        return;
    }

    crate::count_freed_text(size_of::<SliceString>());

    // SAFETY: This is the last reference, so we can deallocate.
    // The vtable pointer is actually pointing to a SliceString, so cast it correctly.
    unsafe {
        drop(Box::from_raw(vtable.cast::<SliceString>().as_ptr()));
    }
}

#[inline]
fn slice_as_str(vtable: NonNull<JsStringVTable>) -> JsStr<'static> {
    // SAFETY: This is part of the correct vtable which is validated on construction.
    let this: &SliceString = unsafe { vtable.cast().as_ref() };
    this.inner
}

#[inline]
fn slice_code_points(vtable: NonNull<JsStringVTable>) -> CodePointsIter<'static> {
    CodePointsIter::new(slice_as_str(vtable))
}

/// `VTable` function for refcount, need to return an `Option<usize>`.
#[inline]
#[allow(clippy::unnecessary_wraps)]
fn slice_refcount(vtable: NonNull<JsStringVTable>) -> Option<usize> {
    // SAFETY: This is part of the correct vtable which is validated on construction.
    let this: &SliceString = unsafe { vtable.cast().as_ref() };
    Some(this.refcount.get())
}
