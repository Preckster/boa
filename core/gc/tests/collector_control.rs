//! Tests of `boa_gc::control`, through the public interface only: the threshold and the growth
//! rule, the counters, and `shutdown`.
//!
//! Each test runs on a thread of its own, so that it has a heap of its own.
//!
//! What the collector does when none of this is called is tested in `src/control/baseline.rs`.
//!
//! This file belongs to the topic `collector-control` of the Preckster fork of Boa (see
//! `PRECK.md`).

// These tests have not been run under Miri.
#![cfg(not(miri))]

// Dependencies of `boa_gc` that are only linked here, not used.
use boa_macros as _;
#[cfg(feature = "crossbeam-channel")]
use crossbeam_channel as _;
use hashbrown as _;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Arc, Mutex},
};

use boa_gc::{
    Finalize, Gc, GcBox, GcRefCell, Trace, WeakGc, WeakMap, control, external_memory, force_collect,
};

const MIB: usize = 1_048_576;

/// The first threshold, and the lowest one that the growth rule sets.
const FIRST_THRESHOLD: usize = 16 * MIB;

/// The bytes that the collector counts for a `Gc<u64>`.
const SMALL: usize = size_of::<GcBox<u64>>();

/// Runs `test` on a thread of its own, and gives back what it returns. A panic in `test` or at
/// the end of its thread is a panic here.
#[track_caller]
fn on_a_new_thread<R: Send + 'static>(test: impl FnOnce() -> R + Send + 'static) -> R {
    std::thread::spawn(test).join().unwrap()
}

/// About a thousand bytes in the heap.
#[derive(Trace, Finalize)]
struct Block {
    #[unsafe_ignore_trace]
    _payload: [u8; 1000],
}

impl Block {
    fn new() -> Gc<Self> {
        Gc::new(Self {
            _payload: [0; 1000],
        })
    }
}

/// A value that counts its drops, and may refer to another one.
#[derive(Trace, Finalize)]
#[boa_gc(unsafe_no_drop)]
struct Counted {
    #[unsafe_ignore_trace]
    drops: Rc<Cell<usize>>,
    next: GcRefCell<Option<Gc<Counted>>>,
    /// A handle that `Trace` does not report: a forgotten trace.
    #[unsafe_ignore_trace]
    untraced: RefCell<Option<Gc<Counted>>>,
}

impl Counted {
    fn new(drops: &Rc<Cell<usize>>) -> Gc<Self> {
        Gc::new(Self {
            drops: drops.clone(),
            next: GcRefCell::new(None),
            untraced: RefCell::new(None),
        })
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.drops.set(self.drops.get() + 1);
    }
}

#[test]
fn with_nothing_called_the_growth_rule_alone_collects() {
    on_a_new_thread(|| {
        assert_eq!(control::threshold(), FIRST_THRESHOLD);
        assert!(control::growth());
        assert_eq!(control::bytes_allocated(), 0);
        assert_eq!(control::collections(), 0);
        assert_eq!(control::live_allocations(), 0);
    });
}

/// The stress mode: threshold 0 and the growth rule off. Every one of 1,000 `Gc::new` calls runs
/// exactly one collection.
#[test]
fn threshold_zero_without_growth_collects_at_every_allocation() {
    on_a_new_thread(|| {
        // Something is alive in the heap, as in any program that would use this mode: an
        // allocation into an empty heap runs no collection (see the test after this one).
        let root = Block::new();

        control::set_threshold(0);
        control::set_growth(false);
        assert_eq!(control::collections(), 0);

        for i in 0..1_000_usize {
            let value = Gc::new(i);
            assert_eq!(control::collections(), i + 1);
            assert_eq!(*value, i);
        }

        assert_eq!(control::collections(), 1_000);
        assert_eq!(control::threshold(), 0);

        // Each collection freed the value of the round before: the root and the last value are
        // what is left.
        assert_eq!(control::live_allocations(), 2);
        assert_eq!(
            control::bytes_allocated(),
            size_of::<GcBox<Block>>() + size_of::<GcBox<usize>>()
        );
        drop(root);
    });
}

/// The one exception: the allocator asks whether more than the threshold is allocated, so with
/// nothing allocated it does not collect, and there is nothing that a collection could free.
#[test]
fn allocation_into_an_empty_heap_does_not_collect() {
    on_a_new_thread(|| {
        control::set_threshold(0);
        control::set_growth(false);

        let first = Gc::new(1_u64);
        assert_eq!(control::collections(), 0);

        let second = Gc::new(2_u64);
        assert_eq!(control::collections(), 1);

        drop((first, second));
    });
}

/// Why the growth rule has a switch: a threshold of 0 alone is not the stress mode. The first
/// collection finds the root alive, and the rule raises the threshold.
#[test]
fn threshold_zero_with_growth_does_not_collect_at_every_allocation() {
    on_a_new_thread(|| {
        let root = Block::new();
        let live = control::bytes_allocated();

        control::set_threshold(0);
        for i in 0..1_000_usize {
            drop(Gc::new(i));
        }

        // The first allocation collected, and the rule put the threshold at its lowest.
        assert!(live < FIRST_THRESHOLD / 3);
        assert_eq!(control::threshold(), FIRST_THRESHOLD);
        assert_eq!(control::collections(), 1);
        drop(root);
    });
}

#[test]
fn a_threshold_stays_while_growth_is_off_and_is_raised_when_it_is_on_again() {
    on_a_new_thread(|| {
        control::set_growth(false);
        assert!(!control::growth());
        control::set_threshold(4 * SMALL);
        assert_eq!(control::threshold(), 4 * SMALL);

        // Everything stays alive, so no collection frees anything.
        let mut kept = Vec::new();
        for i in 0..5_u64 {
            kept.push(Gc::new(i));
        }
        // Up to here the allocator saw at most four values allocated, which is not above the
        // threshold.
        assert_eq!(control::collections(), 0);

        for i in 5..100_u64 {
            kept.push(Gc::new(i));
        }
        // From the sixth value on, each allocation found more than the threshold allocated.
        assert_eq!(control::collections(), 95);
        assert_eq!(control::threshold(), 4 * SMALL);
        assert_eq!(control::bytes_allocated(), 100 * SMALL);

        // With the rule on again, the next collection sets the threshold by the rule.
        control::set_growth(true);
        assert!(control::growth());
        kept.push(Gc::new(100));
        assert_eq!(control::collections(), 96);
        assert_eq!(control::threshold(), FIRST_THRESHOLD);

        // And the next allocation is below it.
        kept.push(Gc::new(101));
        assert_eq!(control::collections(), 96);
    });
}

#[test]
fn a_higher_threshold_puts_the_first_collection_off() {
    on_a_new_thread(|| {
        // Young collections would keep the heap below both thresholds.
        control::set_young(usize::MAX);
        // The first threshold is 16 MiB: 20 MiB of garbage are collected on the way.
        for _ in 0..20_000 {
            drop(Block::new());
        }
        let collections = control::full_collections();
        assert_eq!(collections, 1);

        // With 64 MiB, the same again is not.
        control::set_threshold(64 * MIB);
        for _ in 0..20_000 {
            drop(Block::new());
        }
        assert_eq!(control::full_collections(), collections);
        assert_eq!(control::threshold(), 64 * MIB);
    });
}

/// The threshold after a collection that the allocator starts and that leaves `alive` external
/// bytes (and one small value).
fn threshold_after_a_collection_that_leaves(alive: usize) -> usize {
    on_a_new_thread(move || {
        let root = Gc::new(1_u64);
        external_memory::add(alive);
        control::set_threshold(0);
        let next = Gc::new(2_u64);
        assert_eq!(control::collections(), 1);
        drop((root, next));
        control::threshold()
    })
}

/// The growth rule: three times what is alive, at least `16 MiB`, and at most `128 MiB` above what is
/// alive if the collection found next to no garbage, as here. (`64 MiB` otherwise: `src/test/waits.rs`.)
#[test]
fn the_threshold_follows_what_is_alive_between_a_floor_and_a_bound() {
    assert_eq!(
        threshold_after_a_collection_that_leaves(MIB),
        FIRST_THRESHOLD
    );
    assert_eq!(
        threshold_after_a_collection_that_leaves(10 * MIB),
        3 * (10 * MIB + SMALL)
    );
    assert_eq!(
        threshold_after_a_collection_that_leaves(100 * MIB),
        100 * MIB + SMALL + 128 * MIB
    );
}

/// A page that lets go of much gets a low threshold again, at the next collection that the
/// allocator starts.
#[test]
fn the_threshold_comes_down_when_less_is_alive() {
    on_a_new_thread(|| {
        let root = Gc::new(1_u64);
        external_memory::add(100 * MIB);
        control::set_threshold(0);
        drop(Gc::new(2_u64));
        let high = control::threshold();
        assert!(high > 100 * MIB);

        external_memory::subtract(100 * MIB);
        // Garbage up to the high threshold.
        control::set_young(usize::MAX);
        let collections = control::collections();
        while control::collections() == collections {
            drop(Block::new());
        }
        assert_eq!(control::threshold(), FIRST_THRESHOLD);
        drop(root);
    });
}

#[test]
fn the_counters_follow_allocations_and_collections() {
    on_a_new_thread(|| {
        let mut kept = Vec::new();
        for i in 0..10_u64 {
            kept.push(Gc::new(i));
        }
        assert_eq!(control::bytes_allocated(), 10 * SMALL);
        assert_eq!(control::live_allocations(), 10);
        assert_eq!(control::collections(), 0);

        // A weak reference is an allocation of its own.
        let weak = WeakGc::new(&kept[0]);
        assert_eq!(control::live_allocations(), 11);
        let with_weak = control::bytes_allocated();
        assert!(with_weak > 10 * SMALL);

        // Dropping handles frees nothing; a collection does.
        kept.truncate(4);
        assert_eq!(control::live_allocations(), 11);
        assert_eq!(control::bytes_allocated(), with_weak);

        force_collect();
        assert_eq!(control::collections(), 1);
        assert_eq!(control::live_allocations(), 5);
        assert_eq!(control::bytes_allocated(), with_weak - 6 * SMALL);

        drop(weak);
        drop(kept);
        force_collect();
        assert_eq!(control::collections(), 2);
        assert_eq!(control::live_allocations(), 0);
        assert_eq!(control::bytes_allocated(), 0);
    });
}

#[test]
fn shutdown_frees_everything_and_leaves_the_heap_usable() {
    on_a_new_thread(|| {
        let drops = Rc::new(Cell::new(0));

        control::set_threshold(123_456);
        control::set_growth(false);

        // Plain garbage.
        drop(Counted::new(&drops));

        // A cycle.
        let a = Counted::new(&drops);
        let b = Counted::new(&drops);
        *a.next.borrow_mut() = Some(b.clone());
        *b.next.borrow_mut() = Some(a.clone());
        drop((a, b));

        // A value that a collection would never free: a handle to it was forgotten, so it stays
        // a root.
        std::mem::forget(Counted::new(&drops));

        // A value that is held by a handle that its owner does not trace, which makes it a root
        // too (the leak of a forgotten trace), and the owner, which is a root by a forgotten
        // handle.
        let owner = Counted::new(&drops);
        *owner.untraced.borrow_mut() = Some(Counted::new(&drops));
        std::mem::forget(owner);

        // A weak reference and a weak map, both dropped; their allocations are still there.
        let key = Counted::new(&drops);
        drop(WeakGc::new(&key));
        let mut map = WeakMap::new();
        map.insert(&key, 7_u64);
        drop(map);
        drop(key);

        assert_eq!(drops.get(), 0);
        assert!(control::live_allocations() >= 7);
        assert!(control::bytes_allocated() > 0);

        // A collection frees what is unreachable, and not the two roots and what they hold. (More
        // than those three allocations may be left: Boa frees the weak reference that a weak
        // map is known by one collection after the map.)
        force_collect();
        assert_eq!(drops.get(), 4);
        assert!(control::live_allocations() >= 3);
        assert_eq!(control::collections(), 1);

        // Weak things that are alive in every way when the heap is shut down: the handles are
        // forgotten, not dropped.
        let key = Counted::new(&drops);
        let mut map = WeakMap::new();
        map.insert(&key, 7_u64);
        std::mem::forget((WeakGc::new(&key), map, key));
        assert!(control::live_allocations() >= 8);

        // SAFETY: every handle made above has been dropped or forgotten, or is in the heap.
        unsafe { control::shutdown() };

        // Everything was dropped, without a collection.
        assert_eq!(drops.get(), 8);
        assert_eq!(control::collections(), 1);
        assert_eq!(control::live_allocations(), 0);
        assert_eq!(control::bytes_allocated(), 0);
        assert!(boa_gc::finalizer_safe());

        // What was set stays.
        assert_eq!(control::threshold(), 123_456);
        assert!(!control::growth());

        // The heap works as before.
        let value = Counted::new(&drops);
        let other = Gc::new(5_u64);
        let weak = WeakGc::new(&other);
        assert_eq!(control::live_allocations(), 3);
        force_collect();
        assert_eq!(control::collections(), 2);
        assert_eq!(control::live_allocations(), 3);
        assert_eq!(*weak.upgrade().unwrap(), 5);
        drop((value, other));
        force_collect();
        assert_eq!(drops.get(), 9);
        assert!(weak.upgrade().is_none());
        drop(weak);
        force_collect();
        assert_eq!(control::live_allocations(), 0);
        assert_eq!(control::bytes_allocated(), 0);

        // A second call, on an empty heap, does nothing.
        // SAFETY: no handle is alive.
        unsafe { control::shutdown() };
        assert_eq!(control::live_allocations(), 0);
    });
}

// The registry that the value of the next tests uses in its `Drop`. It has a destructor of its
// own (it owns a `Vec`), so the standard library destroys it when the thread ends, like the heap
// of `boa_gc`, in an order that it does not promise.
thread_local!(static REGISTRY: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) });

/// A value whose `Drop` uses a thread-local, as a DOM object that takes itself out of a table of
/// its thread would.
///
/// It uses `try_with` and writes down what it found, so that a test can look at it afterwards.
/// Code is normally written with `with`, which panics where `try_with` gives an error.
#[derive(Trace, Finalize)]
#[boa_gc(unsafe_no_drop)]
struct Registered {
    id: u32,
    #[unsafe_ignore_trace]
    found: Arc<Mutex<Vec<Found>>>,
}

/// What the `Drop` of a [`Registered`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    /// The thread-local was alive.
    Alive,
    /// The thread-local had been destroyed already.
    Destroyed,
}

impl Drop for Registered {
    fn drop(&mut self) {
        let found = match REGISTRY.try_with(|registry| registry.borrow_mut().push(self.id)) {
            Ok(()) => Found::Alive,
            Err(_) => Found::Destroyed,
        };
        self.found.lock().unwrap().push(found);
    }
}

/// Which of the two the thread uses first. The standard library destroys thread-locals in an
/// order that follows from the order of first use.
#[derive(Debug, Clone, Copy)]
enum First {
    Heap,
    Registry,
}

/// Runs a thread that puts one [`Registered`] in its heap and ends, with or without a call of
/// `shutdown` before the end. Returns what the value's `Drop` had found by the time the thread's
/// own code was done, and what it had found once the thread had ended.
fn end_a_thread(first: First, shut_down: bool) -> (Vec<Found>, Vec<Found>) {
    let found = Arc::new(Mutex::new(Vec::new()));

    let in_thread = found.clone();
    let before_the_end = on_a_new_thread(move || {
        match first {
            First::Heap => {
                drop(Gc::new(0_u8));
                REGISTRY.with(|registry| registry.borrow_mut().clear());
            }
            First::Registry => {
                REGISTRY.with(|registry| registry.borrow_mut().clear());
                drop(Gc::new(0_u8));
            }
        }

        // The handle is dropped at once. The value stays in the heap, because no collection
        // runs.
        drop(Gc::new(Registered {
            id: 1,
            found: in_thread.clone(),
        }));

        if shut_down {
            // SAFETY: no handle is alive.
            unsafe { control::shutdown() };
        }

        in_thread.lock().unwrap().clone()
    });

    // `join` has returned, so the destructors of the thread have run.
    let after_the_end = found.lock().unwrap().clone();
    (before_the_end, after_the_end)
}

/// After `shutdown`, the thread ends without a panic or a crash, whichever of the heap and the
/// thread-local the thread used first: the value was dropped by the call, while the thread-local
/// was alive, and the end of the thread found an empty heap.
#[test]
fn ending_a_thread_after_shutdown_is_orderly() {
    for first in [First::Heap, First::Registry] {
        // `end_a_thread` would have panicked here if the thread had.
        let (before_the_end, after_the_end) = end_a_thread(first, true);

        assert_eq!(before_the_end, [Found::Alive], "{first:?} first");
        assert_eq!(after_the_end, [Found::Alive], "{first:?} first");
    }
}

/// Without `shutdown`, the value is dropped when the thread ends, by the destructor of the heap,
/// and in one of the two orders the thread-local that its `Drop` uses is gone by then. This is
/// the case that section 4.1 of the browser's plan for Boa describes ("When a thread ends, Boa
/// frees whatever is left while the thread's other thread-locals are already being destroyed"),
/// where its probe crashed.
///
/// This test can show it without failing only because `Registered` uses `try_with`. With
/// `with`, which is what code normally uses, the same `Drop` panics ("cannot access a Thread
/// Local Storage value during or after destruction"); a panic in a destructor of a thread-local
/// cannot unwind, so the standard library ends the whole process ("fatal runtime error: thread
/// local panicked on drop"). No test can pass through that, so it is not written as one.
#[test]
fn ending_a_thread_without_shutdown_drops_among_the_destructors() {
    let mut destroyed = 0;

    for first in [First::Heap, First::Registry] {
        let (before_the_end, after_the_end) = end_a_thread(first, false);

        // Nothing was dropped while the thread's own code ran; the destructor of the heap did
        // it.
        assert!(before_the_end.is_empty(), "{first:?} first");
        assert_eq!(after_the_end.len(), 1, "{first:?} first");

        if after_the_end[0] == Found::Destroyed {
            destroyed += 1;
        }
    }

    // Whatever the order of the destructors is, one of the two orders of first use puts the
    // registry's before the heap's.
    assert_eq!(destroyed, 1);
}
