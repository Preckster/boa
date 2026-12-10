//! With none of the functions of `collector-control` called, the collector behaves as in Boa
//! 0.22.0: a fixed pattern of allocations runs the same number of collections, and leaves the
//! same threshold, bytes and allocations behind, as on the commit before the topic.
//!
//! This file reads the collector's own fields and uses nothing that the topic adds, so that the
//! very same text compiles on the commit before the topic. That is how the numbers in
//! [`BEFORE`] were measured, on `8098e86a` (Boa 0.22.0 with the fork's first three topics, none
//! of which touches `boa_gc`):
//!
//! ```sh
//! git checkout 8098e86a
//! git show <this commit>:core/gc/src/control/baseline.rs > core/gc/src/test/baseline.rs
//! echo 'mod baseline;' >> core/gc/src/test/mod.rs
//! cargo test -p boa_gc baseline -- --nocapture
//! ```
//!
//! The test passes there with the numbers below, and it prints them. If it is ever changed, it
//! has to be measured there again.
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
            threshold: gc.config.threshold,
            bytes_allocated: gc.runtime.bytes_allocated,
            strongs: gc.strongs.len(),
            weaks: gc.weaks.len(),
        }
    })
}

/// The pattern. It crosses the first threshold of 1,048,576 bytes many times, makes the growth
/// rule raise the threshold, and has garbage that is plain, in cycles and weakly referenced.
fn pattern() -> [State; 5] {
    // 1. A live set that grows: 4,000 blocks, every second one kept. The threshold is crossed
    //    with more and more still alive, so the growth rule raises it.
    let mut kept = Vec::new();
    for i in 0..4_000 {
        let block = Block::new();
        if i % 2 == 0 {
            kept.push(block);
        }
    }
    let growing = state();

    // 2. Garbage in cycles, on top of the live set: 3,000 pairs of blocks that refer to each
    //    other and to which nothing else refers.
    for _ in 0..3_000 {
        let a = Block::new();
        let b = Block::new();
        *a.next.borrow_mut() = Some(b.clone());
        *b.next.borrow_mut() = Some(a.clone());
    }
    let cycles = state();

    // 3. The live set is let go, and 6,000 more blocks are made and dropped at once.
    kept.clear();
    for _ in 0..6_000 {
        drop(Block::new());
    }
    let shrinking = state();

    // 4. Weak references, which are allocations of their own: 150,000 small values, each with a
    //    weak reference; every third value and every second weak reference is kept.
    let mut values = Vec::new();
    let mut weak = Vec::new();
    for i in 0..150_000_u64 {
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

/// What [`pattern`] gave on the commit before the topic (see the top of this file).
const BEFORE: [State; 5] = [
    // After the growing live set: the rule has raised the first threshold.
    State {
        collections: 6,
        threshold: 2_445_800,
        bytes_allocated: 2_415_912,
        strongs: 2_341,
        weaks: 0,
    },
    // After the cycles.
    State {
        collections: 13,
        threshold: 2_950_000,
        bytes_allocated: 2_914_368,
        strongs: 2_824,
        weaks: 0,
    },
    // After the live set was let go.
    State {
        collections: 16,
        threshold: 2_950_000,
        bytes_allocated: 254_904,
        strongs: 247,
        weaks: 0,
    },
    // After the weak references.
    State {
        collections: 19,
        threshold: 3_251_600,
        bytes_allocated: 2_585_904,
        strongs: 55_164,
        weaks: 78_873,
    },
    // At the end.
    State {
        collections: 20,
        threshold: 3_251_600,
        bytes_allocated: 0,
        strongs: 0,
        weaks: 0,
    },
];

#[test]
// Not tried under Miri: the pattern makes more than 300,000 allocations.
#[cfg_attr(miri, ignore)]
#[allow(clippy::print_stdout)]
fn baseline_collections_as_in_0_22_0() {
    // A thread of its own, so that the heap is new.
    let states = std::thread::spawn(|| {
        // The pattern assumes these sizes.
        assert_eq!(size_of::<GcBox<Block>>(), 1032);
        assert_eq!(size_of::<GcBox<u64>>(), 24);

        let before_start = state();
        assert_eq!(before_start.collections, 0);
        assert_eq!(before_start.threshold, 1_048_576);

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

    assert_eq!(states, BEFORE);
}
