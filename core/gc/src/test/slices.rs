//! Full collections in slices: what they free, that a wrong guess frees nothing reachable, and what
//! young collections and the program may do between two slices.
//!
//! In a build with debug assertions every collection here, the last step too, is also checked against
//! a marking of the whole heap (`check.rs`).
//!
//! This file belongs to the topic `gc-slices` of the Preckster fork of Boa (see `PRECK.md`).

use std::{collections::VecDeque, rc::Rc, time::Duration};

use super::{
    Harness, run_test,
    young::{Counts, collect_young, node, random_programs},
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
        long: Duration::ZERO,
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
        assert_eq!(counts.dropped.get(), 4);
        // The one that `collect_young` leaves behind.
        force_collect();
        Harness::assert_empty_gc();
    });
}

/// Each cycle starts afresh: one after another finds rings, which only the counting can tell from what
/// lives.
#[test]
fn every_cycle_frees_the_old_rings_of_its_time() {
    run_test(|| {
        let counts = Rc::<Counts>::default();
        for round in 1..=4 {
            let (a, b) = (node(0, &counts), node(1, &counts));
            a.next.borrow_mut().push(b.clone());
            b.next.borrow_mut().push(a.clone());
            collect_young();
            drop((a, b));

            start();
            finish();
            assert_eq!(counts.dropped.get(), 2 * round);
        }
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
            long: Duration::ZERO,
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
        let holder = Gc::new(crate::GcRefCell::new(
            Vec::<WeakGc<super::young::Node>>::new(),
        ));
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
        assert_eq!(control::threshold(), next_threshold(left, 1));

        // Now nothing old dies.
        let more: Vec<_> = (0..60 * 1024).map(|_| Gc::new([0_u8; 1024])).collect();
        control::set_threshold(usize::MAX);
        start();
        finish();
        let left = control::bytes_allocated();
        assert_eq!(control::threshold(), left + 128 * MIB);
        drop(more);
        let runtime = with(|gc| gc.runtime);
        assert!(!runtime.young_rests);
        assert_eq!((runtime.outside_old, runtime.outside_reported), (0, 0));
        drop(kept);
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
            long: Duration::ZERO,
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

/// Any heap is collected in a cycle, and no slice comes: a cycle that has started goes on until its bound.
fn start_and_wait() {
    slices::set_settings(Settings {
        every: usize::MAX / 2,
        least: 0,
        long: Duration::ZERO,
        ..slices::settings()
    });
}

fn is_running() -> bool {
    drop(Gc::new(0_u8));
    with(|gc| gc.cycle.is_running())
}

/// One large block brings the count far above the threshold at once.
#[test]
fn a_large_block_does_not_end_a_cycle() {
    run_test(|| {
        let _kept = Gc::new(0_u8);
        collect_young();
        control::set_young(usize::MAX);
        start_and_wait();
        control::set_threshold(32 * MIB);
        let full = control::full_collections();
        assert!(!is_running());
        external_memory::allocated(33 * MIB);
        assert!(is_running());
        external_memory::allocated(27 * MIB);
        assert!(is_running());
        assert_eq!(control::full_collections(), full);

        // Twice the threshold is too much.
        external_memory::allocated(6 * MIB);
        assert!(!is_running());
        assert_eq!(control::full_collections(), full + 1);
        assert_eq!(control::sliced_collections(), 0);
    });
}

/// A lower threshold counts at once, also for a cycle that waits for its next slice.
#[test]
fn a_new_threshold_ends_a_cycle_that_is_above_its_bound() {
    run_test(|| {
        let _kept = Gc::new(0_u8);
        collect_young();
        control::set_young(usize::MAX);
        start_and_wait();
        control::set_threshold(32 * MIB);
        external_memory::allocated(33 * MIB);
        assert!(is_running());
        control::set_threshold(MIB);
        assert!(!is_running());
    });
}

/// Memory outside the heap, in small blocks: a cycle at 64 `MiB`, one stop at 128. Twice as late if the
/// last full collection found next to no old garbage (topic `gc-waits`).
#[test]
#[cfg_attr(miri, ignore)]
fn memory_outside_the_heap_starts_a_cycle_and_ends_it() {
    memory_outside(false);
    memory_outside(true);
}

fn memory_outside(waits: bool) {
    run_test(move || {
        let times = if waits { 2 } else { 1 };
        let _kept = Gc::new(0_u8);
        with(|gc| gc.runtime.old_lives = waits);
        collect_young();
        control::set_young(8 * MIB);
        start_and_wait();
        let full = control::full_collections();
        let mut reported = 0;
        let mut report_until = |running| {
            while is_running() != running {
                external_memory::allocated(8 << 10);
                reported += 8 << 10;
                assert!(reported < 400 * MIB);
            }
            reported / MIB
        };
        let started = report_until(true);
        let (cycle, stop) = (64 * times, 128 * times);
        assert!((cycle..=cycle + 8).contains(&started), "{started}");
        assert_eq!(control::full_collections(), full);
        let ended = report_until(false);
        // Looked at with each slice, or after 8 `MiB`. There are no slices here.
        assert!((stop..=stop + 8).contains(&ended), "{ended}");
        assert_eq!(control::full_collections(), full + 1);
    });
}

/// The allocator asks two numbers only. A slice comes in time though no young collection is near.
#[test]
fn each_slice_comes_after_its_new_bytes() {
    run_test(|| {
        let _kept: Vec<_> = (0..100).map(|_| Gc::new(0_u8)).collect();
        collect_young();
        control::set_young(usize::MAX);
        slices::set_settings(Settings {
            every: 1024,
            work: 1,
            least: 0,
            long: Duration::ZERO,
            always: false,
        });
        control::set_threshold(MIB);
        external_memory::allocated(MIB + 1);
        assert!(is_running());
        let _new: Vec<_> = (0..20).map(|_| Gc::new([0_u8; 1024])).collect();
        let phase = phase();
        assert!(
            matches!(
                phase,
                Phase::Count {
                    strongs: 18..=20,
                    ..
                }
            ),
            "{phase:?}"
        );
    });
}

/// What changes a setting, or the threshold, lets the next allocation look at it.
#[test]
fn a_new_setting_counts_at_once() {
    run_test(|| {
        let allocate = || {
            let before = control::collections();
            drop(Gc::new(0_u8));
            control::collections() - before
        };
        assert_eq!((allocate(), allocate(), allocate()), (0, 0, 0));
        control::set_young(0);
        assert_eq!(allocate(), 1);
        control::set_growth(false);
        assert_eq!((allocate(), allocate()), (0, 0));
        control::set_growth(true);
        assert_eq!(allocate(), 1);
    });
}

/// A full collection that leaves little brings the threshold down, and the next one comes there.
#[test]
#[cfg_attr(miri, ignore)]
fn a_lower_threshold_after_a_collection_counts() {
    run_test(|| {
        control::set_young(usize::MAX);
        control::set_threshold(40 * MIB);
        let allocate = |mib: usize| {
            for _ in 0..mib * 1024 {
                drop(Gc::new([0_u8; 1024]));
            }
            control::full_collections()
        };
        assert_eq!(allocate(35), 0);
        assert_eq!(allocate(8), 1);
        assert_eq!(control::threshold(), 16 * MIB);
        assert_eq!(allocate(16), 2);
    });
}

/// The less room is left, the longer is a slice.
#[test]
fn slices_keep_up_with_the_room_that_is_left() {
    run_test(|| {
        let _kept = Gc::new(0_u8);
        force_collect();
        let settings = Settings {
            every: MIB,
            least: 0,
            ..slices::settings()
        };
        let pace = |took, room| {
            with(|gc| {
                gc.runtime.full_nodes = gc.strongs.len();
                gc.runtime.full_took = Duration::from_millis(400);
                *gc.cycle.time() = Duration::from_millis(took);
                slices::pace(gc, room, settings).as_millis()
            })
        };
        // 500 ms are expected.
        assert_eq!(pace(0, 1000 * MIB), 5);
        assert_eq!(pace(0, 50 * MIB), 10);
        assert_eq!(pace(300, 20 * MIB), 10);
        assert_eq!(pace(0, 2 * MIB), 40);
        assert_eq!(pace(0, 0), 40);
        // It takes longer than expected.
        assert_eq!(pace(900, 4 * MIB), 15);
    });
}

/// A heap that has grown is taken to need so much longer.
#[test]
fn slices_come_before_the_first_long_stop() {
    run_test(|| {
        let mut kept: Vec<_> = (0..100).map(|_| Gc::new([0_u8; 64])).collect();
        force_collect();
        slices::set_settings(Settings {
            least: 0,
            ..slices::settings()
        });
        let wanted_after = |took| {
            with(|gc| {
                gc.runtime.full_took = Duration::from_millis(took);
                slices::wanted(gc)
            })
        };
        assert!(!wanted_after(60));
        kept.extend((0..100).map(|_| Gc::new([0_u8; 64])));
        assert!(wanted_after(60));
        assert!(!wanted_after(40));

        // The last full collection had too few nodes to say something about more of them.
        slices::set_settings(Settings {
            least: 101,
            ..slices::settings()
        });
        with(|gc| gc.old.strongs = 101);
        let wanted = wanted_after(60);
        with(|gc| gc.old.strongs = 100);
        assert!(!wanted);

        // A cycle writes down its nodes too.
        start();
        finish();
        // One more: `collect_young` makes one to start the collection.
        assert_eq!(with(|gc| gc.runtime.full_nodes), 201);
    });
}

/// Only a full collection that took long is followed by one in slices.
#[test]
fn slices_follow_a_long_full_collection_only() {
    run_test(|| {
        let _kept: Vec<_> = (0..100).map(|_| Gc::new([0_u8; 64])).collect();
        slices::set_settings(Settings {
            least: 0,
            ..slices::settings()
        });
        let wanted_after = |took| {
            with(|gc| {
                gc.runtime.full_took = Duration::from_millis(took);
                slices::wanted(gc)
            })
        };
        assert!(!wanted_after(0));
        assert!(!wanted_after(99));
        assert!(wanted_after(100));

        // Each full collection writes down its own time, in one stop ...
        force_collect();
        assert!(!with(|gc| slices::wanted(gc)));

        // ... and in slices, with all of them in it.
        start();
        with(|gc| {
            assert_eq!(*gc.cycle.time(), Duration::ZERO);
            slices::slice(gc, usize::MAX);
            assert!(*gc.cycle.time() > Duration::ZERO);
            assert!(matches!(gc.cycle.phase(), Phase::Ready { .. }));
            *gc.cycle.time() += Duration::from_millis(100);
            slices::last_step(gc);
            assert!(gc.runtime.full_took >= Duration::from_millis(100));
        });
        step_until(|phase| phase == Phase::Idle);
        start();
        finish();
        assert!(with(|gc| gc.runtime.full_took) < Duration::from_millis(100));
    });
}
