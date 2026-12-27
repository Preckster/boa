//! What a finalizer keeps alive stays alive, with all that it holds and its ephemerons.
//!
//! This file belongs to the topic `gc-unwind-and-revival` of the Preckster fork of Boa (see
//! `PRECK.md`). Every test runs with a full collection and with a young one.

// Dependencies of `boa_gc` that are only linked here, not used.
use boa_macros as _;
#[cfg(feature = "crossbeam-channel")]
use crossbeam_channel as _;
use hashbrown as _;

use boa_gc::{
    Ephemeron, Finalize, Gc, GcRefCell, Trace, WeakGc, WeakMap,
    control::{self, live_allocations},
    force_collect,
};
use std::{cell::RefCell, rc::Rc};

type Outside<T> = Rc<RefCell<Vec<T>>>;
type Home = Gc<GcRefCell<Vec<Gc<u32>>>>;

/// What a [`Phoenix`] does when it is finalized.
#[derive(Clone, Copy, PartialEq)]
enum Does {
    Nothing,
    /// Makes a handle to itself, outside the heap.
    KeepsItself,
    /// Moves its handle to `child` into `home`, a value in the heap that is alive.
    MovesChildIntoTheHeap,
    /// Moves its handle to `child` outside the heap.
    MovesChildOut,
    /// Makes one more weak handle out of the one that it has, outside the heap.
    KeepsAWeakHandle,
}

#[derive(Trace)]
struct Phoenix {
    child: GcRefCell<Option<Gc<u32>>>,
    me: GcRefCell<Option<WeakGc<Phoenix>>>,
    home: GcRefCell<Option<Home>>,
    #[unsafe_ignore_trace]
    does: Does,
    #[unsafe_ignore_trace]
    kept: Outside<Gc<Phoenix>>,
    #[unsafe_ignore_trace]
    children: Outside<Gc<u32>>,
    #[unsafe_ignore_trace]
    weak: Outside<WeakGc<Phoenix>>,
}

impl Finalize for Phoenix {
    fn finalize(&self) {
        match self.does {
            Does::Nothing => {}
            Does::KeepsItself => {
                let me = self.me.borrow().as_ref().and_then(WeakGc::upgrade);
                self.kept.borrow_mut().extend(me);
            }
            Does::MovesChildIntoTheHeap => {
                if let Some(home) = self.home.borrow().as_ref() {
                    home.borrow_mut().extend(self.child.borrow_mut().take());
                }
            }
            Does::MovesChildOut => {
                self.children
                    .borrow_mut()
                    .extend(self.child.borrow_mut().take());
            }
            Does::KeepsAWeakHandle => {
                self.weak.borrow_mut().extend(self.me.borrow().clone());
            }
        }
    }
}

fn phoenix(does: Does) -> Gc<Phoenix> {
    let phoenix = Gc::new(Phoenix {
        child: GcRefCell::new(Some(Gc::new(7))),
        me: GcRefCell::new(None),
        home: GcRefCell::new(None),
        does,
        kept: Outside::default(),
        children: Outside::default(),
        weak: Outside::default(),
    });
    *phoenix.me.borrow_mut() = Some(WeakGc::new(&phoenix));
    phoenix
}

#[derive(Clone, Copy)]
enum Kind {
    Full,
    Young,
}

/// Drops `value` and runs one collection of this kind.
fn drop_and_collect<T>(value: T, kind: Kind) {
    match kind {
        Kind::Full => {
            drop(value);
            force_collect();
        }
        Kind::Young => {
            let before = control::full_collections();
            let collections = control::collections();
            control::set_young(0);
            drop(value);
            drop(Gc::new(0_u8));
            control::set_young(usize::MAX);
            assert_eq!(control::collections(), collections + 1);
            assert_eq!(control::full_collections(), before, "it was a young one");
        }
    }
}

/// Each test in a thread of its own, with a heap of its own.
fn with_each_kind(test: fn(Kind)) {
    for kind in [Kind::Full, Kind::Young] {
        std::thread::spawn(move || {
            control::set_young(usize::MAX);
            test(kind);
        })
        .join()
        .expect("the test passes");
    }
}

/// Uses up freed memory, so that a read of a value that was freed does not find it again.
fn churn() {
    let new: Vec<_> = (0..256_u32).map(|i| Gc::new(1000 + i)).collect();
    drop(new);
    force_collect();
}

fn collect_all_three_times() {
    for _ in 0..3 {
        force_collect();
    }
}

#[test]
fn a_value_that_its_finalizer_keeps_stays_with_what_it_holds_and_its_ephemerons() {
    with_each_kind(|kind| {
        let value = phoenix(Does::KeepsItself);
        let kept = value.kept.clone();
        let entry = Ephemeron::new(&value, Gc::new(5_u32));
        let weak = WeakGc::new(&value);
        let mut map = WeakMap::new();
        map.insert(&value, 9_u32);

        drop_and_collect(value, kind);
        churn();

        let value = kept.borrow_mut().pop().expect("the finalizer ran");
        assert_eq!(value.child.borrow().as_deref(), Some(&7));
        assert!(weak.upgrade().is_some());
        assert_eq!(entry.value().as_deref().map(|v| **v), Some(5));
        {
            let mapped = map.get(&value).expect("the key keeps its entry");
            assert_eq!(mapped.value().as_deref(), Some(&9));
        }

        // And it is collected as any other value once it is dropped again. Its finalizer runs
        // again, so it comes back once more.
        drop(value);
        force_collect();
        let value = kept.borrow_mut().pop().expect("it ran again");
        value.me.borrow_mut().take();
        drop(value);
        kept.borrow_mut().clear();
        drop(map);
        collect_all_three_times();
        assert!(!entry.has_value());
        assert!(weak.upgrade().is_none());
        drop((entry, weak));
        collect_all_three_times();
        assert_eq!(live_allocations(), 0);
    });
}

#[test]
fn a_handle_that_a_finalizer_moves_into_the_heap_keeps_its_target() {
    with_each_kind(|kind| {
        let home = Gc::new(GcRefCell::new(Vec::new()));
        let value = phoenix(Does::MovesChildIntoTheHeap);
        *value.home.borrow_mut() = Some(home.clone());
        let child = WeakGc::new(value.child.borrow().as_ref().expect("has one"));
        let entry = Ephemeron::new(value.child.borrow().as_ref().expect("has one"), 3_u32);

        drop_and_collect(value, kind);
        churn();

        assert_eq!(*home.borrow()[0], 7);
        assert!(child.upgrade().is_some());
        assert_eq!(entry.value().map(|v| *v), Some(3));

        drop(home);
        collect_all_three_times();
        assert!(child.upgrade().is_none());
        assert!(!entry.has_value());
        drop((child, entry));
        collect_all_three_times();
        assert_eq!(live_allocations(), 0);
    });
}

#[test]
fn a_handle_that_a_finalizer_moves_out_of_the_heap_keeps_its_target() {
    with_each_kind(|kind| {
        let value = phoenix(Does::MovesChildOut);
        let children = value.children.clone();
        let gone = WeakGc::new(&value);

        drop_and_collect(value, kind);
        churn();

        assert_eq!(*children.borrow()[0], 7);
        // Only what came back stays.
        assert!(gone.upgrade().is_none());

        children.borrow_mut().clear();
        drop(gone);
        collect_all_three_times();
        assert_eq!(live_allocations(), 0);
    });
}

#[test]
fn a_weak_handle_that_a_finalizer_makes_stays_good() {
    with_each_kind(|kind| {
        let value = phoenix(Does::KeepsAWeakHandle);
        let weak = value.weak.clone();

        drop_and_collect(value, kind);
        churn();

        let weak = weak.borrow_mut().pop().expect("the finalizer ran");
        assert!(
            weak.upgrade().is_none(),
            "the value itself did not come back"
        );
        drop(weak);
        collect_all_three_times();
        assert_eq!(live_allocations(), 0);
    });
}

#[test]
fn one_collection_frees_a_dead_key_and_what_only_its_value_held() {
    with_each_kind(|kind| {
        let key = Gc::new(1_u32);
        let entry = Ephemeron::new(&key, Gc::new(2_u32));

        drop_and_collect(key, kind);

        // The young kind allocates one value to start its collection.
        let extra = usize::from(matches!(kind, Kind::Young));
        assert_eq!(live_allocations(), 1 + extra, "only the ephemeron is left");
        drop(entry);
    });
}

#[test]
fn what_does_not_come_back_loses_its_ephemerons_all_the_same() {
    with_each_kind(|kind| {
        let back = phoenix(Does::KeepsItself);
        let kept = back.kept.clone();
        let gone = phoenix(Does::Nothing);
        let of_back = Ephemeron::new(&back, 1_u32);
        let of_gone = Ephemeron::new(&gone, 2_u32);

        drop_and_collect((back, gone), kind);

        assert_eq!(of_back.value().map(|v| *v), Some(1));
        assert!(!of_gone.has_value());
        kept.borrow_mut().clear();
    });
}

/// Keeps what it holds when it is finalized.
#[derive(Trace)]
struct Keeps<T: Trace + Clone + 'static> {
    held: T,
    #[unsafe_ignore_trace]
    out: Outside<T>,
}

impl<T: Trace + Clone + 'static> Finalize for Keeps<T> {
    fn finalize(&self) {
        self.out.borrow_mut().push(self.held.clone());
    }
}

#[test]
fn the_value_of_a_dead_ephemeron_keeps_what_it_holds() {
    with_each_kind(|kind| {
        let out = Outside::default();
        let key = Gc::new(1_u32);
        let entry = Ephemeron::new(
            &key,
            Keeps {
                held: Gc::new(7_u32),
                out: out.clone(),
            },
        );

        drop_and_collect(key, kind);
        churn();

        assert_eq!(out.borrow().len(), 1, "finalized once");
        assert_eq!(*out.borrow()[0], 7);
        assert!(!entry.has_value());

        out.borrow_mut().clear();
        drop(entry);
        collect_all_three_times();
        assert_eq!(live_allocations(), 0);
    });
}

#[test]
fn the_value_of_a_dead_entry_of_a_weak_map_keeps_what_it_holds() {
    with_each_kind(|kind| {
        let out = Outside::default();
        let key = Gc::new(1_u32);
        let mut map = WeakMap::new();
        map.insert(
            &key,
            Keeps {
                held: Gc::new(7_u32),
                out: out.clone(),
            },
        );

        drop_and_collect(key, kind);
        churn();

        assert_eq!(out.borrow().len(), 1, "finalized once");
        assert_eq!(*out.borrow()[0], 7);

        out.borrow_mut().clear();
        drop(map);
        collect_all_three_times();
        assert_eq!(live_allocations(), 0);
    });
}

#[test]
fn a_shared_pointer_that_a_finalizer_keeps_keeps_its_target() {
    with_each_kind(|kind| {
        let out = Outside::default();
        let held = Gc::new(7_u32);
        let weak = WeakGc::new(&held);
        let value = Gc::new(Keeps {
            held: Rc::new(held),
            out: out.clone(),
        });

        drop_and_collect(value, kind);
        churn();

        assert_eq!(**out.borrow()[0], 7);
        assert!(weak.upgrade().is_some());

        out.borrow_mut().clear();
        drop(weak);
        collect_all_three_times();
        assert_eq!(live_allocations(), 0);
    });
}

#[test]
fn a_collection_in_which_something_came_back_is_counted() {
    with_each_kind(|kind| {
        let value = phoenix(Does::Nothing);
        drop_and_collect(value, kind);
        assert_eq!(control::brought_back(), 0);

        let value = phoenix(Does::KeepsItself);
        let kept = value.kept.clone();
        drop_and_collect(value, kind);
        assert_eq!(control::brought_back(), 1);
        kept.borrow_mut().clear();
    });
}

/// An old ephemeron that got its key late (`Gc::new_cyclic` with a collection inside) is not among
/// the new ones. Its key dies in a young collection in which something else comes back: the second
/// marking has to look at it too, or it keeps a key that is freed.
#[test]
fn a_late_ephemeron_is_emptied_when_its_key_dies_in_a_collection_with_a_revival() {
    std::thread::spawn(|| {
        control::set_young(usize::MAX);
        let mut weak = None;
        control::set_young(0);
        let key = Gc::new_cyclic(|me: &WeakGc<u32>| {
            weak = Some(me.clone());
            // A young collection: the box of `me` survives it and is old.
            drop(Gc::new(0_u8));
            7
        });
        control::set_young(usize::MAX);
        let weak = weak.expect("was set");
        assert_eq!(weak.upgrade().as_deref(), Some(&7));

        let value = phoenix(Does::KeepsItself);
        let kept = value.kept.clone();
        drop_and_collect((key, value), Kind::Young);
        churn();

        assert_eq!(kept.borrow().len(), 1, "the other value came back");
        assert!(weak.upgrade().is_none(), "the ephemeron lost its key");

        let value = kept.borrow_mut().pop().expect("is there");
        value.me.borrow_mut().take();
        drop((value, weak));
        collect_all_three_times();
        assert_eq!(live_allocations(), 0);
    })
    .join()
    .expect("the test passes");
}

/// Brings back the key of an ephemeron that it holds.
#[derive(Trace)]
struct KeepsKey {
    entry: Ephemeron<u32, Gc<u32>>,
    #[unsafe_ignore_trace]
    out: Outside<Gc<u32>>,
}

impl Finalize for KeepsKey {
    fn finalize(&self) {
        self.out.borrow_mut().extend(self.entry.key());
    }
}

#[test]
fn a_key_that_comes_back_through_a_dead_ephemeron_keeps_its_ephemerons() {
    with_each_kind(|kind| {
        let out = Outside::default();
        let key = Gc::new(7_u32);
        let other = Ephemeron::new(&key, Gc::new(8_u32));
        let value = Gc::new(KeepsKey {
            entry: Ephemeron::new(&key, Gc::new(9_u32)),
            out: out.clone(),
        });

        drop_and_collect((key, value), kind);
        churn();

        assert_eq!(*out.borrow()[0], 7);
        assert_eq!(other.value().map(|v| **v), Some(8));

        out.borrow_mut().clear();
        drop(other);
        collect_all_three_times();
        assert_eq!(live_allocations(), 0);
    });
}

/// Keeps what it holds, with a `Trace` from `custom_trace!`.
struct KeepsByMacro {
    held: Gc<u32>,
    out: Outside<Gc<u32>>,
}

impl Finalize for KeepsByMacro {
    fn finalize(&self) {
        self.out.borrow_mut().push(self.held.clone());
    }
}

// SAFETY: the one handle in the heap is reported; `out` is outside of it.
unsafe impl Trace for KeepsByMacro {
    boa_gc::custom_trace!(this, mark, {
        mark(&this.held);
    });
}

#[test]
fn a_finalizer_beside_custom_trace_keeps_what_the_value_holds() {
    with_each_kind(|kind| {
        let out = Outside::default();
        let value = Gc::new(KeepsByMacro {
            held: Gc::new(7_u32),
            out: out.clone(),
        });

        drop_and_collect(value, kind);
        churn();

        assert_eq!(control::brought_back(), 1);
        assert_eq!(*out.borrow()[0], 7);

        out.borrow_mut().clear();
        collect_all_three_times();
        assert_eq!(live_allocations(), 0);
    });
}
