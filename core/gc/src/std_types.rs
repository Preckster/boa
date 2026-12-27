//! `Trace` and `Finalize` for more types of the standard library: the shared owners `Rc<T>` and
//! `Arc<T>`, `RefCell<T>`, `Duration`, `Range<u64>` and `JoinHandle<()>`; and, with the feature
//! `crossbeam-channel`, crossbeam's `Sender<T>`.
//!
//! This file belongs to the topic `gc-std-types` of the Preckster fork of Boa (see `PRECK.md`).
//! The change to `Cell<T>` that goes with it (it no longer asks for `T: Default`) is in
//! `trace.rs`.
//!
//! # The rule for a shared owner
//!
//! The collector counts, for each allocation, the handles (`Gc`) that exist (`ref_count`) and the
//! ones that it finds inside the heap while it traces (`non_root_count`); an allocation with more
//! handles than it found is held from outside, and is a root. A handle that is held once, inside
//! something that two heap objects share, is found twice, and then the count says that no one
//! outside holds it, although a third owner of the shared thing may be on the stack. The collector
//! frees the allocation while that owner still has the handle: a use after free.
//!
//! So `Rc<T>` and `Arc<T>` report what they hold **only while the pointer is the only owner**
//! (`strong_count` is 1):
//!
//! - **Sole owner**: the pointer is part of the one object that holds it. `trace`,
//!   `trace_non_roots` and `run_finalizer` go into `T`, as for a `Box<T>`. A cycle that runs
//!   through it is found and freed.
//! - **Shared**: nothing is reported. The handles inside are counted as held from outside, and
//!   their allocations stay alive for as long as the shared owner does. Nothing is freed that
//!   anyone can still reach; what is lost is that a cycle through a shared owner is not freed
//!   while the owner is shared. When the owners of a shared pointer all die in one collection,
//!   the sweep drops the last of them and with it the handles inside, which give their counts
//!   back, so a later collection frees their allocations.
//!
//! The count cannot change while a collection marks: no code of the program runs between the
//! phases, except `Finalize::finalize` of unreachable objects, after which the handles in the
//! dead values are counted again. A `Weak` that is upgraded on the stack counts as an owner.
//!
//! `RefCell<T>` reports what it holds unless it is borrowed mutably at that moment, as `GcRefCell`
//! does. Handles inside a cell that is borrowed mutably are not found, so they count as held from
//! outside for that collection.

use std::{cell::RefCell, ops::Range, rc::Rc, sync::Arc, thread::JoinHandle, time::Duration};

use crate::{Finalize, Trace, Tracer, empty_trace};

macro_rules! empty_trace_types {
    ($($T:ty),*) => {
        $(
            impl Finalize for $T {
                crate::empty_finalize!();
            }

            // SAFETY: The type holds no handle to the heap.
            unsafe impl Trace for $T { empty_trace!(); }
        )*
    }
}

empty_trace_types![Duration, Range<u64>, JoinHandle<()>];

macro_rules! shared_owner_trace {
    ($owner:ident) => {
        impl<T: Trace + ?Sized> Finalize for $owner<T> {
            crate::empty_finalize!();
        }

        // SAFETY: The contents are reported when this pointer is the only owner, and not otherwise,
        // by the rule at the top of this file, so that a handle inside is found once at most.
        unsafe impl<T: Trace + ?Sized> Trace for $owner<T> {
            #[inline]
            unsafe fn trace(&self, tracer: &mut Tracer) {
                if $owner::strong_count(self) == 1 {
                    // SAFETY: The implementor must ensure that `trace` is correctly implemented.
                    unsafe {
                        Trace::trace(&**self, tracer);
                    }
                }
            }

            #[inline]
            unsafe fn trace_non_roots(&self) {
                if $owner::strong_count(self) == 1 {
                    // SAFETY: The implementor must ensure that `trace_non_roots` is correctly implemented.
                    unsafe {
                        Trace::trace_non_roots(&**self);
                    }
                }
            }

            #[inline]
            fn run_finalizer(&self) {
                crate::finalize_one(self);
                if $owner::strong_count(self) == 1 {
                    Trace::run_finalizer(&**self);
                }
            }
        }
    };
}

shared_owner_trace!(Rc);
shared_owner_trace!(Arc);

impl<T: Trace + ?Sized> Finalize for RefCell<T> {
    crate::empty_finalize!();
}

// SAFETY: The contents are reported unless the cell is borrowed mutably, and the same cell gives
// the same answer in every phase of a collection, because nothing runs between them that could
// borrow it. `try_borrow_unguarded` gives a reference that no borrow guards: it lives for the
// call of one method of `Trace`, in which nothing borrows the cell.
unsafe impl<T: Trace + ?Sized> Trace for RefCell<T> {
    #[inline]
    unsafe fn trace(&self, tracer: &mut Tracer) {
        // SAFETY: Please see the note above.
        if let Ok(contents) = unsafe { self.try_borrow_unguarded() } {
            // SAFETY: The implementor must ensure that `trace` is correctly implemented.
            unsafe {
                Trace::trace(contents, tracer);
            }
        }
    }

    #[inline]
    unsafe fn trace_non_roots(&self) {
        // SAFETY: Please see the note above.
        if let Ok(contents) = unsafe { self.try_borrow_unguarded() } {
            // SAFETY: The implementor must ensure that `trace_non_roots` is correctly implemented.
            unsafe {
                Trace::trace_non_roots(contents);
            }
        }
    }

    #[inline]
    fn run_finalizer(&self) {
        crate::finalize_one(self);
        // SAFETY: Please see the note above.
        if let Ok(contents) = unsafe { self.try_borrow_unguarded() } {
            Trace::run_finalizer(contents);
        }
    }
}

#[cfg(feature = "crossbeam-channel")]
mod crossbeam_channel_trace {
    use crate::{Finalize, Trace, empty_trace};

    impl<T> Finalize for crossbeam_channel::Sender<T> {
        crate::empty_finalize!();
    }

    // SAFETY: A sender holds no handle to the heap. The messages that wait in the channel are not
    // reported (they belong to the channel and not to the sender): a message that holds a `Gc`
    // keeps what it points to alive, as any handle outside the heap does, and is not found by the
    // collector as a cycle.
    unsafe impl<T> Trace for crossbeam_channel::Sender<T> {
        empty_trace!();
    }
}
