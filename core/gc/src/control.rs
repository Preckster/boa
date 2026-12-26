//! Control of the collector of the calling thread: its threshold, its growth rule, its counters
//! and a shutdown at a moment the caller chooses.
//!
//! Every function here acts on the heap of the thread that calls it, since `boa_gc` has one heap
//! per thread. None of them may be called from code that the collector itself runs (a
//! [`Finalize::finalize`][crate::Finalize::finalize], a [`Trace`][crate::Trace] method, or the
//! `Drop` of a value that the collector is freeing): the collector has the heap borrowed there,
//! and the call panics, as [`force_collect`][crate::force_collect] does in the same place.
//!
//! As long as none of the functions that change something is called ([`set_threshold`],
//! [`set_growth`], [`shutdown`]), this module changes nothing in what the collector does.
//!
//! This file belongs to the topic `collector-control` of the Preckster fork of Boa (see
//! `PRECK.md`). It is not part of Boa 0.22.0.

use std::cell::Cell;

use crate::{BOA_GC, Collector};

// Whether the growth rule is switched off on this thread. It is a thread-local of its own, not a
// field of the collector's configuration, so that the configuration and its default stay as Boa
// has them. It has no destructor, so it can be read at any time in the life of the thread.
thread_local!(static GROWTH_OFF: Cell<bool> = const { Cell::new(false) });

/// Returns the threshold of the calling thread's heap, in bytes.
///
/// An allocation runs a collection first when more bytes than this are allocated. It starts at
/// `16 MiB`, and the growth rule (see [`set_growth`]) moves it.
#[must_use]
pub fn threshold() -> usize {
    BOA_GC.with(|current| current.borrow().config.threshold)
}

/// Sets the threshold of the calling thread's heap, in bytes.
///
/// From the next allocation on, a collection runs first whenever more than `bytes` bytes are
/// allocated. No collection runs in this call.
///
/// While the growth rule is on (see [`set_growth`]), every collection that the allocator starts
/// replaces the threshold that was set here.
///
/// With a threshold of 0 and the growth rule off, every allocation runs a collection first,
/// except an allocation into an empty heap, where there is nothing to collect.
pub fn set_threshold(bytes: usize) {
    BOA_GC.with(|current| current.borrow_mut().config.threshold = bytes);
}

/// Returns `true` if the growth rule is on for the calling thread's heap, as it is at the start.
#[must_use]
pub fn growth() -> bool {
    GROWTH_OFF.with(|off| !off.get())
}

/// Switches the growth rule of the calling thread's heap on or off. It is on at the start.
///
/// The growth rule is what the allocator does after a collection that it started itself: the
/// threshold becomes three times the bytes that are still allocated, but at most `64 MiB` more
/// than them, and at least `16 MiB`. So it can also come down. With the rule off, the threshold
/// stays what it is, whatever a collection frees.
///
/// **The bound on garbage that follows:** the collector's count of a heap, together with what
/// was allocated outside it since the last collection and reported
/// ([`external_memory::allocated`][crate::external_memory::allocated], and the text of
/// strings), never goes above `16 MiB`, or `64 MiB` more than what the last collection that the
/// allocator started left alive, whichever is larger, plus what is allocated between two
/// allocations of the heap. The sizes reported are about those asked from the system. Memory
/// that is neither counted nor reported is not in the bound (the topic's row in `PRECK.md` says
/// what that is).
///
/// With the rule off and more than the threshold still alive, every allocation runs a collection
/// of the whole heap. A test mode that collects at every allocation wants exactly that; a
/// program with a large heap comes to a standstill, so the threshold has to be set to match.
///
/// Switching the rule back on does not bring an earlier threshold back.
pub fn set_growth(on: bool) {
    GROWTH_OFF.with(|off| off.set(!on));
}

/// Returns the bytes that are allocated in the calling thread's heap, as the collector counts
/// them: the sizes of the allocations of [`Gc`][crate::Gc] and of
/// [`Ephemeron`][crate::Ephemeron] (which [`WeakGc`][crate::WeakGc] is made of), headers
/// included. What a value owns outside its allocation, such as the buffer of a `Vec`, is not
/// counted, unless [`external_memory::add`][crate::external_memory::add] has put it in.
///
/// This is the number that is compared with the threshold.
#[must_use]
pub fn bytes_allocated() -> usize {
    BOA_GC.with(|current| current.borrow().runtime.bytes_allocated)
}

/// Returns the number of collections that have run on the calling thread since it started,
/// those of [`force_collect`][crate::force_collect] included.
#[must_use]
pub fn collections() -> usize {
    BOA_GC.with(|current| current.borrow().runtime.collections)
}

/// Returns the number of allocations in the calling thread's heap that have not been freed:
/// those of [`Gc`][crate::Gc] and those of [`Ephemeron`][crate::Ephemeron] (one for each
/// [`WeakGc::new`][crate::WeakGc::new]). These are the allocations that [`bytes_allocated`]
/// counts.
///
/// An allocation that nothing refers to any more is counted until a collection frees it.
#[must_use]
pub fn live_allocations() -> usize {
    BOA_GC.with(|current| {
        let gc = current.borrow();
        gc.strongs.len() + gc.weaks.len()
    })
}

/// Frees everything in the calling thread's heap now, as the end of the thread would: every
/// value is dropped, whether something still refers to it or not, and no
/// [`Finalize::finalize`][crate::Finalize::finalize] is run.
///
/// Afterwards the heap is empty and can be used again: [`bytes_allocated`] and
/// [`live_allocations`] are 0, and allocating works as in a new thread. The threshold, the growth
/// rule and the count of collections stay as they are. Bytes of
/// [`external_memory`][crate::external_memory] that are still held stay in the count too: with
/// them, [`bytes_allocated`] is their number, not 0.
///
/// Boa frees the heap when the thread ends, from the destructor of a thread-local, at a point
/// among the thread's other destructors that the standard library does not promise. A value
/// whose `Drop` uses another thread-local may find it already destroyed there. This function
/// lets the thread do the same work earlier, while all its thread-locals are alive; the
/// destructor then finds an empty heap.
///
/// While the values are dropped, [`finalizer_safe`][crate::finalizer_safe] returns `false`, as it
/// does while a collection frees values, and a `Drop` must not call into `boa_gc` (see the
/// [module documentation][self]).
///
/// # Safety
///
/// No handle to this thread's heap may be alive outside the heap when this is called: every
/// [`Gc`][crate::Gc], [`GcErased`][crate::GcErased], [`WeakGc`][crate::WeakGc],
/// [`Ephemeron`][crate::Ephemeron] and [`WeakMap`][crate::WeakMap] that was made on this thread,
/// and anything that holds one, has been dropped or forgotten, or is owned by a value in the
/// heap. A handle that is still alive outside the heap points to freed memory after the call, and
/// using it in any way is undefined behaviour, dropping it included.
///
/// Handles inside values of the heap are fine, also those that their owner's
/// [`Trace`][crate::Trace] does not report: they are dropped with their owner, before any of the
/// heap's memory is freed.
pub unsafe fn shutdown() {
    BOA_GC.with(|current| {
        let mut gc = current.borrow_mut();

        Collector::dump(&mut gc);

        // `dump` empties the lists but leaves the count as it was, because nothing reads it
        // after the heap is dropped. Here the heap goes on being used.
        gc.runtime.bytes_allocated = 0;
        crate::external_memory::count_after_shutdown(&mut gc);
    });
}

#[cfg(test)]
mod baseline;
