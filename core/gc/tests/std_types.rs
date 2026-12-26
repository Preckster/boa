//! Tests of the `Trace` and `Finalize` of `Rc<T>`, `Arc<T>` and `RefCell<T>`, of the `Cell<T>` that
//! needs no `Default`, and of the empty traces of `Duration`, `Range<u64>`, `JoinHandle<()>` and
//! (with the feature `crossbeam-channel`) crossbeam's `Sender<T>`, through the public interface
//! only.
//!
//! The rule for a shared owner, which most of these tests are about, is at the top of
//! `src/std_types.rs`: an `Rc` or `Arc` reports what it holds while it is the only owner, and
//! nothing while it is shared.
//!
//! Each test runs on a thread of its own, so that it has a heap of its own.
//!
//! This file belongs to the topic `gc-std-types` of the Preckster fork of Boa (see `PRECK.md`).

// These tests have not been run under Miri.
#![cfg(not(miri))]
// A shared owner that holds a handle is `!Send`, and an `Arc` of one is what the rule is tested on.
#![allow(clippy::arc_with_non_send_sync)]

// Dependencies of `boa_gc` that are only linked here, not used.
use boa_macros as _;
use hashbrown as _;

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
    sync::Arc,
    thread::JoinHandle,
    time::Duration,
};

use boa_gc::{Finalize, Gc, Trace, control, empty_trace, force_collect};

/// Runs `test` on a thread of its own. A panic in `test` or at the end of its thread is a panic
/// here.
#[track_caller]
fn on_a_new_thread(test: impl FnOnce() + Send + 'static) {
    std::thread::spawn(test).join().unwrap();
}

/// What the collector did to the probes of a test.
#[derive(Default)]
struct Log {
    /// How many probes `Finalize::finalize` was called on: the ones the collector found dead.
    finalized: Cell<usize>,
}

/// A value in the heap that says when the collector finds it dead.
#[derive(Trace)]
struct Probe {
    #[unsafe_ignore_trace]
    log: Rc<Log>,
    value: u32,
}

impl Finalize for Probe {
    fn finalize(&self) {
        self.log.finalized.set(self.log.finalized.get() + 1);
    }
}

impl Probe {
    fn new(log: &Rc<Log>, value: u32) -> Gc<Self> {
        Gc::new(Self {
            log: log.clone(),
            value,
        })
    }
}

/// Collects twice: a first collection can free what a finalizer of an earlier one released.
fn collect() {
    force_collect();
    force_collect();
}

// ---- A handle that is held through an `Rc`, an `Arc` or a `RefCell`

/// Holds a probe through an `Rc` that it owns alone.
#[derive(Trace, Finalize)]
struct HoldsInRc {
    probe: Rc<Gc<Probe>>,
}

/// Holds a probe through a `RefCell`.
#[derive(Trace, Finalize)]
struct HoldsInRefCell {
    probe: RefCell<Option<Gc<Probe>>>,
}

#[test]
fn a_handle_that_only_an_rc_inside_a_traced_object_holds_survives_a_collection() {
    on_a_new_thread(|| {
        let log = Rc::new(Log::default());
        let holder = Gc::new(HoldsInRc {
            probe: Rc::new(Probe::new(&log, 7)),
        });
        collect();
        assert_eq!(
            log.finalized.get(),
            0,
            "the probe is reachable through the Rc"
        );
        assert_eq!(holder.probe.value, 7);

        drop(holder);
        collect();
        assert_eq!(log.finalized.get(), 1, "the holder and the probe are dead");
        assert_eq!(control::live_allocations(), 0);
    });
}

#[test]
fn a_handle_that_only_a_ref_cell_inside_a_traced_object_holds_survives_a_collection() {
    on_a_new_thread(|| {
        let log = Rc::new(Log::default());
        let holder = Gc::new(HoldsInRefCell {
            probe: RefCell::new(Some(Probe::new(&log, 8))),
        });
        collect();
        assert_eq!(log.finalized.get(), 0);
        assert_eq!(holder.probe.borrow().as_ref().map(|p| p.value), Some(8));

        drop(holder);
        collect();
        assert_eq!(log.finalized.get(), 1);
        assert_eq!(control::live_allocations(), 0);
    });
}

#[test]
fn a_ref_cell_that_is_borrowed_mutably_during_a_collection_is_skipped() {
    on_a_new_thread(|| {
        let log = Rc::new(Log::default());
        let holder = Gc::new(HoldsInRefCell {
            probe: RefCell::new(None),
        });
        {
            // A collection that runs while the cell is borrowed (an allocation does it) must not
            // panic, and what the cell holds is held from outside for that collection.
            let mut guard = holder.probe.borrow_mut();
            *guard = Some(Probe::new(&log, 9));
            collect();
            assert_eq!(
                log.finalized.get(),
                0,
                "a handle in a cell that is being written"
            );
        }
        collect();
        assert_eq!(log.finalized.get(), 0, "reachable again through the holder");
        assert_eq!(holder.probe.borrow().as_ref().map(|p| p.value), Some(9));
    });
}

// ---- A sole owner is reported: a cycle through it is found

/// A node that holds a handle to a node through an `Rc` of a `RefCell`.
#[derive(Trace)]
struct Node {
    #[unsafe_ignore_trace]
    log: Rc<Log>,
    next: Rc<RefCell<Option<Gc<Node>>>>,
}

impl Finalize for Node {
    fn finalize(&self) {
        self.log.finalized.set(self.log.finalized.get() + 1);
    }
}

#[test]
fn a_cycle_through_an_rc_that_has_one_owner_is_freed() {
    on_a_new_thread(|| {
        let log = Rc::new(Log::default());
        let node = Gc::new(Node {
            log: log.clone(),
            next: Rc::new(RefCell::new(None)),
        });
        *node.next.borrow_mut() = Some(node.clone());
        collect();
        assert_eq!(log.finalized.get(), 0, "the stack holds the node");

        drop(node);
        collect();
        assert_eq!(
            log.finalized.get(),
            1,
            "the node is held only by itself, through an Rc that nothing else owns"
        );
        assert_eq!(control::live_allocations(), 0);
    });
}

/// The same with an `Arc`.
#[derive(Trace)]
struct ArcNode {
    #[unsafe_ignore_trace]
    log: Rc<Log>,
    next: Arc<RefCell<Option<Gc<ArcNode>>>>,
}

impl Finalize for ArcNode {
    fn finalize(&self) {
        self.log.finalized.set(self.log.finalized.get() + 1);
    }
}

#[test]
fn a_cycle_through_an_arc_that_has_one_owner_is_freed() {
    on_a_new_thread(|| {
        let log = Rc::new(Log::default());
        let node = Gc::new(ArcNode {
            log: log.clone(),
            next: Arc::new(RefCell::new(None)),
        });
        *node.next.borrow_mut() = Some(node.clone());
        collect();
        assert_eq!(log.finalized.get(), 0);

        drop(node);
        collect();
        assert_eq!(log.finalized.get(), 1);
        assert_eq!(control::live_allocations(), 0);
    });
}

// ---- A shared owner is not reported: nothing is freed that another owner can reach

/// One of the heap objects that share one `Rc`.
#[derive(Trace, Finalize)]
struct SharesRc {
    probe: Rc<Gc<Probe>>,
}

/// One of the heap objects that share one `Arc`.
#[derive(Trace, Finalize)]
struct SharesArc {
    probe: Arc<Gc<Probe>>,
}

#[test]
fn a_handle_in_an_rc_that_two_heap_objects_and_the_stack_share_is_not_freed() {
    on_a_new_thread(|| {
        let log = Rc::new(Log::default());
        // The one handle to the probe is inside the `Rc`; the stack holds the `Rc` through
        // `shared`, and two heap objects hold a clone each.
        let shared = Rc::new(Probe::new(&log, 11));
        let first = Gc::new(SharesRc {
            probe: shared.clone(),
        });
        let second = Gc::new(SharesRc {
            probe: shared.clone(),
        });

        // Both heap objects die. If each reported the handle, it would be found twice, and the
        // collector would take it for a handle that only the heap holds, and free the probe while
        // `shared` still has it.
        drop(first);
        drop(second);
        collect();
        assert_eq!(
            log.finalized.get(),
            0,
            "the stack's Rc still holds the probe"
        );
        assert_eq!(shared.value, 11);
        assert_eq!(Rc::strong_count(&shared), 1, "the heap objects are gone");

        // With the heap objects alive and the stack's Rc held, the same.
        let third = Gc::new(SharesRc {
            probe: shared.clone(),
        });
        let fourth = Gc::new(SharesRc {
            probe: shared.clone(),
        });
        collect();
        assert_eq!(log.finalized.get(), 0);
        assert_eq!(third.probe.value + fourth.probe.value, 22);

        // Only the heap objects hold it now: the handle is reported when a single owner is left.
        drop(shared);
        drop(fourth);
        collect();
        assert_eq!(
            log.finalized.get(),
            0,
            "the third object still holds the probe"
        );
        drop(third);
        collect();
        assert_eq!(log.finalized.get(), 1, "nothing holds the probe now");
        assert_eq!(control::live_allocations(), 0);
    });
}

#[test]
fn a_handle_in_an_arc_that_two_heap_objects_and_the_stack_share_is_not_freed() {
    on_a_new_thread(|| {
        let log = Rc::new(Log::default());
        let shared = Arc::new(Probe::new(&log, 12));
        let first = Gc::new(SharesArc {
            probe: shared.clone(),
        });
        let second = Gc::new(SharesArc {
            probe: shared.clone(),
        });
        drop(first);
        drop(second);
        collect();
        assert_eq!(log.finalized.get(), 0);
        assert_eq!(shared.value, 12);
    });
}

#[test]
fn a_handle_in_an_rc_whose_owners_die_in_one_collection_is_given_back() {
    on_a_new_thread(|| {
        let log = Rc::new(Log::default());
        let shared = Rc::new(Probe::new(&log, 14));
        let first = Gc::new(SharesRc {
            probe: shared.clone(),
        });
        let second = Gc::new(SharesRc { probe: shared });
        collect();
        assert_eq!(log.finalized.get(), 0, "the two heap objects hold it");

        drop((first, second));
        for _ in 0..3 {
            force_collect();
        }
        assert_eq!(log.finalized.get(), 1, "nothing holds the probe now");
        assert_eq!(control::live_allocations(), 0);
    });
}

// ---- A `Cell` of a type without a `Default`

/// A type that is `Copy`, has no `Default`, and holds nothing in the heap.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Start,
    Finish,
}

impl Finalize for Phase {}

// SAFETY: A `Phase` holds no handle.
unsafe impl Trace for Phase {
    empty_trace!();
}

/// Holds a cell of each kind: one of a type without a `Default`, one of a handle.
#[derive(Trace, Finalize)]
struct HoldsCells {
    phase: Cell<Phase>,
    probe: Cell<Option<Gc<Probe>>>,
}

#[test]
fn a_cell_needs_no_default_and_its_handle_is_found() {
    on_a_new_thread(|| {
        let log = Rc::new(Log::default());
        let holder = Gc::new(HoldsCells {
            phase: Cell::new(Phase::Start),
            probe: Cell::new(Some(Probe::new(&log, 13))),
        });
        collect();
        assert_eq!(log.finalized.get(), 0);
        holder.phase.set(Phase::Finish);
        assert_eq!(holder.phase.get(), Phase::Finish);

        drop(holder);
        collect();
        assert_eq!(
            log.finalized.get(),
            1,
            "the cell's handle is found and freed with the holder"
        );
        assert_eq!(control::live_allocations(), 0);
    });
}

// ---- The empty traces

/// Holds one of each type that holds no handle.
#[derive(Trace, Finalize)]
struct HoldsNothingInTheHeap {
    pause: Duration,
    span: Range<u64>,
    thread: Option<JoinHandle<()>>,
}

#[test]
fn a_duration_a_range_and_a_join_handle_are_traced_and_hold_nothing() {
    on_a_new_thread(|| {
        let value = Gc::new(HoldsNothingInTheHeap {
            pause: Duration::from_millis(5),
            span: 3..9,
            thread: Some(std::thread::spawn(|| {})),
        });
        collect();
        assert_eq!(value.pause, Duration::from_millis(5));
        assert_eq!(value.span, 3..9);
        drop(value);
        collect();
        assert_eq!(control::live_allocations(), 0);
    });
}

#[cfg(feature = "crossbeam-channel")]
mod crossbeam {
    use super::*;

    /// Holds the sending end of a channel.
    #[derive(Trace, Finalize)]
    struct HoldsASender {
        sender: crossbeam_channel::Sender<u32>,
    }

    #[test]
    fn a_crossbeam_sender_is_traced_and_holds_nothing() {
        on_a_new_thread(|| {
            let (sender, receiver) = crossbeam_channel::unbounded();
            let holder = Gc::new(HoldsASender { sender });
            collect();
            holder.sender.send(3).unwrap();
            assert_eq!(receiver.recv().unwrap(), 3);
            drop(holder);
            collect();
            assert_eq!(control::live_allocations(), 0);
        });
    }
}
