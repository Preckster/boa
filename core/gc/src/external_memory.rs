//! Bytes outside the heap that the collector of the calling thread counts as if they were
//! allocated in it.
//!
//! The collector counts the sizes of its own allocations, and an allocation runs a collection
//! first when that count is above the threshold. What a value owns outside its allocation (the
//! buffer of a `Vec`, an image, a canvas) is not in the count, so a program that keeps little
//! in the heap and much behind it is collected too rarely. [`add`] puts a number of such bytes
//! into the count, and [`subtract`] takes them out again.
//!
//! The collector knows a sum only: the bytes belong to no allocation. Whoever adds bytes takes
//! the same number back when the memory is freed, usually in the `Drop` of the value that owns
//! it.
//!
//! Every function here acts on the heap of the thread that calls it, since `boa_gc` has one heap
//! per thread. Unlike the functions of [`control`][crate::control], these may be called from code
//! that the collector itself runs (a [`Finalize::finalize`][crate::Finalize::finalize], or the
//! `Drop` of a value that the collector is freeing) and while the thread ends, because that is
//! where a value gives back what it owned. A call made there changes [`bytes`] at once, and the
//! collector's count when the collection ends, before the growth rule looks at it.
//!
//! No collection runs in [`add`] or in [`subtract`]. The next allocation runs one if the count
//! is above the threshold; a program that adds bytes and allocates nothing afterwards has to
//! call [`force_collect`][crate::force_collect] itself.
//!
//! # What a collection does with external bytes
//!
//! Nothing: only their holder can free them. They are in the count before a collection and,
//! unless a value that the collection frees takes them back, after it. The growth rule (see
//! [`control::set_growth`][crate::control::set_growth]) treats them as it treats live values:
//! if more than 70% of the threshold is still counted after a collection that the allocator
//! started, it raises the threshold to the count divided by 70 and multiplied by 100. Boa never
//! lowers the threshold, so it stays there when the bytes are taken back later, until
//! [`control::set_threshold`][crate::control::set_threshold] sets another.
//!
//! With the growth rule off and more external bytes held than the threshold, every allocation
//! runs a collection of the whole heap.
//!
//! As long as neither [`add`] nor [`subtract`] is called, the collector behaves as in Boa
//! 0.22.0.
//!
//! This file belongs to the topic `gc-external-memory` of the Preckster fork of Boa (see
//! `PRECK.md`). It is not part of Boa 0.22.0.

use std::cell::Cell;

use crate::{BOA_GC, BoaGc};

/// The most external bytes that are counted for one thread: the largest size that Rust allows
/// one allocation to have. [`add`] stops there, so that the collector's count cannot overflow.
pub const LIMIT: usize = usize::MAX / 2;

// The external bytes that callers hold on this thread. `add` and `subtract` change it at once,
// wherever they are called.
thread_local!(static HELD: Cell<usize> = const { Cell::new(0) });

// How many of them are in the collector's count of bytes at the moment. It differs from `HELD`
// only between a call that could not reach the heap (the collector was running) and the end of
// that collection.
//
// Neither of the two has a destructor, so both can be used at any time in the life of the
// thread, also while its heap is being destroyed.
thread_local!(static COUNTED: Cell<usize> = const { Cell::new(0) });

/// Adds `bytes` to the bytes that the collector of the calling thread counts (see
/// [`control::bytes_allocated`][crate::control::bytes_allocated]), for memory that is held
/// outside the heap.
///
/// No collection runs in this call. From the next allocation on, a collection runs first
/// whenever the count, with these bytes in it, is above the threshold.
///
/// The bytes stay in the count until [`subtract`] takes them out; freeing the value that the
/// memory belongs to does not do it. At most [`LIMIT`] bytes are counted: what is added beyond
/// that is dropped.
pub fn add(bytes: usize) {
    HELD.with(|held| held.set(held.get().saturating_add(bytes).min(LIMIT)));
    count_if_the_heap_is_free();
}

/// Takes `bytes` out of the bytes that [`add`] has put into the count of the calling thread's
/// collector.
///
/// This saturates at zero: it never takes out more than is in the count from [`add`]. The count
/// therefore never falls below the sizes of the heap's own allocations, whatever is passed.
///
/// No collection runs in this call, and the threshold stays what it is (see the
/// [module documentation][self]).
pub fn subtract(bytes: usize) {
    HELD.with(|held| held.set(held.get().saturating_sub(bytes)));
    count_if_the_heap_is_free();
}

/// Returns the external bytes that are held on the calling thread: what [`add`] has put in and
/// [`subtract`] has not taken out.
#[must_use]
pub fn bytes() -> usize {
    HELD.with(Cell::get)
}

// Brings the collector's count up to date, unless the heap cannot be reached: the collector is
// running and has it borrowed (the call comes from a `Drop` or a finalizer), or the thread is
// ending and the heap is being destroyed. In the first case the collector calls
// `count_after_collection` when it is done; in the second nobody reads the count again.
fn count_if_the_heap_is_free() {
    let _unreachable = BOA_GC.try_with(|current| {
        if let Ok(mut gc) = current.try_borrow_mut() {
            count(&mut gc);
        }
    });
}

// Replaces the external bytes that are in the collector's count by those that are held now.
fn count(gc: &mut BoaGc) {
    let held = HELD.with(Cell::get);
    let counted = COUNTED.with(|counted| counted.replace(held));

    if held != counted {
        // The count is the sizes of the heap's allocations plus `counted`, so the subtraction
        // leaves those sizes. `held` is at most `LIMIT`, half of the address space; the sum
        // could only overflow with the other half full of the heap's allocations.
        debug_assert!(gc.runtime.bytes_allocated >= counted);
        gc.runtime.bytes_allocated = gc
            .runtime
            .bytes_allocated
            .saturating_sub(counted)
            .saturating_add(held);
    }
}

/// Counts what [`add`] and [`subtract`] were asked for while the collector had the heap
/// borrowed. The collector calls this at the end of every collection.
pub(crate) fn count_after_collection(gc: &mut BoaGc) {
    count(gc);
}

/// Puts the external bytes that are still held into a count that
/// [`control::shutdown`][crate::control::shutdown] has just set to 0.
pub(crate) fn count_after_shutdown(gc: &mut BoaGc) {
    COUNTED.with(|counted| counted.set(0));
    count(gc);
}
