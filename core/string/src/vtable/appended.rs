//! A long string made by appending: its characters lie at the start of a buffer
//! that may have room behind them, which the next append fills. So a string
//! built piece by piece takes time in line with its length, not with the square
//! of it.
//!
//! Several strings of different lengths can read one buffer. What is written
//! there never changes and the buffer never moves, so each of them stays as it
//! is. No string holds another: there is no chain to walk or to drop.

use crate::iter::CodePointsIter;
use crate::vtable::JsStringVTable;
use crate::{JsStr, JsStrVariant, JsString, JsStringKind};
use std::cell::Cell;
use std::mem::ManuallyDrop;
use std::process::abort;
use std::ptr::{self, NonNull};
use std::rc::Rc;

/// A shorter result of an append is an ordinary string: copying it costs little,
/// and short strings stay as they were.
pub(crate) const MIN_APPENDED_LEN: usize = 1024;

/// An allocation for `cap` code units, filled from the front.
struct Room<T> {
    data: NonNull<T>,
    cap: usize,
    /// How many code units are written. A string that ends here may write behind
    /// itself; `usize::MAX` once a longer buffer took over, so that none may.
    used: Cell<usize>,
}

impl<T: Copy> Room<T> {
    fn new(cap: usize) -> Self {
        let mut vec = ManuallyDrop::new(Vec::<T>::with_capacity(cap));
        let cap = vec.capacity();
        crate::count_text(cap * size_of::<T>());
        // SAFETY: the pointer of a `Vec` is never null.
        let data = unsafe { NonNull::new_unchecked(vec.as_mut_ptr()) };
        Self {
            data,
            cap,
            used: Cell::new(0),
        }
    }

    /// Where the next `len` code units go. They count as written from now on.
    fn claim(&self, len: usize) -> *mut T {
        let start = self.used.get();
        assert!(start <= self.cap && len <= self.cap - start);
        self.used.set(start + len);
        // SAFETY: `start` is not past the end of the allocation.
        unsafe { self.data.as_ptr().add(start) }
    }

    fn push(&self, units: &[T]) {
        let to = self.claim(units.len());
        // SAFETY: `claim` gave room for this many. No string reads there yet, so
        // `units`, even if it is text of this buffer, does not overlap it.
        unsafe { ptr::copy_nonoverlapping(units.as_ptr(), to, units.len()) }
    }

    /// The first `len` code units.
    ///
    /// # Safety
    /// They must be written.
    unsafe fn first(&self, len: usize) -> &[T] {
        // SAFETY: the caller's promise; written code units never change.
        unsafe { std::slice::from_raw_parts(self.data.as_ptr(), len) }
    }
}

impl<T> Drop for Room<T> {
    fn drop(&mut self) {
        crate::count_freed_text(self.cap * size_of::<T>());
        // SAFETY: `data` and `cap` are those of a `Vec` that was not dropped.
        // A length of 0 is right for any capacity.
        drop(unsafe { Vec::from_raw_parts(self.data.as_ptr(), 0, self.cap) });
    }
}

enum Buffer {
    Latin1(Room<u8>),
    Utf16(Room<u16>),
}

impl Buffer {
    fn used(&self) -> &Cell<usize> {
        match self {
            Self::Latin1(room) => &room.used,
            Self::Utf16(room) => &room.used,
        }
    }

    const fn cap(&self) -> usize {
        match self {
            Self::Latin1(room) => room.cap,
            Self::Utf16(room) => room.cap,
        }
    }

    /// Whether `text` can be written into this buffer, room aside.
    const fn takes(&self, text: JsStr<'_>) -> bool {
        matches!(self, Self::Utf16(_)) || text.is_latin1()
    }

    /// Writes `text` behind what is there. The buffer [takes](Self::takes) it and
    /// has room for it.
    fn push(&self, text: JsStr<'_>) {
        match (self, text.variant()) {
            (Self::Latin1(room), JsStrVariant::Latin1(units)) => room.push(units),
            (Self::Utf16(room), JsStrVariant::Utf16(units)) => room.push(units),
            (Self::Utf16(room), JsStrVariant::Latin1(units)) => {
                let to = room.claim(units.len());
                for (i, &unit) in units.iter().enumerate() {
                    // SAFETY: `claim` gave room for `units.len()` code units.
                    unsafe { to.add(i).write(u16::from(unit)) }
                }
            }
            (Self::Latin1(_), JsStrVariant::Utf16(_)) => {
                unreachable!("a Latin-1 buffer does not take UTF-16")
            }
        }
    }
}

/// A string that reads the start of a [`Buffer`].
#[repr(C)]
pub(crate) struct AppendedString {
    /// Embedded `VTable` - must be the first field for vtable dispatch.
    vtable: JsStringVTable,
    buffer: Rc<Buffer>,
    refcount: Cell<usize>,
}

impl AppendedString {
    /// The string of the first `len` code units of `buffer`, which are written.
    fn string(buffer: Rc<Buffer>, len: usize) -> JsString {
        let string = Box::new(Self {
            vtable: JsStringVTable {
                clone: appended_clone,
                drop: appended_drop,
                as_str: appended_as_str,
                code_points: appended_code_points,
                refcount: appended_refcount,
                len,
                kind: JsStringKind::Appended,
            },
            buffer,
            refcount: Cell::new(1),
        });
        crate::count_text(size_of::<Self>());

        JsString {
            ptr: NonNull::from(Box::leak(string)).cast(),
        }
    }

    /// `x` followed by `y`, `len` code units in all.
    ///
    /// If `x` ends where its buffer is filled to and there is room, `y` is
    /// written there. Else both are copied into a new buffer. It has room for as
    /// much again only if `x` itself was the last thing written to its buffer,
    /// that is, if a string that was appended to is appended to again. So one
    /// append takes no memory in advance, and no string keeps a buffer more than
    /// twice its own length.
    pub(crate) fn append(x: &JsString, y: JsStr<'_>, len: usize) -> JsString {
        debug_assert_eq!(x.len() + y.len(), len);
        let last = if x.kind() == JsStringKind::Appended {
            // SAFETY: Just verified the kind.
            let this: &Self = unsafe { x.as_inner() };
            Some(&this.buffer).filter(|buffer| buffer.used().get() == x.len())
        } else {
            None
        };

        if let Some(buffer) = last
            && buffer.takes(y)
            && len <= buffer.cap()
        {
            buffer.push(y);
            return Self::string(Rc::clone(buffer), len);
        }

        let cap = match last {
            Some(full) => {
                full.used().set(usize::MAX);
                len.saturating_mul(2).min(JsString::MAX_LEN).max(len)
            }
            None => len,
        };
        let x = x.as_str();
        let buffer = if x.is_latin1() && y.is_latin1() {
            Buffer::Latin1(Room::new(cap))
        } else {
            Buffer::Utf16(Room::new(cap))
        };
        buffer.push(x);
        buffer.push(y);

        Self::string(Rc::new(buffer), len)
    }
}

#[inline]
fn appended_clone(vtable: NonNull<JsStringVTable>) -> JsString {
    // SAFETY: This is part of the correct vtable which is validated on construction.
    let this: &AppendedString = unsafe { vtable.cast().as_ref() };
    let Some(strong) = this.refcount.get().checked_add(1) else {
        abort();
    };
    this.refcount.set(strong);
    // SAFETY: validated the string outside this function.
    unsafe { JsString::from_ptr(vtable) }
}

#[inline]
fn appended_drop(vtable: NonNull<JsStringVTable>) {
    // SAFETY: This is part of the correct vtable which is validated on construction.
    let this: &AppendedString = unsafe { vtable.cast().as_ref() };
    let Some(new) = this.refcount.get().checked_sub(1) else {
        abort();
    };
    this.refcount.set(new);
    if new != 0 {
        return;
    }

    crate::count_freed_text(size_of::<AppendedString>());

    // SAFETY: This is the last reference to what `AppendedString::string` leaked.
    unsafe {
        drop(Box::from_raw(vtable.cast::<AppendedString>().as_ptr()));
    }
}

#[inline]
fn appended_as_str(vtable: NonNull<JsStringVTable>) -> JsStr<'static> {
    // SAFETY: This is part of the correct vtable which is validated on construction.
    let this: &AppendedString = unsafe { vtable.cast().as_ref() };
    let len = this.vtable.len;
    let text = match &*this.buffer {
        // SAFETY: the first `len` code units were written before this string was
        // made.
        Buffer::Latin1(room) => JsStr::latin1(unsafe { room.first(len) }),
        // SAFETY: as above.
        Buffer::Utf16(room) => JsStr::utf16(unsafe { room.first(len) }),
    };
    // SAFETY: the buffer lives as long as this string, and the `JsString` API
    // ties the result to the string.
    unsafe { text.as_static() }
}

#[inline]
fn appended_code_points(vtable: NonNull<JsStringVTable>) -> CodePointsIter<'static> {
    CodePointsIter::new(appended_as_str(vtable))
}

/// `VTable` function for refcount, need to return an `Option<usize>`.
#[inline]
#[allow(clippy::unnecessary_wraps)]
fn appended_refcount(vtable: NonNull<JsStringVTable>) -> Option<usize> {
    // SAFETY: This is part of the correct vtable which is validated on construction.
    let this: &AppendedString = unsafe { vtable.cast().as_ref() };
    Some(this.refcount.get())
}
