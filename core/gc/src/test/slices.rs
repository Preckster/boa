//! Full collections in slices: what they free, that a wrong guess frees nothing reachable, and what
//! young collections and the program may do between two slices.
//!
//! In a build with debug assertions every collection here, the last step too, is also checked against
//! a marking of the whole heap (`check.rs`).
//!
//! This file belongs to the topic `gc-slices` of the Preckster fork of Boa (see `PRECK.md`).

use std::{collections::VecDeque, rc::Rc};

use super::{
    Harness, run_test,
    young::{Counts, Node, collect_young, node, random_programs},
};
use crate::{
    BOA_GC, BoaGc, Gc, WeakGc, WeakMap, control, external_memory, force_collect, next_threshold,
    slices::{self, Guess, Phase, Settings},
};

const MIB: usize = 1 << 20;

fn with<R>(what: impl FnOnce(&mut BoaGc) -> R) -> R {
    BOA_GC.with(|gc| what(&mut gc.borrow_mut()))
}

/// Begins a cycle that goes on only by [`step`]. All that lives is old before.
fn start() {
    slices::set_settings(Settings {
        every: usize::MAX,
        work: usize::MAX,
        least: 0,
        always: false,
    });
    collect_young();
    with(|gc| gc.cycle.start(0));
}

fn phase() -> Phase {
    with(|gc| gc.cycle.phase())
}

#[track_caller]
fn step_until(there: impl Fn(Phase) -> bool) {
    for _ in 0..1_000_000 {
        if there(phase()) {
            return;
        }
        with(slices::step);
    }
    panic!("{:?}", phase());
}

#[track_caller]
fn finish() {
    step_until(|phase| matches!(phase, Phase::Ready { .. }));
    with(slices::last_step);
    step_until(|phase| phase == Phase::Idle);
}

#[test]
fn a_cycle_frees_old_garbage_and_nothing_else() {
    run_test(|| {
        let counts = Rc::<Counts>::default();
        let root = node(0, &counts);
        root.next.borrow_mut().push(node(1, &counts));
        let (a, b) = (node(2, &counts), node(3, &counts));
        a.next.borrow_mut().push(b.clone());
        b.next.borrow_mut().push(a.clone());
        let weak = (WeakGc::new(&a), WeakGc::new(&root));
        collect_young();
        drop((a, b));
        let full = control::full_collections();

        start();
        assert_eq!(counts.dropped.get(), 0);
        finish();
        assert_eq!(counts.dropped.get(), 2);
        assert_eq!(root.next.borrow()[0].id, 1);
        assert!(weak.0.upgrade().is_none() && weak.1.upgrade().is_some());
        assert_eq!(control::full_collections(), full + 1);
        assert_eq!(control::sliced_collections(), 1);

        drop((root, weak));
        start();
        finish();
        start();
        finish();
        assert_eq!(counts.dropped.get(), 4);
        // The one that `collect_young` leaves behind.
        force_collect();
        Harness::assert_empty_gc();
    });
}

/// The claim that the last step rests on: whatever the slices have reached, nothing goes that is
/// reachable.
#[test]
#[cfg_attr(miri, ignore)]
fn a_wrong_guess_frees_nothing_reachable() {
    fn prepare(guess: Guess) {
        slices::set_guess(guess);
        slices::set_settings(Settings {
            every: 0,
            work: 30,
            least: 0,
            always: true,
        });
        control::set_threshold(usize::MAX);
        control::set_young(usize::MAX);
    }
    fn collect() {
        control::set_young(0);
        drop(Gc::new(0_u8));
        control::set_young(usize::MAX);
    }

    random_programs(|| prepare(Guess::Honest), collect, 1);
    random_programs(|| prepare(Guess::Nothing), collect, 1);
    random_programs(|| prepare(Guess::Everything), collect, 1);
    random_programs(|| prepare(Guess::Random), collect, 1);
    // A young collection at every allocation too: it runs what happens between two slices hardest.
    random_programs(
        || {
            prepare(Guess::Nothing);
            control::set_young(0);
        },
        || drop(Gc::new(0_u8)),
        1,
    );
}

/// The handle is seen neither where it was nor where it is.
#[test]
fn a_handle_that_moves_behind_the_marking_keeps_its_target() {
    run_test(|| {
        let counts = Rc::<Counts>::default();
        let (a, b) = (node(0, &counts), node(1, &counts));
        b.next.borrow_mut().push(node(2, &counts));
        start();
        step_until(|phase| matches!(phase, Phase::Mark { strongs: 1, .. }));
        // Traces `a`.
        with(slices::step);
        let moved = b.next.borrow_mut().pop().expect("was pushed");
        a.next.borrow_mut().push(moved);

        finish();
        assert_eq!(counts.dropped.get(), 0);
        assert_eq!(a.next.borrow()[0].id, 2);
    });
}

/// More handles are found than there are: one was dropped, another moved to where the counting comes
/// later.
#[test]
fn a_handle_that_is_counted_twice_stops_nothing() {
    run_test(|| {
        let counts = Rc::<Counts>::default();
        let (a, b, c) = (node(0, &counts), node(1, &counts), node(2, &counts));
        a.next.borrow_mut().push(c.clone());
        a.next.borrow_mut().push(c);
        start();
        step_until(|phase| matches!(phase, Phase::Count { strongs: 1, .. }));
        a.next.borrow_mut().pop();
        let moved = a.next.borrow_mut().pop().expect("two were pushed");
        b.next.borrow_mut().push(moved);

        finish();
        assert_eq!(counts.dropped.get(), 0);
        assert_eq!(b.next.borrow()[0].id, 2);
    });
}

/// Young collections rest on new nodes having no mark and no count, and free them between slices.
#[test]
fn slices_leave_new_nodes_alone() {
    run_test(|| {
        let counts = Rc::<Counts>::default();
        let old = node(0, &counts);
        let holder = Gc::new(crate::GcRefCell::new(Vec::<WeakGc<Node>>::new()));
        start();
        old.next.borrow_mut().push(node(1, &counts));
        holder.borrow_mut().push(WeakGc::new(&old));

        step_until(|phase| matches!(phase, Phase::SplitWeaks { .. }));
        with(|gc| {
            for node in &gc.strongs[gc.old.strongs..] {
                // SAFETY: the list holds valid nodes only.
                let header = unsafe { &node.as_ref().header };
                assert!(!header.is_marked() && !header.is_reached());
                assert_eq!(header.non_root_count(), 0);
            }
            assert!(gc.weaks.len() > gc.old.weaks);
            for eph in &gc.weaks[gc.old.weaks..] {
                // SAFETY: as above.
                let header = unsafe { eph.as_ref() }.header();
                assert!(!header.is_marked() && !header.is_reached());
                assert_eq!(header.non_root_count(), 0);
            }
        });

        // The new ones die, and are freed before the next slice.
        old.next.borrow_mut().clear();
        holder.borrow_mut().clear();
        collect_young();
        assert_eq!(counts.dropped.get(), 1);
        finish();
        assert_eq!((counts.dropped.get(), old.id), (1, 0));
    });
}

/// The same with the queue: what an old node in it holds may be gone when its turn comes.
#[test]
fn the_queue_holds_no_new_node() {
    run_test(|| {
        let counts = Rc::<Counts>::default();
        let old = node(0, &counts);
        start();
        step_until(|phase| matches!(phase, Phase::Mark { strongs: 1, .. }));
        old.next.borrow_mut().push(node(1, &counts));
        // Traces `old`, and finds the new node.
        with(slices::step);
        old.next.borrow_mut().clear();
        collect_young();
        assert_eq!(counts.dropped.get(), 1);
        with(slices::step);
        finish();
        assert_eq!(old.id, 0);
    });
}

/// What becomes old while the lists are split lies behind the boundary, and is looked at with the
/// rest.
#[test]
fn what_becomes_old_during_the_split_is_in_the_last_step() {
    run_test(|| {
        let counts = Rc::<Counts>::default();
        let _roots = (node(0, &counts), node(1, &counts));
        start();
        step_until(|phase| matches!(phase, Phase::SplitStrongs { front: 1, .. }));
        let (dies, stays) = (node(2, &counts), node(3, &counts));
        collect_young();
        drop(dies);
        finish();
        assert_eq!((counts.dropped.get(), stays.id), (1, 3));
    });
}

/// The box of the weak handle is old and reached before it has a key. The key is behind the split,
/// and dies in the last step.
#[test]
fn a_key_that_comes_during_the_cycle_empties_its_weak_handle() {
    run_test(|| {
        let mut weak = None;
        let value = Gc::new_cyclic(|me: &WeakGc<u32>| {
            weak = Some(me.clone());
            start();
            step_until(|phase| matches!(phase, Phase::SplitStrongs { .. }));
            7
        });
        let weak = weak.expect("was set");
        // The box is in front of the boundary, and the young collection forgets that it came late.
        assert!(matches!(phase(), Phase::SplitStrongs { weaks: 1, .. }));
        collect_young();
        assert_eq!(with(|gc| gc.late.len()), 0);
        assert_eq!(weak.upgrade().as_deref(), Some(&7));

        drop(value);
        finish();
        assert!(weak.upgrade().is_none());
    });
}

/// The statistics after the last step are those of a full collection.
#[test]
#[cfg_attr(miri, ignore)]
fn the_threshold_follows_from_what_the_last_step_leaves() {
    run_test(|| {
        // No young collection may find that all survives: there would be no other one then.
        control::set_young(usize::MAX);
        let kept: Vec<_> = (0..12 * 1024).map(|_| Gc::new([0_u8; 1024])).collect();
        control::set_threshold(usize::MAX);
        let dead: Vec<_> = (0..45 * 1024).map(|_| Gc::new([0_u8; 1024])).collect();
        collect_young();
        drop(dead);
        start();
        finish();
        let left = control::bytes_allocated();
        assert!(left > 12 * MIB && left < 14 * MIB, "{left}");
        assert_eq!(control::threshold(), next_threshold(left));
        let runtime = with(|gc| gc.runtime);
        assert!(!runtime.young_rests);
        assert_eq!((runtime.outside_old, runtime.outside_reported), (0, 0));
        drop(kept);
    });
}

/// Runs a cycle up to its last step, which finds garbage: a ring of `count` nodes, and what `more` hangs
/// into it.
fn last_step_with_a_dead_ring(counts: &Rc<Counts>, count: usize, more: impl FnOnce(&Gc<Node>)) {
    let first = node(0, counts);
    let mut last = first.clone();
    for id in 1..count {
        let next = node(id, counts);
        last.next.borrow_mut().push(next.clone());
        last = next;
    }
    last.next.borrow_mut().push(first.clone());
    more(&first);
    drop(last);
    start();
    drop(first);
    step_until(|phase| matches!(phase, Phase::Ready { .. }));
    with(slices::last_step);
}

/// The last step finalizes the dead and empties the weak handles. Their values and boxes go one at a
/// time.
#[test]
fn the_dead_are_dropped_and_freed_in_slices() {
    run_test(|| {
        let counts = Rc::<Counts>::default();
        let mut weak = None;
        last_step_with_a_dead_ring(&counts, 100, |first| weak = Some(WeakGc::new(first)));
        assert_eq!((counts.finalized.get(), counts.dropped.get()), (100, 0));
        assert!(weak.expect("was set").upgrade().is_none());
        let all = (control::live_allocations(), control::bytes_allocated());
        assert!(all.0 > 100);

        step_until(|phase| matches!(phase, Phase::Drop { next: 30 }));
        assert_eq!(counts.dropped.get(), 30);
        step_until(|phase| matches!(phase, Phase::Free));
        assert_eq!(counts.dropped.get(), 100);
        // The first box goes after the last value.
        assert_eq!(
            (control::live_allocations(), control::bytes_allocated()),
            all
        );
        step_until(|phase| phase == Phase::Idle);
        assert!(control::live_allocations() <= all.0 - 100);
        assert!(control::bytes_allocated() < all.1);
        assert_eq!(with(|gc| gc.cycle.dead_bytes()), 0);
        assert_eq!((counts.finalized.get(), counts.dropped.get()), (100, 100));
    });
}

/// A value that is not dropped yet holds something alive. A young collection and the next cycle leave
/// that alone.
#[test]
fn what_the_dead_hold_stays_until_they_are_dropped() {
    run_test(|| {
        let counts = Rc::<Counts>::default();
        let alive = node(1000, &counts);
        last_step_with_a_dead_ring(&counts, 10, |first| {
            first.next.borrow_mut().push(alive.clone());
        });
        let weak = WeakGc::new(&alive);
        collect_young();
        drop(alive);
        collect_young();
        assert!(weak.upgrade().is_some());
        step_until(|phase| phase == Phase::Idle);
        assert_eq!(counts.dropped.get(), 10);
        start();
        finish();
        assert_eq!(counts.dropped.get(), 11);
        assert!(weak.upgrade().is_none());
    });
}

/// At the end of the heap the dead go before the rest, and once.
#[test]
fn the_heap_ends_with_the_dead_in_it() {
    let phases: [fn(Phase) -> bool; 3] = [
        |phase| matches!(phase, Phase::WeakMaps { .. }),
        |phase| matches!(phase, Phase::Drop { next: 5 }),
        |phase| matches!(phase, Phase::Free),
    ];
    for there in phases {
        for ending in ["shutdown", "thread", "force_collect"] {
            let counts = std::thread::spawn(move || {
                let dropped = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
                let told = std::sync::Arc::clone(&dropped);
                std::thread::spawn(move || {
                    let counts = Rc::<Counts>::default();
                    let alive = node(1000, &counts);
                    alive.next.borrow_mut().push(alive.clone());
                    let teller = Gc::new(Teller(told));
                    last_step_with_a_dead_ring(&counts, 10, |first| {
                        first.next.borrow_mut().push(alive.clone());
                    });
                    step_until(there);
                    drop((alive, teller));
                    match ending {
                        "shutdown" => {
                            // SAFETY: every handle is in the heap.
                            unsafe { control::shutdown() };
                            assert_eq!(counts.dropped.get(), 11);
                            assert_eq!(
                                (control::live_allocations(), control::bytes_allocated()),
                                (0, 0)
                            );
                            assert_eq!(phase(), Phase::Idle);
                        }
                        "force_collect" => {
                            force_collect();
                            assert_eq!(counts.dropped.get(), 11);
                            assert_eq!(phase(), Phase::Idle);
                        }
                        _ => {}
                    }
                })
                .join()
                .expect("no panic");
                dropped.load(std::sync::atomic::Ordering::Relaxed)
            })
            .join()
            .expect("no panic");
            assert_eq!(counts, 1, "{ending}");
        }
    }
}

/// Says that its heap has ended.
struct Teller(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl crate::Finalize for Teller {}

// SAFETY: it holds no handle.
unsafe impl crate::Trace for Teller {
    crate::empty_trace!();
}

impl Drop for Teller {
    fn drop(&mut self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The dead are no reason for the next collection, and a program that allocates nothing can have them
/// freed.
#[test]
#[cfg_attr(miri, ignore)]
fn the_dead_go_without_an_allocation_and_bring_no_collection() {
    run_test(|| {
        control::set_young(usize::MAX);
        control::set_threshold(usize::MAX);
        let dead: Vec<_> = (0..45 * 1024).map(|_| Gc::new([0_u8; 1024])).collect();
        assert!(!control::free_some());
        collect_young();
        control::set_young(usize::MAX);
        start();
        drop(dead);
        assert!(!control::free_some());
        step_until(|phase| matches!(phase, Phase::Ready { .. }));
        with(slices::last_step);
        assert!(control::bytes_allocated() > 45 * MIB);
        assert!(control::threshold() < 45 * MIB);

        let full = control::full_collections();
        drop(Gc::new(0_u8));
        assert_eq!(control::full_collections(), full);
        assert!(control::bytes_allocated() > 45 * MIB);
        while control::free_some() {}
        assert!(control::bytes_allocated() < MIB);
        assert_eq!((phase(), control::full_collections()), (Phase::Idle, full));
    });
}

/// A `Drop` cannot reach the count of the heap while a slice has it borrowed.
#[test]
fn bytes_that_the_dead_give_back_are_taken_out_after_the_slice() {
    struct Holder;
    impl crate::Finalize for Holder {}
    // SAFETY: it holds no handle.
    unsafe impl crate::Trace for Holder {
        crate::empty_trace!();
    }
    impl Drop for Holder {
        fn drop(&mut self) {
            external_memory::subtract(5 * MIB);
            // Large strings change these totals when they are freed.
            external_memory::allocated(MIB);
        }
    }

    run_test(|| {
        external_memory::add(5 * MIB);
        let holder = Gc::new(Holder);
        start();
        drop(holder);
        step_until(|phase| matches!(phase, Phase::Ready { .. }));
        with(slices::last_step);
        step_until(|phase| matches!(phase, Phase::Drop { .. }));
        let new = || {
            let runtime = with(|gc| gc.runtime);
            (
                external_memory::outside_total().wrapping_sub(runtime.outside_at_collection),
                external_memory::large_total().wrapping_sub(runtime.large_at_collection),
            )
        };
        let before = new();
        assert!(control::bytes_allocated() > 5 * MIB);
        with(|gc| slices::slice(gc, 1));
        assert!(control::bytes_allocated() < MIB);
        assert_eq!(new(), before);
        step_until(|phase| phase == Phase::Idle);
    });
}

#[test]
fn old_weak_maps_shrink_and_go() {
    run_test(|| {
        let key = Gc::new(1_u32);
        let mut kept = WeakMap::new();
        kept.insert(&key, 2_u32);
        let maps: Vec<WeakMap<u32, u32>> = (0..100).map(|_| WeakMap::new()).collect();
        start();
        finish();
        assert_eq!(with(|gc| gc.weak_maps.len()), 101);

        drop((maps, key));
        // The first cycle frees the maps, the second the boxes that their handles kept.
        for _ in 0..2 {
            start();
            finish();
        }
        with(|gc| {
            assert_eq!((gc.weak_maps.len(), gc.old.weak_maps), (1, 1));
            // That of `kept` itself. Its entry is gone.
            assert_eq!(gc.weaks.len(), 1);
        });
        drop(kept);
    });
}

/// A cycle that is given up leaves nothing in the headers.
#[test]
fn a_full_collection_ends_a_cycle() {
    run_test(|| {
        let counts = Rc::<Counts>::default();
        let root = node(0, &counts);
        root.next.borrow_mut().push(node(1, &counts));
        let phases: [fn(Phase) -> bool; 4] = [
            |phase| matches!(phase, Phase::Count { strongs: 1, .. }),
            |phase| matches!(phase, Phase::Mark { weaks: 1, .. }),
            |phase| matches!(phase, Phase::SplitStrongs { .. }),
            |phase| matches!(phase, Phase::Ready { .. }),
        ];
        let _weak = WeakGc::new(&root);
        for there in phases {
            start();
            step_until(there);
            force_collect();
            assert_eq!(phase(), Phase::Idle);
            force_collect();
            assert_eq!(counts.dropped.get(), 0);
        }
        root.next.borrow_mut().clear();
        force_collect();
        assert_eq!(counts.dropped.get(), 1);
    });
}

/// By itself, with the numbers of the allocator: the old garbage goes, and not in one stop.
#[test]
#[cfg_attr(miri, ignore)]
fn cycles_run_by_themselves() {
    run_test(|| {
        slices::set_settings(Settings {
            least: 1000,
            ..slices::settings()
        });
        // The oldest of 20 MiB goes for each new one, so all garbage is old.
        let mut kept = VecDeque::new();
        for _ in 0..400 * 1024 {
            kept.push_back(Gc::new([0_u8; 1024]));
            if kept.len() > 20 * 1024 {
                kept.pop_front();
            }
        }
        let (full, sliced) = (control::full_collections(), control::sliced_collections());
        assert!(sliced >= 4, "{sliced} of {full}");
        // The first one, before anything was old.
        assert!(full - sliced <= 1, "{sliced} of {full}");
        assert!(control::bytes_allocated() < 100 * MIB);

        control::set_slices(usize::MAX);
        for _ in 0..100 * 1024 {
            kept.push_back(Gc::new([0_u8; 1024]));
            kept.pop_front();
        }
        assert!(control::sliced_collections() <= sliced + 1);
        assert!(control::full_collections() > full);
    });
}
