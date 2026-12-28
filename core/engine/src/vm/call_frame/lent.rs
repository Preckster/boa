//! SPIKE (#2245, not for merging): a field of a call frame that is either the frame's own or a bitwise copy of
//! the same field of the function object that the frame runs.
//!
//! A copy that is lent was made without counting a reference: no `Gc` count goes up when the frame is made,
//! and none goes down when it is dropped. That is sound only while the function object keeps the original:
//!
//! - The function object is the value in the frame's slot `fp + 1`, which is counted and is not written while
//!   the frame lives, so the object outlives the frame.
//! - The object's fields that are lent (`code`, `realm`, `script_or_module`, `environments`) are not replaced
//!   after its first call: only `finished_code` replaces `code`, and it runs before the frame is made.
//! - A lent copy is never moved into the collector's heap: [`CallFrame::duplicate`](super::CallFrame::duplicate),
//!   which generators and `await` use, makes owned copies, and only frames of functions that are neither
//!   generators nor async are made with lent fields. Should one get there all the same, it does not count
//!   itself as a reference from the heap ([`Trace::trace_non_roots`] skips it).
//!
//! Writing to a lent field ([`Lent::get_mut`], [`Lent::set`]) makes it the frame's own first.

use std::{fmt, mem::ManuallyDrop, ops::Deref};

use boa_gc::{Finalize, Trace, Tracer};

/// A value that a call frame owns, or borrows from the function object that it runs.
pub(crate) struct Lent<T: Clone> {
    value: ManuallyDrop<T>,
    lent: bool,
}

impl<T: Clone> Lent<T> {
    /// A value of the frame's own.
    #[inline]
    pub(crate) fn owned(value: T) -> Self {
        Self {
            value: ManuallyDrop::new(value),
            lent: false,
        }
    }

    /// A copy of `value` that counts no reference.
    ///
    /// # Safety
    ///
    /// `value` must stay where it is, unchanged, as long as the result and every bitwise copy of it lives; see
    /// the module's documentation.
    #[inline]
    pub(crate) unsafe fn lent(value: &T) -> Self {
        Self {
            // SAFETY: The caller keeps the original alive and unchanged; this copy is never dropped.
            value: ManuallyDrop::new(unsafe { std::ptr::read(value) }),
            lent: true,
        }
    }

    /// The value, to be changed: made the frame's own first.
    #[inline]
    pub(crate) fn get_mut(&mut self) -> &mut T {
        if self.lent {
            self.make_owned();
        }
        &mut self.value
    }

    #[cold]
    #[inline(never)]
    fn make_owned(&mut self) {
        let value = T::clone(&self.value);
        // The lent copy is forgotten, not dropped.
        self.value = ManuallyDrop::new(value);
        self.lent = false;
    }

    /// Replaces the value with one of the frame's own.
    #[inline]
    pub(crate) fn set(&mut self, value: T) {
        *self = Self::owned(value);
    }

    /// A counted copy of the value.
    #[inline]
    pub(crate) fn cloned(&self) -> T {
        T::clone(&self.value)
    }
}

impl<T: Clone> Deref for Lent<T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T: Clone> Drop for Lent<T> {
    #[inline]
    fn drop(&mut self) {
        if !self.lent {
            // SAFETY: An owned value is dropped once, here.
            unsafe { ManuallyDrop::drop(&mut self.value) }
        }
    }
}

impl<T: Clone> Clone for Lent<T> {
    #[inline]
    fn clone(&self) -> Self {
        Self::owned(self.cloned())
    }
}

impl<T: Clone + Default> Default for Lent<T> {
    fn default() -> Self {
        Self::owned(T::default())
    }
}

impl<T: Clone + fmt::Debug> fmt::Debug for Lent<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        T::fmt(&self.value, f)
    }
}

impl<T: Clone + fmt::Display> fmt::Display for Lent<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        T::fmt(&self.value, f)
    }
}

impl<T: Clone> Finalize for Lent<T> {}

// SAFETY: An owned value is traced as itself. A lent one marks what it points to, which is harmless, and is
// not counted as a reference from the heap, since it holds no count.
unsafe impl<T: Clone + Trace> Trace for Lent<T> {
    #[inline]
    unsafe fn trace(&self, tracer: &mut Tracer) {
        // SAFETY: As for `T`.
        unsafe { T::trace(&self.value, tracer) }
    }

    #[inline]
    unsafe fn trace_non_roots(&self) {
        if !self.lent {
            // SAFETY: As for `T`.
            unsafe { T::trace_non_roots(&self.value) }
        }
    }

    #[inline]
    fn run_finalizer(&self) {
        Finalize::finalize(self);
        if !self.lent {
            T::run_finalizer(&self.value);
        }
    }
}
