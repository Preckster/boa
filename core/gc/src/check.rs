//! Checks of what the collector relies on, in builds with debug assertions.
//!
//! This file belongs to the topic `gc-second-marking` of the Preckster fork of Boa (see
//! `PRECK.md`). It is not part of Boa 0.22.0.

use crate::{BoaGc, Collector, Tracer, internals::GcHeader};

/// The headers of the whole heap, always in the same order.
fn headers(gc: &BoaGc) -> impl Iterator<Item = &GcHeader> {
    // SAFETY: the lists hold valid nodes only, except while the collector sweeps.
    let strongs = gc.strongs.iter().map(|n| unsafe { &n.as_ref().header });
    // SAFETY: as above.
    let weaks = gc.weaks.iter().map(|e| unsafe { e.as_ref() }.header());
    strongs.chain(weaks)
}

/// Marks again after the finalizers, and stops if that finds anything: then a finalizer has made
/// a handle to a dead value, which is about to be freed.
pub(crate) fn finalizers_made_no_handle(tracer: &mut Tracer, gc: &BoaGc) {
    let marked = || headers(gc).filter(|header| header.is_marked()).count();

    let before = marked();
    Collector::mark_heap(tracer, &gc.strongs, &gc.weaks, &gc.weak_maps);
    assert_eq!(
        before,
        marked(),
        "a finalizer made a handle to a dead value"
    );
}
