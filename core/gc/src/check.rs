//! Checks of what the collector relies on, in builds with debug assertions.
//!
//! This file belongs to the topics `gc-second-marking` and `gc-young` of the Preckster fork of Boa
//! (see `PRECK.md`). It is not part of Boa 0.22.0.

use crate::{BoaGc, Collector, Tracer, internals::GcHeader};

/// The headers of the whole heap, always in the same order.
fn headers(gc: &BoaGc) -> impl Iterator<Item = &GcHeader> {
    // SAFETY: the lists hold valid nodes only, except while the collector sweeps.
    let strongs = gc.strongs.iter().map(|n| unsafe { &n.as_ref().header });
    // SAFETY: as above.
    let weaks = gc.weaks.iter().map(|e| unsafe { e.as_ref() }.header());
    strongs.chain(weaks)
}

/// Before a collection the old nodes are marked and the new ones are not, and every count of handles
/// found in the heap is 0.
pub(crate) fn old_and_new(gc: &BoaGc) {
    let strongs = gc.strongs.len();
    for (i, header) in headers(gc).enumerate() {
        let old = if i < strongs {
            i < gc.old.strongs
        } else {
            i - strongs < gc.old.weaks
        };
        assert_eq!(header.is_marked(), old, "node {i} of {strongs} and more");
        assert_eq!(header.non_root_count(), 0, "node {i} has a count left");
    }
}

/// After the marking of a collection: marks the whole heap from nothing, and stops if that reaches a
/// node which the collection is about to free. The marks and counts are as before afterwards.
pub(crate) fn nothing_reachable_is_dead(gc: &BoaGc) {
    if gc.old.strongs + gc.old.weaks == 0 {
        // A full collection did just that.
        return;
    }

    let states: Vec<u32> = headers(gc).map(GcHeader::state).collect();
    headers(gc).for_each(GcHeader::clear);

    let mut tracer = Tracer::new();
    Collector::trace_non_roots(&gc.strongs, &gc.weaks);
    Collector::mark_heap(&mut tracer, &gc.strongs, &gc.weaks, &[], &gc.weak_maps);

    let mut lost = 0;
    for (header, state) in headers(gc).zip(states) {
        let reachable = header.is_marked();
        header.set_state(state);
        lost += usize::from(reachable && !header.is_marked());
    }
    assert_eq!(lost, 0, "a young collection would free reachable nodes");
}

/// Before the sweep: no ephemeron, old or new, has a key that is about to be freed.
pub(crate) fn no_ephemeron_has_a_dead_key(gc: &BoaGc) {
    for eph in &gc.weaks {
        // SAFETY: nothing was freed yet.
        let dead = unsafe { eph.as_ref() }.has_a_dead_key();
        assert!(!dead, "an ephemeron would keep a key that is freed");
    }
}

/// Marks again after the finalizers, and stops if that finds anything: then a finalizer has made
/// a handle to a dead value, which is about to be freed.
pub(crate) fn finalizers_made_no_handle(tracer: &mut Tracer, gc: &BoaGc) {
    let marked = || headers(gc).filter(|header| header.is_marked()).count();

    let before = marked();
    Collector::mark_heap(tracer, &gc.strongs, &gc.weaks, &[], &gc.weak_maps);
    assert_eq!(
        before,
        marked(),
        "a finalizer made a handle to a dead value"
    );
}
