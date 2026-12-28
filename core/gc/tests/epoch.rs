//! `control::epoch` is another number before, during and after a collection.
//!
//! This file belongs to the topic `keyed-cache` of the Preckster fork of Boa (see `PRECK.md`).

// Dependencies of `boa_gc` that are only linked here, not used.
use boa_macros as _;
#[cfg(feature = "crossbeam-channel")]
use crossbeam_channel as _;
use hashbrown as _;

use boa_gc::{Finalize, Gc, Trace, control, force_collect};
use std::{cell::Cell, rc::Rc};

#[derive(Trace)]
struct Notes {
    #[unsafe_ignore_trace]
    epoch: Rc<Cell<usize>>,
}

impl Finalize for Notes {
    fn finalize(&self) {
        self.epoch.set(control::epoch());
    }
}

fn changes_twice(collect: fn()) {
    let during = Rc::new(Cell::new(usize::MAX));
    drop(Gc::new(Notes {
        epoch: during.clone(),
    }));
    let (before, collections) = (control::epoch(), control::collections());
    collect();
    assert_eq!(control::collections(), collections + 1);
    assert_ne!(during.get(), usize::MAX, "the finalizer ran");
    assert_ne!(during.get(), before, "the start of a collection");
    assert_ne!(control::epoch(), during.get(), "the end of a collection");
    assert_ne!(control::epoch(), before);

    let after = control::epoch();
    drop(Gc::new(0_u8));
    assert_eq!(control::epoch(), after, "no collection, no change");
}

#[test]
fn a_full_collection() {
    control::set_young(usize::MAX);
    changes_twice(force_collect);
}

#[test]
fn a_young_collection() {
    control::set_young(usize::MAX);
    changes_twice(|| {
        let full = control::full_collections();
        control::set_young(0);
        drop(Gc::new(0_u8));
        control::set_young(usize::MAX);
        assert_eq!(control::full_collections(), full);
    });
}
