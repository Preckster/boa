//! What the collector does with none of the functions of `collector-control` called: a fixed
//! pattern of allocations runs a fixed number of collections, and leaves a fixed threshold,
//! bytes and allocations behind.
//!
//! The numbers in [`EXPECTED`] are those of the growth rule of the topic `gc-growth` and of the
//! young collections of `gc-young`. They are
//! not those of Boa 0.22.0, which starts at `1 MiB` and never lowers the threshold. A change that
//! is not meant to change when the collector runs leaves them as they are. The test prints them
//! (`cargo test -p boa_gc baseline -- --nocapture`).
//!
//! This file belongs to the topic `collector-control` of the Preckster fork of Boa (see
//! `PRECK.md`). It is not part of Boa 0.22.0.

// The sizes of the allocations, and so the numbers below, are those of a 64-bit target.
#![cfg(target_pointer_width = "64")]

use crate::{BOA_GC, Finalize, Gc, GcBox, GcRefCell, Trace, WeakGc, force_collect};

/// About a thousand bytes in the heap, with a place for a reference to another one.
#[derive(Trace, Finalize)]
struct Block {
    #[unsafe_ignore_trace]
    _payload: [u8; 1000],
    next: GcRefCell<Option<Gc<Block>>>,
}

impl Block {
    fn new() -> Gc<Self> {
        Gc::new(Self {
            _payload: [0; 1000],
            next: GcRefCell::new(None),
        })
    }
}

/// What the collector says about itself at one point of the pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct State {
    collections: usize,
    full: usize,
    threshold: usize,
    bytes_allocated: usize,
    strongs: usize,
    weaks: usize,
}

fn state() -> State {
    BOA_GC.with(|current| {
        let gc = current.borrow();
        State {
            collections: gc.runtime.collections,
            full: gc.runtime.full_collections,
            threshold: gc.config.threshold,
            bytes_allocated: gc.runtime.bytes_allocated,
            strongs: gc.strongs.len(),
            weaks: gc.weaks.len(),
        }
    })
}

/// The pattern. It crosses the first threshold of `16 MiB` many times, makes the growth rule raise
/// the threshold and lower it again, and has garbage that is plain, in cycles and weakly
/// referenced.
fn pattern() -> [State; 5] {
    // 1. A live set that grows: 32,000 blocks, every second one kept. The threshold is crossed
    //    with more and more still alive, so the growth rule raises it.
    let mut kept = Vec::new();
    for i in 0..32_000 {
        let block = Block::new();
        if i % 2 == 0 {
            kept.push(block);
        }
    }
    let growing = state();

    // 2. Garbage in cycles, on top of the live set: 24,000 pairs of blocks that refer to each
    //    other and to which nothing else refers.
    for _ in 0..24_000 {
        let a = Block::new();
        let b = Block::new();
        *a.next.borrow_mut() = Some(b.clone());
        *b.next.borrow_mut() = Some(a.clone());
    }
    let cycles = state();

    // 3. The live set is let go, and 48,000 more blocks are made and dropped at once.
    kept.clear();
    for _ in 0..48_000 {
        drop(Block::new());
    }
    let shrinking = state();

    // 4. Weak references, which are allocations of their own: 1,200,000 small values, each with
    //    a weak reference; every third value and every second weak reference is kept.
    let mut values = Vec::new();
    let mut weak = Vec::new();
    for i in 0..1_200_000_u64 {
        let value = Gc::new(i);
        let reference = WeakGc::new(&value);
        if i % 3 == 0 {
            values.push(value);
        }
        if i % 2 == 0 {
            weak.push(reference);
        }
    }
    let weak_references = state();

    // 5. Everything is let go, and a collection is forced.
    drop(values);
    drop(weak);
    force_collect();
    let end = state();

    [growing, cycles, shrinking, weak_references, end]
}

/// What [`pattern`] gives (see the top of this file).
const EXPECTED: [State; 5] = [
    // After the growing live set: the rule has raised the first threshold.
    State {
        collections: 3,
        full: 1,
        threshold: 37_749_528,
        bytes_allocated: 20_440_824,
        strongs: 19_807,
        weaks: 0,
    },
    // After the cycles. A young collection falls between the two blocks of a pair: the first is
    // old then, and keeps the second until the next full collection.
    State {
        collections: 9,
        full: 1,
        threshold: 37_749_528,
        bytes_allocated: 23_577_072,
        strongs: 22_846,
        weaks: 0,
    },
    // After the live set was let go: what became old is still there, since the threshold was not
    // passed again. Young collections keep the garbage below it.
    State {
        collections: 15,
        full: 1,
        threshold: 37_749_528,
        bytes_allocated: 22_778_304,
        strongs: 22_072,
        weaks: 0,
    },
    // After the weak references.
    State {
        collections: 21,
        full: 2,
        threshold: 51_169_368,
        bytes_allocated: 22_415_376,
        strongs: 489_316,
        weaks: 666_987,
    },
    // At the end.
    State {
        collections: 22,
        full: 3,
        threshold: 51_169_368,
        bytes_allocated: 0,
        strongs: 0,
        weaks: 0,
    },
];

#[test]
// Not tried under Miri: the pattern makes more than 300,000 allocations.
#[cfg_attr(miri, ignore)]
#[allow(clippy::print_stdout)]
fn baseline_collections() {
    // A thread of its own, so that the heap is new.
    let states = std::thread::spawn(|| {
        // How far a slice comes depends on the clock, so these numbers are those without slices.
        super::set_slices(usize::MAX);
        // The pattern assumes these sizes.
        assert_eq!(size_of::<GcBox<Block>>(), 1032);
        assert_eq!(size_of::<GcBox<u64>>(), 24);

        let before_start = state();
        assert_eq!(before_start.collections, 0);
        assert_eq!(before_start.threshold, 16 * 1_048_576);

        pattern()
    })
    .join()
    .unwrap();

    for (name, state) in ["growing", "cycles", "shrinking", "weak references", "end"]
        .iter()
        .zip(states)
    {
        println!("baseline: after {name}: {state:?}");
    }

    assert_eq!(states, EXPECTED);
}
