//! After a full collection that found next to no garbage among the old objects the next one waits twice
//! as long, and after another one it does not.
//!
//! This file belongs to the topic `gc-waits` of the Preckster fork of Boa (see `PRECK.md`).

use super::{run_test, young::collect_young};
use crate::{BOA_GC, Gc, control, external_memory, force_collect};

const MIB: usize = 1 << 20;

fn old_lives() -> bool {
    BOA_GC.with(|gc| gc.borrow().runtime.old_lives)
}

fn blocks(mib: usize) -> Vec<Gc<[u8; 1000]>> {
    (0..mib * 1024).map(|_| Gc::new([0; 1000])).collect()
}

/// Makes `alive` and `dead` `MiB` of old objects, lets go of the dead ones and runs a full collection.
fn full_collection(alive: usize, dead: usize) -> Vec<Gc<[u8; 1000]>> {
    control::set_threshold(usize::MAX);
    control::set_young(usize::MAX);
    let (kept, dies) = (blocks(alive), blocks(dead));
    collect_young();
    drop(dies);
    control::set_young(usize::MAX);
    force_collect();
    kept
}

/// How many `MiB` of reports in small blocks bring a full collection. They are looked at when a young one
/// is due.
fn reports_until_a_full_one() -> usize {
    control::set_threshold(usize::MAX);
    control::set_young(MIB);
    let before = control::full_collections();
    for mib in 1..1000 {
        for _ in 0..1024 {
            external_memory::allocated(1024);
        }
        drop(Gc::new(0_u8));
        if control::full_collections() > before {
            return mib;
        }
    }
    unreachable!("no full collection");
}

#[test]
fn reports_bring_a_full_collection_later_if_the_last_one_found_nothing_old() {
    run_test(|| {
        // Nothing is known yet.
        let _root = Gc::new(0_u8);
        assert!(!old_lives());
        assert!((128..=131).contains(&reports_until_a_full_one()));
    });
    for (dead, lives, reports) in [(0, true, 256), (1, true, 256), (3, false, 128)] {
        run_test(move || {
            let _kept = full_collection(16, dead);
            assert_eq!(old_lives(), lives, "{dead}");
            let came = reports_until_a_full_one();
            assert!((reports..=reports + 3).contains(&came), "{dead}: {came}");
        });
    }
}

#[test]
fn the_threshold_is_further_off_if_the_last_one_found_nothing_old() {
    for (dead, garbage) in [(0, 128), (60, 64)] {
        run_test(move || {
            let kept = full_collection(100, dead);
            control::set_young(usize::MAX);
            // One that the allocator starts sets the threshold. It finds the same as the last one.
            let again = blocks(dead);
            collect_young();
            drop(again);
            control::set_threshold(0);
            drop(Gc::new(0_u8));
            let alive = control::bytes_allocated();
            assert!(alive > 95 * MIB && alive < 105 * MIB, "{alive}");
            assert_eq!(old_lives(), dead == 0);
            let off = control::threshold() - alive;
            assert!(off.abs_diff(garbage * MIB) < 1024, "{off}");
            drop(kept);
        });
    }
}

/// What was new and died says nothing about the old objects.
#[test]
fn new_garbage_does_not_count_as_old() {
    run_test(|| {
        control::set_threshold(usize::MAX);
        control::set_young(usize::MAX);
        let kept = blocks(8);
        collect_young();
        drop(blocks(16));
        force_collect();
        assert!(old_lives());

        // 2 of 10 `MiB` that are old are garbage. That is much for them, and little for all 34.
        let dies = blocks(2);
        collect_young();
        drop(dies);
        drop(blocks(24));
        force_collect();
        assert!(!old_lives());
        drop(kept);
    });
}

#[test]
fn a_shutdown_forgets_what_the_last_heap_was_like() {
    run_test(|| {
        drop(full_collection(1, 0));
        assert!(old_lives());
        // SAFETY: no handle is left.
        unsafe { control::shutdown() };
        assert!(!old_lives());
    });
}
