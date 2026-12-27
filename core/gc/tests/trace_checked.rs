//! A build with debug assertions stops at a type whose `trace` and `trace_non_roots` report
//! different handles, and at a target for which more handles are reported than there are. A handle
//! that is reported twice is not noticed otherwise: `two_owners_and_a_handle_outside` shows that.
//!
//! This file belongs to the topic `gc-young` of the Preckster fork of Boa (see `PRECK.md`). A test
//! of a wrong type runs itself again in a process of its own, which has to end in the collection.
#![cfg(debug_assertions)]

// Dependencies of `boa_gc` that are only linked here, not used.
use boa_macros as _;
#[cfg(feature = "crossbeam-channel")]
use crossbeam_channel as _;
use hashbrown as _;

use boa_gc::{Ephemeron, Finalize, Gc, GcRefCell, Trace, Tracer, WeakGc, control, force_collect};
use std::{mem::forget, process::Command, rc::Rc};

const CHILD: &str = "BOA_GC_TRACE_CHILD";
const NOT_TRACED: &str = "`trace` leaves out handles that its `trace_non_roots` counts";
const NOT_COUNTED: &str = "`trace` finds handles that its `trace_non_roots` leaves out, or one";

/// Reports its handle only in the methods that it is told to.
struct Reports<T: Trace> {
    handle: T,
    trace: bool,
    count: bool,
}

impl<T: Trace> Finalize for Reports<T> {}

// SAFETY: none, it is wrong on purpose. No test uses the handle after a collection.
unsafe impl<T: Trace> Trace for Reports<T> {
    unsafe fn trace(&self, tracer: &mut Tracer) {
        if self.trace {
            // SAFETY: called by the collector only.
            unsafe { self.handle.trace(tracer) };
        }
    }

    unsafe fn trace_non_roots(&self) {
        if self.count {
            // SAFETY: called by the collector only.
            unsafe { self.handle.trace_non_roots() };
        }
    }

    fn run_finalizer(&self) {
        self.handle.run_finalizer();
    }
}

/// A shared owner that reports what it holds although it is shared.
struct AlwaysReports(Rc<Gc<u32>>);

impl Finalize for AlwaysReports {}

// SAFETY: none, as above.
unsafe impl Trace for AlwaysReports {
    unsafe fn trace(&self, tracer: &mut Tracer) {
        // SAFETY: called by the collector only.
        unsafe { Gc::trace(&self.0, tracer) };
    }

    unsafe fn trace_non_roots(&self) {
        // SAFETY: called by the collector only.
        unsafe { Gc::trace_non_roots(&self.0) };
    }

    fn run_finalizer(&self) {
        Gc::run_finalizer(&self.0);
    }
}

fn not_traced<T: Trace>(handle: T) -> Reports<T> {
    Reports {
        handle,
        trace: false,
        count: true,
    }
}

/// Runs one young collection.
fn collect_young() {
    let (all, full) = (control::collections(), control::full_collections());
    control::set_young(0);
    while control::collections() == all {
        drop(Gc::new(0_u8));
    }
    control::set_young(usize::MAX);
    assert_eq!(control::full_collections(), full);
}

/// Runs `test` in a process of its own, which has to end inside of it with `message`.
fn stops(name: &str, message: &str, test: fn()) {
    if std::env::var_os(CHILD).is_some() {
        test();
        // Ends well, which is wrong, and without a drop: a target may be freed.
        std::process::exit(0);
    }

    let output = Command::new(std::env::current_exe().expect("this test binary"))
        .args([name, "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .output()
        .expect("runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "no check stopped: {stderr}");
    assert!(stderr.contains(message), "{stderr}");
}

#[test]
fn a_young_collection_stops_at_a_handle_that_trace_leaves_out() {
    stops(
        "a_young_collection_stops_at_a_handle_that_trace_leaves_out",
        NOT_TRACED,
        || {
            forget(Gc::new(not_traced(Gc::new(5_u32))));
            collect_young();
        },
    );
}

#[test]
fn a_full_collection_stops_at_a_handle_that_trace_leaves_out() {
    stops(
        "a_full_collection_stops_at_a_handle_that_trace_leaves_out",
        NOT_TRACED,
        || {
            forget(Gc::new(not_traced(Gc::new(5_u32))));
            force_collect();
        },
    );
}

/// A young collection does not look at the old owner, and only the next full one would free the
/// target. The check finds it before.
#[test]
fn a_young_collection_stops_at_a_handle_that_an_old_value_leaves_out() {
    stops(
        "a_young_collection_stops_at_a_handle_that_an_old_value_leaves_out",
        NOT_TRACED,
        || {
            let owner = Gc::new(GcRefCell::new(None));
            collect_young();
            *owner.borrow_mut() = Some(not_traced(Gc::new(5_u32)));
            forget(owner);
            collect_young();
        },
    );
}

#[test]
fn a_collection_stops_at_a_weak_handle_that_trace_leaves_out() {
    stops(
        "a_collection_stops_at_a_weak_handle_that_trace_leaves_out",
        NOT_TRACED,
        || {
            let target = Gc::new(5_u32);
            forget(Gc::new(not_traced(WeakGc::new(&target))));
            forget(target);
            force_collect();
        },
    );
}

#[test]
fn a_collection_stops_at_a_handle_that_the_value_of_an_ephemeron_leaves_out() {
    stops(
        "a_collection_stops_at_a_handle_that_the_value_of_an_ephemeron_leaves_out",
        NOT_TRACED,
        || {
            let key = Gc::new(5_u32);
            forget(Ephemeron::new(&key, not_traced(Gc::new(6_u32))));
            forget(key);
            force_collect();
        },
    );
}

#[test]
fn a_collection_stops_at_a_handle_that_is_not_counted() {
    stops(
        "a_collection_stops_at_a_handle_that_is_not_counted",
        NOT_COUNTED,
        || {
            forget(Gc::new(Reports {
                handle: Gc::new(5_u32),
                trace: true,
                count: false,
            }));
            force_collect();
        },
    );
}

#[test]
fn a_collection_stops_at_a_handle_that_two_owners_report() {
    stops(
        "a_collection_stops_at_a_handle_that_two_owners_report",
        NOT_COUNTED,
        || {
            let shared = Rc::new(Gc::new(5_u32));
            forget(Gc::new(AlwaysReports(shared.clone())));
            forget(Gc::new(AlwaysReports(shared)));
            force_collect();
        },
    );
}

/// The limit of the check: two dead owners report the handle that they share, and `target` is one
/// more. Two handles are reported and two are there, so nothing stops, and the value is freed
/// although `target` holds it. Only a shared owner that reports nothing prevents this.
fn two_owners_and_a_handle_outside(collect: fn()) {
    let target = Gc::new(5_u32);
    let weak = WeakGc::new(&target);
    let shared = Rc::new(target.clone());
    let one = Gc::new(AlwaysReports(shared.clone()));
    let two = Gc::new(AlwaysReports(shared));
    drop((one, two));
    collect();
    let freed = weak.upgrade().is_none();
    // What it points to is gone, so it may not be dropped.
    forget(target);
    assert!(
        freed,
        "kept now: change the text here, in `check.rs` and at `Collector`"
    );
}

#[test]
fn a_full_collection_does_not_notice_two_owners_if_there_is_another_handle() {
    two_owners_and_a_handle_outside(force_collect);
}

#[test]
fn a_young_collection_does_not_notice_two_owners_if_there_is_another_handle() {
    two_owners_and_a_handle_outside(collect_young);
}

/// What is unusual and right: a handle held twice, one in a cell that is borrowed, a weak handle,
/// and the value of an ephemeron whose key is dead.
#[test]
fn right_types_pass() {
    let target = Gc::new(5_u32);
    let twice = Gc::new(vec![target.clone(), target.clone()]);
    let weak = Gc::new(WeakGc::new(&target));
    let cell = Gc::new(GcRefCell::new(target.clone()));
    let borrowed = cell.borrow_mut();
    let key = Gc::new(6_u32);
    let ephemeron = Ephemeron::new(&key, target.clone());
    drop(key);
    collect_young();
    assert!(ephemeron.value().is_none());
    force_collect();
    drop(borrowed);
    force_collect();
    assert!(weak.upgrade().is_some());
    assert_eq!((*twice[1], **cell.borrow()), (5, 5));
}

/// Keeps what it holds, and its `run_finalizer` does not tell the collector that a finalizer ran.
struct KeepsUnnoticed(Gc<u32>);

impl Finalize for KeepsUnnoticed {
    fn finalize(&self) {
        forget(self.0.clone());
    }
}

// SAFETY: it reports its handle. `run_finalizer` is wrong on purpose.
unsafe impl Trace for KeepsUnnoticed {
    unsafe fn trace(&self, tracer: &mut Tracer) {
        // SAFETY: called by the collector only.
        unsafe { self.0.trace(tracer) };
    }

    unsafe fn trace_non_roots(&self) {
        // SAFETY: called by the collector only.
        unsafe { self.0.trace_non_roots() };
    }

    fn run_finalizer(&self) {
        // Right is `boa_gc::finalize_one(self)`.
        self.finalize();
    }
}

#[test]
fn a_collection_stops_at_a_finalizer_that_kept_something_unnoticed() {
    stops(
        "a_collection_stops_at_a_finalizer_that_kept_something_unnoticed",
        "not by `finalize_one`",
        || {
            drop(Gc::new(KeepsUnnoticed(Gc::new(5_u32))));
            force_collect();
        },
    );
}
