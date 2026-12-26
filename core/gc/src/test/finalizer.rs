//! A finalizer makes no handle: the collector does not mark again after the finalizers, and a
//! build with debug assertions stops at one that brings a dead value back.
//!
//! This file belongs to the topic `gc-second-marking` of the Preckster fork of Boa (see
//! `PRECK.md`).

use std::{cell::RefCell, rc::Rc};

use super::{Harness, run_test};
use crate::{Finalize, Gc, GcRefCell, Trace, WeakGc, force_collect};

/// Reads what it holds when it is finalized, and stores itself outside the heap if it has a
/// weak handle to itself.
#[derive(Trace)]
struct Phoenix {
    child: Gc<u32>,
    me: GcRefCell<Option<WeakGc<Phoenix>>>,
    #[unsafe_ignore_trace]
    seen: Rc<RefCell<Vec<u32>>>,
    #[unsafe_ignore_trace]
    outside: Rc<RefCell<Vec<Gc<Phoenix>>>>,
}

impl Finalize for Phoenix {
    fn finalize(&self) {
        self.seen.borrow_mut().push(*self.child);
        if let Some(me) = self.me.borrow().as_ref() {
            let me = me.upgrade().expect("is not cleared yet");
            self.outside.borrow_mut().push(me);
        }
    }
}

fn phoenix(seen: &Rc<RefCell<Vec<u32>>>) -> Gc<Phoenix> {
    Gc::new(Phoenix {
        child: Gc::new(7),
        me: GcRefCell::new(None),
        seen: seen.clone(),
        outside: Rc::default(),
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

#[test]
#[cfg(debug_assertions)]
fn a_finalizer_that_brings_its_value_back_is_found() {
    let ended = std::thread::spawn(|| {
        let phoenix = phoenix(&Rc::default());
        *phoenix.me.borrow_mut() = Some(WeakGc::new(&phoenix));
        drop(phoenix);
        force_collect();
    })
    .join();
    let message = ended.expect_err("the collection has to stop");
    let message = message.downcast_ref::<String>().expect("is a text");
    assert!(message.contains("a finalizer made a handle"), "{message}");
}
