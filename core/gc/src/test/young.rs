//! Young collections: what they free, what they leave to a full one, and that nothing reachable
//! goes, however an old object came to hold a new one.
//!
//! In a build with debug assertions each collection here is also checked against a marking of the
//! whole heap (`check.rs`).
//!
//! This file belongs to the topic `gc-young` of the Preckster fork of Boa (see `PRECK.md`).

use std::{cell::Cell, rc::Rc};

use super::{Harness, run_test};
use crate::{
    BOA_GC, Ephemeron, Finalize, Gc, GcRefCell, Trace, WeakGc, WeakMap, control, external_memory,
    force_collect,
};

const MIB: usize = 1 << 20;

/// Runs one young collection. It leaves one small new allocation behind.
#[track_caller]
pub(super) fn collect_young() {
    let (all, full) = (control::collections(), control::full_collections());
    control::set_threshold(usize::MAX);
    control::set_young(0);
    while control::collections() == all {
        drop(Gc::new(0_u8));
    }
    control::set_young(usize::MAX);
    assert_eq!(control::collections(), all + 1);
    assert_eq!(control::full_collections(), full);
}

/// Counts its drops and its finalizers, and holds others.
#[derive(Trace)]
#[boa_gc(unsafe_no_drop)]
pub(super) struct Node {
    pub(super) id: usize,
    pub(super) next: GcRefCell<Vec<Gc<Node>>>,
    #[unsafe_ignore_trace]
    counts: Rc<Counts>,
}

#[derive(Default)]
pub(super) struct Counts {
    pub(super) dropped: Cell<usize>,
    finalized: Cell<usize>,
}

impl Finalize for Node {
    fn finalize(&self) {
        self.counts.finalized.set(self.counts.finalized.get() + 1);
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.counts.dropped.set(self.counts.dropped.get() + 1);
    }
}

pub(super) fn node(id: usize, counts: &Rc<Counts>) -> Gc<Node> {
    Gc::new(Node {
        id,
        next: GcRefCell::default(),
        counts: counts.clone(),
    })
}

#[test]
fn a_new_object_that_only_an_old_one_holds_stays() {
    run_test(|| {
        let counts = Rc::default();
        let old = node(0, &counts);
        collect_young();

        // Written after `old` has become old, and with one more behind it.
        let new = node(1, &counts);
        new.next.borrow_mut().push(node(2, &counts));
        old.next.borrow_mut().push(new);
        collect_young();
        assert_eq!(counts.dropped.get(), 0);
        assert_eq!(old.next.borrow()[0].next.borrow()[0].id, 2);

        old.next.borrow_mut().clear();
        force_collect();
        assert_eq!((counts.dropped.get(), counts.finalized.get()), (2, 2));
        drop(old);
        force_collect();
        Harness::assert_empty_gc();
    });
}

#[test]
fn a_young_collection_frees_new_cycles_and_leaves_old_garbage() {
    run_test(|| {
        let counts = Rc::default();
        let cycle = |id| {
            let (a, b) = (node(id, &counts), node(id + 1, &counts));
            a.next.borrow_mut().push(b.clone());
            b.next.borrow_mut().push(a.clone());
            a
        };

        let old = cycle(0);
        collect_young();
        drop(old);
        drop(cycle(2));
        collect_young();
        assert_eq!((counts.dropped.get(), counts.finalized.get()), (2, 2));

        force_collect();
        assert_eq!((counts.dropped.get(), counts.finalized.get()), (4, 4));
        Harness::assert_empty_gc();
    });
}

/// Handles from new objects to an old one must leave no trace in its count, neither those of objects
/// that live nor those of objects that die.
#[test]
fn an_old_object_that_only_the_stack_holds_survives_a_full_collection() {
    run_test(|| {
        let counts = Rc::default();
        let old = node(0, &counts);
        collect_young();

        let mut kept = Vec::new();
        for id in 1..10 {
            for keep in [false, true] {
                let new = node(id, &counts);
                new.next.borrow_mut().push(old.clone());
                if keep {
                    kept.push(new);
                }
            }
            collect_young();
        }
        assert_eq!(counts.dropped.get(), 9);

        drop(kept);
        force_collect();
        assert_eq!(counts.dropped.get(), 18);
        assert_eq!(old.id, 0);
        assert!(old.next.borrow().is_empty());

        drop(old);
        force_collect();
        assert_eq!((counts.dropped.get(), counts.finalized.get()), (19, 19));
        Harness::assert_empty_gc();
    });
}

#[test]
fn weak_handles_to_new_objects_are_emptied() {
    run_test(|| {
        let old = Gc::new(1_u32);
        let old_weak = WeakGc::new(&old);
        collect_young();

        let new = Gc::new(2_u32);
        let (new_weak, weak_to_old) = (WeakGc::new(&new), WeakGc::new(&old));
        collect_young();
        assert_eq!(new_weak.upgrade().as_deref(), Some(&2));

        // `new` is old now, so only a full collection finds that it is gone.
        drop(new);
        let dies = WeakGc::new(&Gc::new(3_u32));
        collect_young();
        assert!(dies.upgrade().is_none());
        assert_eq!(old_weak.upgrade().as_deref(), Some(&1));
        assert_eq!(weak_to_old.upgrade().as_deref(), Some(&1));
        assert!(new_weak.upgrade().is_some());

        force_collect();
        assert!(new_weak.upgrade().is_none());
        assert_eq!(old_weak.upgrade().as_deref(), Some(&1));
    });
}

/// A chain of ephemerons in which each value holds the next key, seen from the last to the first,
/// so that the marking has to go round more than once.
#[test]
fn a_chain_of_ephemerons_lives_and_dies_with_its_first_key() {
    for aged in [false, true] {
        run_test(move || chain(aged));
    }
}

fn chain(aged: bool) {
    let counts = Rc::default();
    let keys: Vec<_> = (0..5).map(|id| node(id, &counts)).collect();
    let chain: Vec<_> = (0..4)
        .rev()
        .map(|i| Ephemeron::new(&keys[i], keys[i + 1].clone()))
        .collect();
    let first = keys[0].clone();
    drop(keys);
    if aged {
        collect_young();
        assert_eq!(counts.dropped.get(), 0);
        assert!(chain.iter().all(Ephemeron::has_value));
    }

    drop(first);
    collect_young();
    if aged {
        assert_eq!(counts.dropped.get(), 0);
        force_collect();
    }
    assert!(!chain.iter().any(Ephemeron::has_value));
    assert_eq!(counts.dropped.get(), 5);
}

#[test]
fn an_old_weak_map_loses_new_entries_whose_key_dies() {
    run_test(|| {
        let counts = Rc::default();
        let mut map = WeakMap::new();
        let old = node(0, &counts);
        map.insert(&old, node(1, &counts));
        collect_young();

        let kept = node(2, &counts);
        map.insert(&kept, node(3, &counts));
        // The value holds its own key, which does not keep it.
        let key = node(4, &counts);
        let value = node(5, &counts);
        value.next.borrow_mut().push(key.clone());
        map.insert(&key, value);
        drop(key);
        collect_young();
        assert_eq!(counts.dropped.get(), 2);
        assert!(map.contains_key(&old) && map.contains_key(&kept));

        // The emptied entry is in the way of nothing, also when the table grows.
        let more: Vec<_> = (6..200).map(|id| node(id, &counts)).collect();
        for key in &more {
            assert!(!map.contains_key(key));
            map.insert(key, node(0, &counts));
        }
        collect_young();
        assert!(more.iter().all(|key| map.contains_key(key)));
        let value = map.get(&kept).expect("is there").value().map(|v| v.id);
        assert_eq!(value, Some(3));

        // A new map that dies is taken off the list by a young collection.
        let maps = || BOA_GC.with(|gc| gc.borrow().weak_maps.len());
        assert_eq!(maps(), 1);
        let mut dies = WeakMap::new();
        dies.insert(&old, 1_u32);
        assert_eq!(maps(), 2);
        drop(dies);
        collect_young();
        assert_eq!(maps(), 1);

        drop((map, more, kept, old));
        force_collect();
        assert_eq!(maps(), 0);
        // The box by which a map is known goes one collection after it.
        force_collect();
        Harness::assert_empty_gc();
    });
}

/// The box of the weak handle is made before the value. With a collection between the two, it is
/// old when it gets a new key.
#[test]
fn a_weak_handle_of_new_cyclic_that_became_old_is_emptied() {
    for collected in [false, true] {
        run_test(move || {
            let mut weak = None;
            let value = Gc::new_cyclic(|me: &WeakGc<u32>| {
                weak = Some(me.clone());
                if collected {
                    collect_young();
                }
                7
            });
            let weak = weak.expect("was set");
            assert_eq!(weak.upgrade().as_deref(), Some(&7));
            let late = BOA_GC.with(|gc| gc.borrow().late.len());
            assert_eq!(late, usize::from(collected));

            drop(value);
            collect_young();
            assert!(weak.upgrade().is_none());
        });
    }
}

#[test]
fn a_young_collection_runs_after_so_many_new_bytes() {
    run_test(|| {
        assert_eq!(control::young(), 8 * MIB);
        control::set_young(16 * MIB);
        // So much is alive that the threshold is far away.
        let _root = Gc::new(0_u8);
        external_memory::add(100 * MIB);
        drop(Gc::new(0_u8));
        assert_eq!(
            (control::collections(), control::full_collections()),
            (1, 1)
        );

        // In the heap: 40 MiB of garbage.
        for _ in 0..40 * 1024 {
            drop(Gc::new([0_u8; 1024]));
        }
        assert_eq!(
            (control::collections(), control::full_collections()),
            (3, 1)
        );
        let (seen, survived) = control::young_bytes();
        assert!(seen > 32 * MIB && survived < MIB, "{seen}, {survived}");

        // Reported outside it.
        external_memory::allocated(17 * MIB);
        drop(Gc::new(0_u8));
        assert_eq!(
            (control::collections(), control::full_collections()),
            (4, 1)
        );

        // Not while the growth rule is off.
        control::set_growth(false);
        external_memory::allocated(17 * MIB);
        drop(Gc::new(0_u8));
        assert_eq!(control::collections(), 4);
    });
}

fn report_in_small_blocks(bytes: usize) {
    for _ in 0..bytes / 1024 {
        external_memory::allocated(1024);
    }
}

/// Reported memory of objects that survive counts towards the next full collection.
#[test]
fn what_survivors_hold_outside_the_heap_is_not_forgotten() {
    run_test(|| {
        let collections = |keep: bool| {
            let mut kept = vec![Gc::new([0_u8; 1024])];
            force_collect();
            control::set_threshold(30 * MIB);
            let before = (control::collections(), control::full_collections());
            for _ in 0..4 {
                // Half of the new bytes survive, or nothing.
                let new = Gc::new([0_u8; 1024]);
                drop(Gc::new([0_u8; 1024]));
                if keep {
                    kept.push(new);
                }
                report_in_small_blocks(17 * MIB);
            }
            (
                control::collections() - before.0,
                control::full_collections() - before.1,
            )
        };
        // Each round brings a collection, except the first.
        let (dies, lives) = (collections(false), collections(true));
        assert_eq!(dies, (3, 0));
        assert_eq!(lives.0, 3);
        assert!(lives.1 >= 1, "{lives:?}");
    });
}

/// More than 128 `MiB` of reports bring a full collection below the threshold, whatever survives.
#[test]
fn much_memory_outside_the_heap_brings_a_full_collection() {
    run_test(|| {
        // Each allocation after the first runs a collection. The first 8 report 136 MiB.
        for i in 1..=10 {
            // The full collection sets a new threshold, which 17 MiB would pass.
            control::set_threshold(usize::MAX);
            drop(Gc::new([0_u8; 1024]));
            report_in_small_blocks(17 * MIB);
            assert_eq!(control::collections(), i - 1);
            assert_eq!(control::full_collections(), usize::from(i >= 9));
        }
    });
}

/// One large block is kept for many small objects that die. By its share of the new bytes it would
/// count for next to nothing.
#[test]
fn a_large_block_outside_the_heap_is_charged_whole() {
    run_test(|| {
        control::set_threshold(100 * MIB);
        let mut kept = Vec::new();
        for _ in 0..13 {
            kept.push(Gc::new(0_u8));
            for _ in 0..100 {
                drop(Gc::new([0_u8; 1024]));
            }
            external_memory::allocated(9 * MIB);
        }
        // Each round but the first begins with a collection. The twelfth of them passes 100 MiB.
        assert_eq!(control::collections(), 12);
        assert_eq!(control::full_collections(), 1);
    });
}

/// Large blocks outside the heap bring a young collection when the heap has next to nothing new. That
/// this little survives says nothing about the blocks to come.
#[test]
fn young_collections_do_not_rest_after_a_small_one() {
    run_test(|| {
        control::set_threshold(usize::MAX);
        let mut kept = Vec::new();
        for _ in 0..13 {
            kept.push(Gc::new([0_u8; 1024]));
            external_memory::allocated(9 * MIB);
        }
        // Each round but the first begins with a collection.
        assert_eq!(control::collections(), 12);
        assert_eq!(control::full_collections(), 0);
    });
}

#[test]
fn young_collections_rest_when_nearly_all_survives() {
    run_test(|| {
        let collections = |every: usize| {
            force_collect();
            control::set_threshold(usize::MAX);
            let before = control::collections();
            let mut kept = Vec::new();
            for i in 0..40 * 1024 {
                let new = Gc::new([0_u8; 1024]);
                if i % every != 0 {
                    kept.push(new);
                }
            }
            control::collections() - before
        };
        // One in ten dies: one young collection, and no more before a full one.
        assert_eq!(collections(10), 1);
        assert_eq!(collections(10), 1);
        // One in three.
        assert_eq!(collections(3), 5);
    });
}

/// How long the allocator waits before it looks again belongs to the heap that a shutdown frees.
#[test]
fn a_young_collection_runs_in_time_after_a_shutdown() {
    run_test(|| {
        control::set_threshold(usize::MAX);
        // Everything survives, so the young collections rest after the first one, and the allocator
        // looks again only above the more than 30 MiB that are new by the end.
        let mut kept = Vec::new();
        for _ in 0..40 * 1024 {
            kept.push(Gc::new([0_u8; 1024]));
        }
        assert_eq!(control::collections(), 1);
        drop(kept);

        // SAFETY: no handle to the heap of this thread is left.
        unsafe { control::shutdown() };
        Harness::assert_empty_gc();

        for _ in 0..9 * 1024 {
            drop(Gc::new([0_u8; 1024]));
        }
        assert_eq!(
            (control::collections(), control::full_collections()),
            (2, 0)
        );
    });
}

/// Random numbers, the same for the same seed (xorshift).
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 33).expect("31 bits") % limit
    }
}

/// Walks everything that `roots` reach. A freed node would be read here.
fn walk(roots: &[Gc<Node>], ids: usize) -> usize {
    let mut seen = vec![false; ids];
    let mut queue: Vec<Gc<Node>> = roots.to_vec();
    let mut count = 0;
    while let Some(node) = queue.pop() {
        if !std::mem::replace(&mut seen[node.id], true) {
            count += 1;
            queue.extend(node.next.borrow().iter().cloned());
        }
    }
    count
}

/// Programs that make, link, unlink and drop objects, weak handles and entries of a weak map, with
/// young and full collections at random moments.
#[test]
#[cfg_attr(miri, ignore)]
fn random_programs_lose_nothing_and_leave_nothing() {
    random_programs(|| {}, collect_young, 0);
}

/// Each program runs on a thread of its own, after `prepare`. `collect` runs a young collection.
/// At least so many `cycles` of a full collection in slices have to end in each.
pub(super) fn random_programs(prepare: fn(), collect: fn(), cycles: usize) {
    for seed in 1..=200 {
        run_test(move || {
            prepare();
            let mut random = Random(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed));
            let counts = Rc::<Counts>::default();
            let mut roots: Vec<Gc<Node>> = Vec::new();
            let mut weak: Vec<(usize, WeakGc<Node>)> = Vec::new();
            let mut map: WeakMap<Node, Gc<Node>> = WeakMap::new();
            let mut made = 0;
            for _ in 0..1500 {
                let mut any =
                    || (!roots.is_empty()).then(|| roots[random.below(roots.len())].clone());
                let (a, b) = (any(), any());
                match (random.below(12), a, b) {
                    (0..=3, a, _) => {
                        let new = node(made, &counts);
                        made += 1;
                        if let Some(a) = a {
                            // Held by another object, an old one perhaps, and not by the stack.
                            a.next.borrow_mut().push(new);
                        } else {
                            roots.push(new);
                        }
                    }
                    (4, ..) => {
                        roots.push(node(made, &counts));
                        made += 1;
                    }
                    (5, Some(a), Some(b)) => a.next.borrow_mut().push(b),
                    (6, Some(a), _) => {
                        let next = a.next.borrow().last().cloned();
                        roots.extend(next);
                    }
                    (7, Some(a), _) => a.next.borrow_mut().clear(),
                    (8, Some(_), _) => {
                        let gone = random.below(roots.len());
                        roots.swap_remove(gone);
                    }
                    (9, Some(a), Some(b)) => {
                        weak.push((a.id, WeakGc::new(&a)));
                        map.insert(&a, b);
                    }
                    (10, ..) => collect(),
                    (11, ..) if random.below(5) == 0 => force_collect(),
                    _ => {}
                }
                if random.below(20) == 0 {
                    walk(&roots, made);
                    for (id, weak) in &weak {
                        assert!(
                            weak.upgrade().is_none_or(|node| node.id == *id),
                            "seed {seed}"
                        );
                    }
                }
            }

            let sliced = control::sliced_collections();
            assert!(sliced >= cycles, "seed {seed}: {sliced} cycles");

            // Only what is reachable is left after a full collection. The map holds nothing more.
            drop(map);
            weak.clear();
            force_collect();
            let alive = made - counts.dropped.get();
            assert_eq!(alive, walk(&roots, made), "seed {seed}");
            drop(roots);
            force_collect();
            force_collect();
            assert_eq!(counts.dropped.get(), made, "seed {seed}");
            assert_eq!(counts.finalized.get(), made, "seed {seed}");
            Harness::assert_empty_gc();
        });
    }
}

/// The same objects through a handle kept by a shared owner: its contents are reported only while it
/// has one owner, so a second owner makes them roots.
#[test]
fn a_new_object_in_an_rc_that_an_old_one_shares_stays() {
    #[derive(Trace, Finalize)]
    struct Holder(GcRefCell<Option<Rc<Gc<u32>>>>);

    run_test(|| {
        let old = Gc::new(Holder(GcRefCell::new(None)));
        collect_young();
        let shared = Rc::new(Gc::new(9_u32));
        let new = Gc::new(Holder(GcRefCell::new(Some(shared.clone()))));
        *old.0.borrow_mut() = Some(shared);
        collect_young();
        drop(new);
        collect_young();
        assert_eq!(old.0.borrow().as_ref().map(|value| ***value), Some(9));
    });
}

/// Holds a handle that its `Trace` does not report.
#[derive(Trace, Finalize)]
struct Unreported {
    #[unsafe_ignore_trace]
    _target: Gc<Node>,
}

#[test]
fn a_young_collection_gives_back_the_unreported_handle_of_a_dead_owner() {
    run_test(|| {
        let counts = Rc::<Counts>::default();
        let old = node(0, &counts);
        collect_young();

        drop(Gc::new(Unreported {
            _target: old.clone(),
        }));
        // The target of the second one is new, and dies one collection after its owner.
        drop(Gc::new(Unreported {
            _target: node(1, &counts),
        }));
        collect_young();
        assert_eq!(counts.dropped.get(), 0);

        // Only this handle holds the old one now.
        drop(old);
        force_collect();
        assert_eq!(counts.dropped.get(), 2);
        assert_eq!(counts.finalized.get(), 2);
        Harness::assert_empty_gc();
    });
}
