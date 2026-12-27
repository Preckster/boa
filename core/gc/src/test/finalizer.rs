//! What a finalizer can do with the value that it is called on. What it keeps alive is tested in
//! `tests/brought_back.rs`.
//!
//! This file belongs to the topic `gc-second-marking` of the Preckster fork of Boa (see
//! `PRECK.md`).

use std::{cell::RefCell, rc::Rc};

use super::{Harness, run_test};
use crate::{Finalize, Gc, Trace, force_collect};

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
