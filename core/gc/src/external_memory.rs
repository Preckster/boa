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
//! after a collection that the allocator started, the threshold follows from the whole count.
//! It stays there when the bytes are taken back later, until the next such collection, or until
//! [`control::set_threshold`][crate::control::set_threshold] sets another.
//!
//! With the growth rule off and more external bytes held than the threshold, every allocation
//! runs a collection of the whole heap.
//!
//! As long as neither [`add`] nor [`subtract`] is called, they change nothing in what the
//! collector does.
//!
//! # Memory that is only reported when it is allocated
//!
//! Where nobody can easily say when memory is freed, [`allocated`] reports the allocation alone.
//! Those bytes are no part of [`control::bytes_allocated`][crate::control::bytes_allocated].
//! With the growth rule on, the allocator adds what was reported since the last collection to the
//! count when it compares it with the threshold, and every full collection starts again from zero.
//! A young collection keeps the part that its survivors are taken to hold, by their share of the
//! new bytes in the heap, and blocks of `16 KiB` and more whole. After `128 MiB` of reports of
//! smaller blocks the next collection is a full one; after `256 MiB` if the last full one found next to
//! no garbage among the old objects.
//!
//! Boa reports this way the data of array buffers, the elements and named properties of
//! objects, the entries of maps and sets, the bindings of environments and big integers; the
//! text of strings counts in the same way (with the feature `boa_string`). A string says when it is
//! freed, too, and then counts no longer: most of them die without a collection, when their last
//! handle goes. So the bytes of strings are exact, and are charged whole like the large blocks.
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

// What `allocated` was told on this thread, ever. It wraps.
thread_local!(static ALLOCATED: Cell<usize> = const { Cell::new(0) });
// The part of it that came in blocks of at least `LARGE`.
thread_local!(static ALLOCATED_LARGE: Cell<usize> = const { Cell::new(0) });

/// A block of so many bytes is large (see `large_total`). The strings use the same number.
const LARGE: usize = 16 << 10;

/// Tells the collector of the calling thread that `bytes` were allocated outside its heap, for a
/// value in it. Unlike [`add`], the bytes are not held: nothing has to be called when the memory
/// is freed, and they are forgotten at the next collection, which they bring nearer while the
/// growth rule is on (see the [module documentation][self]).
///
/// No collection runs in this call.
#[inline]
pub fn allocated(bytes: usize) {
    ALLOCATED.with(|total| total.set(total.get().wrapping_add(bytes)));
    if bytes >= LARGE {
        ALLOCATED_LARGE.with(|total| total.set(total.get().wrapping_add(bytes)));
    }
}

/// The part of [`outside_total`] that was allocated in large blocks. A young collection takes them
/// to be alive. Strings of every length are in it, until they are freed, so it can fall.
pub(crate) fn large_total() -> usize {
    let total = ALLOCATED_LARGE.with(Cell::get);
    #[cfg(feature = "boa_string")]
    let total = total.wrapping_add(boa_string::text_held());
    total
}

/// All that was ever allocated outside the heap on this thread, as far as the collector is told,
/// without the strings that are freed again. It wraps, so only the difference of two readings means
/// something, and that is below 0 if more text was freed than anything was allocated.
#[inline]
pub(crate) fn outside_total() -> usize {
    let total = ALLOCATED.with(Cell::get);
    #[cfg(feature = "boa_string")]
    let total = total.wrapping_add(boa_string::text_held());
    total
}

/// What came to `total` since it was `before`.
#[inline]
pub(crate) fn since(total: usize, before: usize) -> isize {
    total.wrapping_sub(before).cast_signed()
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
