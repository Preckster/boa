//! Tests of `boa_gc::external_memory`, through the public interface only: bytes outside the heap
//! that the collector counts, read with the counters of `boa_gc::control`.
//!
//! Each test runs on a thread of its own, so that it has a heap of its own.
//!
//! What the collector does when none of this is called is tested in `src/control/baseline.rs`.
//!
//! This file belongs to the topic `gc-external-memory` of the Preckster fork of Boa (see
//! `PRECK.md`).

// These tests have not been run under Miri.
#![cfg(not(miri))]

// Dependencies of `boa_gc` that are only linked here, not used.
use boa_macros as _;
#[cfg(feature = "crossbeam-channel")]
use crossbeam_channel as _;
use hashbrown as _;

use std::sync::{Arc, Mutex};

use boa_gc::{Finalize, Gc, GcBox, Trace, control, external_memory, force_collect};

/// The first threshold, and the lowest one that the growth rule sets.
const FIRST_THRESHOLD: usize = 16 * 1_048_576;

/// The bytes that the collector counts for a `Gc<u64>`.
const SMALL: usize = size_of::<GcBox<u64>>();

/// More than the first threshold.
const TWENTY_MEBIBYTES: usize = 20 * 1_048_576;

/// Runs `test` on a thread of its own, and gives back what it returns. A panic in `test` or at
/// the end of its thread is a panic here.
#[track_caller]
fn on_a_new_thread<R: Send + 'static>(test: impl FnOnce() -> R + Send + 'static) -> R {
    std::thread::spawn(test).join().unwrap()
}

/// What the `Drop` of each [`Buffer`] read from `external_memory::bytes` after it had given its
/// own bytes back, in the order of the drops.
type Seen = Arc<Mutex<Vec<usize>>>;

/// A value that owns memory outside the heap, as a DOM object that owns a buffer does: it adds
/// the size once it is in the heap, and takes it back in its `Drop`, which the collector runs.
#[derive(Trace, Finalize)]
#[boa_gc(unsafe_no_drop)]
struct Buffer {
    #[unsafe_ignore_trace]
    bytes: usize,
    #[unsafe_ignore_trace]
    seen: Seen,
}

impl Buffer {
    fn new(bytes: usize, seen: &Seen) -> Gc<Self> {
        let buffer = Gc::new(Self {
            bytes,
            seen: seen.clone(),
        });
        external_memory::add(bytes);
        buffer
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        external_memory::subtract(self.bytes);
        self.seen.lock().unwrap().push(external_memory::bytes());
    }
}

/// The same with `Finalize::finalize`, which the collector runs before it frees the value.
#[derive(Trace)]
struct Finalized {
    #[unsafe_ignore_trace]
    bytes: usize,
}

impl Finalize for Finalized {
    fn finalize(&self) {
        external_memory::subtract(self.bytes);
    }
}

#[test]
fn with_nothing_added_only_the_heap_is_counted() {
    on_a_new_thread(|| {
        assert_eq!(external_memory::bytes(), 0);
        assert_eq!(control::bytes_allocated(), 0);

        let value = Gc::new(1_u64);
        assert_eq!(external_memory::bytes(), 0);
        assert_eq!(control::bytes_allocated(), SMALL);
        assert_eq!(control::threshold(), FIRST_THRESHOLD);
        assert_eq!(control::collections(), 0);
        drop(value);
    });
}

/// One object in the heap, `external` bytes added (nothing is called if that is 0), and one more
/// allocation. Returns the number of collections that this last allocation ran.
fn collections_of_the_next_allocation(external: usize) -> usize {
    on_a_new_thread(move || {
        let object = Gc::new(1_u64);

        if external > 0 {
            external_memory::add(external);
        }
        assert_eq!(external_memory::bytes(), external);
        assert_eq!(control::bytes_allocated(), SMALL + external);

        // Adding runs no collection.
        let before = control::collections();
        assert_eq!(before, 0);

        let next = Gc::new(2_u64);
        let after = control::collections();

        assert_eq!((*object, *next), (1, 2));
        after - before
    })
}

#[test]
fn twenty_mebibytes_added_make_the_next_allocation_collect() {
    assert_eq!(collections_of_the_next_allocation(TWENTY_MEBIBYTES), 1);
}

#[test]
fn without_the_addition_the_next_allocation_does_not_collect() {
    assert_eq!(collections_of_the_next_allocation(0), 0);
}

#[test]
fn bytes_taken_back_before_the_next_allocation_do_not_collect() {
    on_a_new_thread(|| {
        let object = Gc::new(1_u64);

        external_memory::add(TWENTY_MEBIBYTES);
        external_memory::subtract(TWENTY_MEBIBYTES);
        assert_eq!(external_memory::bytes(), 0);
        assert_eq!(control::bytes_allocated(), SMALL);

        let next = Gc::new(2_u64);
        assert_eq!(control::collections(), 0);
        assert_eq!(control::threshold(), FIRST_THRESHOLD);
        drop((object, next));
    });
}

/// What the growth rule does with external bytes that are still held after a collection: it
/// raises the threshold, as for live values of that size. It stays raised when the bytes are
/// taken back, until the next collection that the allocator starts.
#[test]
fn the_growth_rule_raises_the_threshold_for_external_bytes_that_are_still_held() {
    on_a_new_thread(|| {
        let object = Gc::new(1_u64);
        external_memory::add(TWENTY_MEBIBYTES);
        let counted = SMALL + TWENTY_MEBIBYTES;
        assert_eq!(control::bytes_allocated(), counted);
        assert_eq!(control::threshold(), FIRST_THRESHOLD);

        // The collection of the next allocation frees nothing, and the bytes are still held:
        // the rule sets the threshold from the count, three times the allocated bytes.
        let mut kept = vec![object, Gc::new(2_u64)];
        assert_eq!(control::collections(), 1);
        let raised = counted * 3;
        assert_eq!(control::threshold(), raised);
        assert!(raised > counted);

        // So the allocations after it run no collection, although the bytes are still held.
        for i in 0..1_000_u64 {
            kept.push(Gc::new(i));
        }
        assert_eq!(control::collections(), 1);
        assert_eq!(external_memory::bytes(), TWENTY_MEBIBYTES);
        assert_eq!(control::bytes_allocated(), 1_002 * SMALL + TWENTY_MEBIBYTES);

        // Taking the bytes back lowers the count, and not the threshold.
        external_memory::subtract(TWENTY_MEBIBYTES);
        assert_eq!(control::bytes_allocated(), 1_002 * SMALL);
        assert_eq!(control::threshold(), raised);
        kept.push(Gc::new(1_000));
        assert_eq!(control::collections(), 1);
        assert_eq!(control::threshold(), raised);

        // The caller can set it again.
        control::set_threshold(FIRST_THRESHOLD);
        assert_eq!(control::threshold(), FIRST_THRESHOLD);
    });
}

/// With the growth rule off, the threshold stays, and external bytes above it make every
/// allocation collect for as long as they are held.
#[test]
fn without_the_growth_rule_held_external_bytes_collect_at_every_allocation() {
    on_a_new_thread(|| {
        control::set_growth(false);
        let mut kept = vec![Gc::new(0_u64)];
        external_memory::add(TWENTY_MEBIBYTES);

        for i in 1..=100_usize {
            kept.push(Gc::new(0_u64));
            assert_eq!(control::collections(), i);
        }
        assert_eq!(control::threshold(), FIRST_THRESHOLD);

        external_memory::subtract(TWENTY_MEBIBYTES);
        kept.push(Gc::new(0_u64));
        assert_eq!(control::collections(), 100);
        assert_eq!(control::bytes_allocated(), 102 * SMALL);
    });
}

#[test]
fn subtraction_saturates_at_zero_in_an_empty_heap() {
    on_a_new_thread(|| {
        external_memory::add(100);
        assert_eq!(external_memory::bytes(), 100);
        assert_eq!(control::bytes_allocated(), 100);

        external_memory::subtract(250);
        assert_eq!(external_memory::bytes(), 0);
        assert_eq!(control::bytes_allocated(), 0);

        // Nothing is owed: the 150 bytes too many are not taken from what is added next.
        external_memory::subtract(usize::MAX);
        external_memory::add(40);
        assert_eq!(external_memory::bytes(), 40);
        assert_eq!(control::bytes_allocated(), 40);
    });
}

/// Taking back more than was added takes nothing from the bytes of the heap's own allocations.
/// If it did, the count would be too low, and the collector would subtract below zero when it
/// frees them.
#[test]
fn subtraction_does_not_reach_the_bytes_of_the_heap() {
    on_a_new_thread(|| {
        let object = Gc::new(1_u64);
        let other = Gc::new(2_u64);
        assert_eq!(control::bytes_allocated(), 2 * SMALL);

        // Nothing was added.
        external_memory::subtract(1);
        assert_eq!(control::bytes_allocated(), 2 * SMALL);

        external_memory::add(100);
        external_memory::subtract(250);
        assert_eq!(external_memory::bytes(), 0);
        assert_eq!(control::bytes_allocated(), 2 * SMALL);

        external_memory::add(40);
        assert_eq!(control::bytes_allocated(), 2 * SMALL + 40);

        // The collector frees the two values and takes their sizes from the count.
        drop((object, other));
        force_collect();
        assert_eq!(control::live_allocations(), 0);
        assert_eq!(control::bytes_allocated(), 40);

        external_memory::subtract(40);
        assert_eq!(control::bytes_allocated(), 0);
    });
}

#[test]
fn addition_stops_at_the_limit() {
    on_a_new_thread(|| {
        let object = Gc::new(1_u64);

        external_memory::add(usize::MAX);
        assert_eq!(external_memory::bytes(), external_memory::LIMIT);
        external_memory::add(usize::MAX);
        external_memory::add(1);
        assert_eq!(external_memory::bytes(), external_memory::LIMIT);
        assert_eq!(control::bytes_allocated(), SMALL + external_memory::LIMIT);

        // The collector goes on working with that count: the allocation collects, adds its
        // size, and the growth rule computes a threshold.
        let next = Gc::new(2_u64);
        assert_eq!(control::collections(), 1);
        assert_eq!(
            control::bytes_allocated(),
            2 * SMALL + external_memory::LIMIT
        );
        assert_eq!(
            control::threshold(),
            SMALL + external_memory::LIMIT + 128 * 1_048_576
        );

        external_memory::subtract(usize::MAX);
        assert_eq!(external_memory::bytes(), 0);
        assert_eq!(control::bytes_allocated(), 2 * SMALL);
        assert_eq!((*object, *next), (1, 2));
    });
}

/// A value gives its bytes back in its `Drop` while the collector frees it. The heap is
/// borrowed by the collector at that moment, so the call cannot change the count itself; it is
/// counted when the collection ends, before the growth rule compares the count with the
/// threshold. The threshold is therefore not raised for bytes that this collection got rid of.
#[test]
fn bytes_given_back_in_a_drop_are_counted_before_the_growth_rule() {
    on_a_new_thread(|| {
        let seen = Seen::default();

        let root = Gc::new(0_u64);
        let buffer = Buffer::new(TWENTY_MEBIBYTES, &seen);
        assert_eq!(control::collections(), 0);
        assert_eq!(
            control::bytes_allocated(),
            SMALL + size_of::<GcBox<Buffer>>() + TWENTY_MEBIBYTES
        );

        // Dropping the handle frees nothing, so nothing is given back yet.
        drop(buffer);
        assert!(seen.lock().unwrap().is_empty());
        assert_eq!(external_memory::bytes(), TWENTY_MEBIBYTES);

        // This allocation collects, because of the external bytes. The collection frees the
        // buffer's value, whose `Drop` takes the bytes back.
        let next = Gc::new(1_u64);
        assert_eq!(control::collections(), 1);
        assert_eq!(*seen.lock().unwrap(), [0]);
        assert_eq!(external_memory::bytes(), 0);
        assert_eq!(control::bytes_allocated(), 2 * SMALL);
        assert_eq!(control::threshold(), FIRST_THRESHOLD);

        // And the next one does not collect.
        let last = Gc::new(2_u64);
        assert_eq!(control::collections(), 1);
        drop((root, next, last));
    });
}

#[test]
fn bytes_given_back_in_a_drop_are_counted_after_a_forced_collection() {
    on_a_new_thread(|| {
        let seen = Seen::default();

        let root = Gc::new(0_u64);
        // Two buffers, one of which stays alive.
        let kept = Buffer::new(3_000, &seen);
        drop(Buffer::new(TWENTY_MEBIBYTES, &seen));
        assert_eq!(external_memory::bytes(), TWENTY_MEBIBYTES + 3_000);

        force_collect();
        assert_eq!(control::collections(), 1);
        assert_eq!(*seen.lock().unwrap(), [3_000]);
        assert_eq!(external_memory::bytes(), 3_000);
        assert_eq!(
            control::bytes_allocated(),
            SMALL + size_of::<GcBox<Buffer>>() + 3_000
        );

        drop((root, kept));
        force_collect();
        assert_eq!(*seen.lock().unwrap(), [3_000, 0]);
        assert_eq!(control::bytes_allocated(), 0);
    });
}

#[test]
fn bytes_given_back_in_a_finalizer_are_counted() {
    on_a_new_thread(|| {
        let root = Gc::new(0_u64);
        let finalized = Gc::new(Finalized {
            bytes: TWENTY_MEBIBYTES,
        });
        external_memory::add(TWENTY_MEBIBYTES);
        drop(finalized);

        // The collection of this allocation runs the finalizer, once.
        let next = Gc::new(1_u64);
        assert_eq!(control::collections(), 1);
        assert_eq!(external_memory::bytes(), 0);
        assert_eq!(control::bytes_allocated(), 2 * SMALL);
        assert_eq!(control::threshold(), FIRST_THRESHOLD);
        drop((root, next));
    });
}

/// `control::shutdown` drops every value, and their `Drop`s give their bytes back while the heap
/// is borrowed. External bytes that nothing gave back are still held afterwards, and still
/// counted, although the heap is empty.
#[test]
fn shutdown_counts_what_is_given_back_and_keeps_what_is_still_held() {
    on_a_new_thread(|| {
        let seen = Seen::default();

        // A value that is alive when the heap is shut down: its handle is forgotten.
        std::mem::forget(Buffer::new(TWENTY_MEBIBYTES, &seen));
        // Bytes that belong to nothing in the heap, and are not given back.
        external_memory::add(500);
        assert_eq!(external_memory::bytes(), TWENTY_MEBIBYTES + 500);

        // SAFETY: the only handle made above has been forgotten.
        unsafe { control::shutdown() };

        assert_eq!(*seen.lock().unwrap(), [500]);
        assert_eq!(control::live_allocations(), 0);
        assert_eq!(external_memory::bytes(), 500);
        assert_eq!(control::bytes_allocated(), 500);

        // The heap is usable, and the count goes on being right.
        let value = Gc::new(1_u64);
        assert_eq!(control::bytes_allocated(), SMALL + 500);
        external_memory::subtract(500);
        assert_eq!(control::bytes_allocated(), SMALL);
        drop(value);
        force_collect();
        assert_eq!(control::bytes_allocated(), 0);

        // With nothing held, a shutdown leaves a count of 0, as before this topic.
        drop(Buffer::new(TWENTY_MEBIBYTES, &seen));
        // SAFETY: no handle is alive.
        unsafe { control::shutdown() };
        assert_eq!(*seen.lock().unwrap(), [500, 0]);
        assert_eq!(external_memory::bytes(), 0);
        assert_eq!(control::bytes_allocated(), 0);

        // And with bytes held that no value gives back during the shutdown.
        external_memory::add(9);
        // SAFETY: no handle is alive.
        unsafe { control::shutdown() };
        assert_eq!(external_memory::bytes(), 9);
        assert_eq!(control::bytes_allocated(), 9);
        external_memory::subtract(9);
        assert_eq!(control::bytes_allocated(), 0);
    });
}

/// A thread ends with a buffer's value in its heap. Boa drops it from the destructor of the
/// heap's thread-local, where the heap can no longer be reached. `subtract` and `bytes` work
/// there too: the thread ends without a panic, which in a destructor of a thread-local would
/// end the process.
#[test]
fn bytes_are_given_back_when_a_thread_ends_with_values_in_its_heap() {
    let seen = Seen::default();

    let in_thread = seen.clone();
    on_a_new_thread(move || {
        drop(Buffer::new(TWENTY_MEBIBYTES, &in_thread));
        external_memory::add(7);

        // No collection has run, so the value is still there.
        assert_eq!(control::live_allocations(), 1);
        assert!(in_thread.lock().unwrap().is_empty());
    });

    // `join` has returned, so the destructors of the thread have run.
    assert_eq!(*seen.lock().unwrap(), [7]);
}

/// What `allocated` reports is added to the count for one decision: the next allocation collects,
/// and the collection forgets it.
#[test]
fn reported_bytes_bring_one_collection_nearer() {
    on_a_new_thread(|| {
        let _first = Gc::new(0_u64);
        external_memory::allocated(TWENTY_MEBIBYTES);
        assert_eq!(control::bytes_allocated(), SMALL);
        assert_eq!(control::collections(), 0);

        let _second = Gc::new(1_u64);
        assert_eq!(control::collections(), 1);
        let _third = Gc::new(2_u64);
        assert_eq!(control::collections(), 1);
        assert_eq!(control::bytes_allocated(), 3 * SMALL);
        assert_eq!(control::threshold(), FIRST_THRESHOLD);
    });
}

/// Two reports, each below the threshold, add up.
#[test]
fn reported_bytes_add_up_until_a_collection() {
    on_a_new_thread(|| {
        external_memory::allocated(FIRST_THRESHOLD / 2);
        let _first = Gc::new(0_u64);
        external_memory::allocated(FIRST_THRESHOLD / 2);
        assert_eq!(control::collections(), 0);
        let _second = Gc::new(1_u64);
        assert_eq!(control::collections(), 1);
    });
}

/// With the growth rule off, the threshold is compared with the count of the heap alone.
#[test]
fn reported_bytes_do_not_count_with_the_growth_rule_off() {
    on_a_new_thread(|| {
        control::set_growth(false);
        external_memory::allocated(TWENTY_MEBIBYTES);
        let _first = Gc::new(0_u64);
        let _second = Gc::new(1_u64);
        assert_eq!(control::collections(), 0);
    });
}
