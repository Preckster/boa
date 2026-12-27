//! What a finalizer can do with the value that it is called on. What it keeps alive is tested in
//! `tests/brought_back.rs`.
//!
//! This file belongs to the topic `gc-second-marking` of the Preckster fork of Boa (see
//! `PRECK.md`).

use std::{cell::RefCell, rc::Rc};

use super::{Harness, run_test};
use crate::{
    Finalize, Gc, GcRefCell, Trace, custom_trace, empty_finalize, empty_trace, force_collect,
    trace::take_finalized,
};

/// Reads what it holds when it is finalized.
#[derive(Trace)]
struct Phoenix {
    child: Gc<u32>,
    #[unsafe_ignore_trace]
    seen: Rc<RefCell<Vec<u32>>>,
}

impl Finalize for Phoenix {
    fn finalize(&self) {
        self.seen.borrow_mut().push(*self.child);
    }
}

fn phoenix(seen: &Rc<RefCell<Vec<u32>>>) -> Gc<Phoenix> {
    Gc::new(Phoenix {
        child: Gc::new(7),
        seen: seen.clone(),
    })
}

#[test]
fn a_finalizer_can_read_what_the_value_holds() {
    run_test(|| {
        let seen = Rc::default();
        drop(phoenix(&seen));
        force_collect();
        assert_eq!(*seen.borrow(), [7]);
        Harness::assert_empty_gc();
    });
}

#[derive(Trace, Finalize)]
struct Derived<T: Trace> {
    value: T,
    handle: Option<Gc<u32>>,
}

struct SaysEmpty;

impl Finalize for SaysEmpty {
    empty_finalize!();
}

// SAFETY: It holds nothing.
unsafe impl Trace for SaysEmpty {
    empty_trace!();
}

/// Its finalizer does nothing either, but it does not say so.
struct SaysNothing;

impl Finalize for SaysNothing {}

// SAFETY: It holds nothing.
unsafe impl Trace for SaysNothing {
    empty_trace!();
}

/// Has a finalizer of its own, and a `Trace` from `custom_trace!`.
struct ByMacro(Gc<u32>);

impl Finalize for ByMacro {
    fn finalize(&self) {}
}

// SAFETY: It reports the one handle that it holds.
unsafe impl Trace for ByMacro {
    custom_trace!(this, mark, {
        mark(&this.0);
    });
}

/// Has a finalizer of its own, and the form of the derive for a type without handles.
#[derive(Trace)]
#[boa_gc(unsafe_empty_trace)]
struct NoHandles;

impl Finalize for NoHandles {
    fn finalize(&self) {}
}

/// Whether the collector takes a finalizer to have run on `value` or on something in it.
fn finalizes<T: Trace>(value: &T) -> bool {
    take_finalized();
    value.run_finalizer();
    take_finalized()
}

#[test]
fn only_a_finalizer_that_may_do_something_is_noted() {
    run_test(|| {
        let handle = || Some(Gc::new(1));
        assert!(!finalizes(&Derived {
            value: (Box::new(1), vec![handle()], SaysEmpty),
            handle: handle(),
        }));
        assert!(!finalizes(&GcRefCell::new(Rc::new(RefCell::new(handle())))));

        assert!(finalizes(&SaysNothing));
        assert!(finalizes(&ByMacro(Gc::new(1))));
        assert!(finalizes(&NoHandles));
        assert!(finalizes(&Derived {
            value: vec![Some(Box::new(GcRefCell::new(SaysNothing)))],
            handle: None,
        }));
        assert!(finalizes(&*phoenix(&Rc::default())));

        // A handle is the end: what it leads to is finalized when it is dead itself.
        assert!(!finalizes(&phoenix(&Rc::default())));
    });
}

#[test]
fn a_finalizer_runs_among_values_that_have_none() {
    run_test(|| {
        let seen = Rc::default();
        drop(Gc::new(Derived {
            value: vec![SaysEmpty],
            handle: None,
        }));
        drop(Gc::new(Derived {
            value: phoenix(&seen),
            handle: None,
        }));
        drop(Gc::new(SaysEmpty));
        force_collect();
        assert_eq!(*seen.borrow(), [7]);
        Harness::assert_empty_gc();
    });
}
