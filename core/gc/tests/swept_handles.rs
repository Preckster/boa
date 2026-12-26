//! A handle that the `Trace` of its owner does not report is given back when a collection drops
//! the owner.

// Dependencies of `boa_gc` that are only linked here, not used.
use boa_macros as _;
#[cfg(feature = "crossbeam-channel")]
use crossbeam_channel as _;
use hashbrown as _;

use boa_gc::{Finalize, Gc, Trace, WeakGc, control::live_allocations, force_collect};

/// Holds a handle that nothing is told about, as a closure that the host does not trace does.
#[derive(Trace, Finalize)]
struct Unreported {
    #[unsafe_ignore_trace]
    _target: Gc<u32>,
}

#[derive(Trace, Finalize)]
struct UnreportedWeak {
    #[unsafe_ignore_trace]
    _target: WeakGc<u32>,
}

#[test]
fn a_swept_owner_gives_back_an_unreported_handle() {
    let target = Gc::new(1_u32);
    let weak = WeakGc::new(&target);
    let owner = Gc::new(Unreported { _target: target });

    force_collect();
    assert!(weak.upgrade().is_some(), "the owner is alive");

    drop(owner);
    // The first collection sweeps the owner, the second finds that nothing holds the target.
    force_collect();
    force_collect();
    assert!(weak.upgrade().is_none());
}

#[test]
fn a_target_that_dies_with_its_owner_is_freed_once() {
    // The target is allocated before its owner and, in the second pair, after it: the sweep
    // meets the two in both orders.
    let before = Gc::new(1_u32);
    let first = Gc::new(Unreported { _target: before });
    let second = Gc::new(Unreported {
        _target: Gc::new(2_u32),
    });
    drop((first, second));
    for _ in 0..3 {
        force_collect();
    }
    assert_eq!(live_allocations(), 0);
}

#[test]
fn a_swept_owner_gives_back_an_unreported_weak_handle() {
    let target = Gc::new(1_u32);
    let weak = WeakGc::new(&target);
    drop(Gc::new(UnreportedWeak { _target: weak }));
    drop(target);
    for _ in 0..3 {
        force_collect();
    }
    assert_eq!(live_allocations(), 0);
}
