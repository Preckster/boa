//! Boa's **`boa_gc`** crate implements a garbage collector.
//!
//! # Crate Overview
//! **`boa_gc`** is a mark-sweep garbage collector that implements a [`Trace`] and [`Finalize`] trait
//! for garbage collected values.
#![doc = include_str!("../ABOUT.md")]
#![doc(
    html_logo_url = "https://raw.githubusercontent.com/boa-dev/boa/main/assets/logo_black.svg",
    html_favicon_url = "https://raw.githubusercontent.com/boa-dev/boa/main/assets/logo_black.svg"
)]
#![cfg_attr(not(test), forbid(clippy::unwrap_used))]
#![allow(
    clippy::module_name_repetitions,
    clippy::redundant_pub_crate,
    clippy::let_unit_value
)]

extern crate self as boa_gc;

mod cell;
#[cfg(debug_assertions)]
mod check;
mod from_ref;
mod pointers;
mod slices;
mod std_types;
mod trace;

pub(crate) mod internals;

pub mod control;
pub mod external_memory;

use internals::{EphemeronBox, ErasedEphemeronBox, ErasedWeakMapBox, WeakMapBox};
use pointers::{NonTraceable, RawWeakMap};
use std::{
    cell::{Cell, RefCell},
    mem,
    ptr::NonNull,
};

pub use crate::trace::{Finalize, Trace, Tracer, finalize_one};
pub use boa_macros::{Finalize, Trace};
pub use cell::{GcRef, GcRefCell, GcRefMut};
pub use internals::GcBox;
pub use pointers::{Ephemeron, Gc, GcErased, WeakGc, WeakMap};

type GcErasedPointer = NonNull<GcBox<NonTraceable>>;
type EphemeronPointer = NonNull<dyn ErasedEphemeronBox>;
type ErasedWeakMapBoxPointer = NonNull<dyn ErasedWeakMapBox>;

thread_local!(static GC_DROPPING: Cell<bool> = const { Cell::new(false) });
thread_local!(static BOA_GC: RefCell<BoaGc> = RefCell::new( BoaGc {
    config: GcConfig::default(),
    runtime: GcRuntimeData::default(),
    strongs: Vec::default(),
    weaks: Vec::default(),
    weak_maps: Vec::default(),
    old: Old::default(),
    late: Vec::default(),
    cycle: slices::Cycle::new(),
}));

/// The first threshold, and the lowest one that the growth rule sets, in bytes.
const FLOOR: usize = 16 << 20;
/// The growth rule puts the threshold at this many times what a collection left alive ...
const FACTOR: usize = 3;
/// ... but no more than this many bytes above it.
const MOST_GARBAGE: usize = 64 << 20;

/// So many new bytes, in the heap and reported outside it, start a young collection.
const YOUNG: usize = 8 << 20;
/// The most bytes that are reported outside the heap in small blocks before the whole heap is
/// collected, whatever the threshold is: whose they are is only estimated, so the error has to have
/// a bound. Large blocks are charged whole. About so much garbage can be missed: blocks that live
/// through one young collection in small boxes are charged next to nothing.
const MOST_OUTSIDE: usize = 128 << 20;
/// So many of them start a full collection in slices, if one stop is expected to take long.
const SLICES_OUTSIDE: usize = 64 << 20;
/// So many times as high are the three limits above, `MOST_GARBAGE` among them, after a full collection
/// that found next to no old garbage. A page that loads grows and drops little of what it keeps, and
/// each full collection looks at all of that again for nothing.
const PATIENCE: usize = 2;
/// "Next to no": less than one part in so many of the bytes that were old.
const LITTLE: usize = 8;
/// While there are no young collections, the limit is looked at once for so many new bytes.
const LOOK: usize = 256 << 10;

/// The growth rule: the threshold after a collection that left `alive` bytes. It is always above
/// `alive`, and at most `max(FLOOR, alive + MOST_GARBAGE)`, or with `patience` times that garbage.
fn next_threshold(alive: usize, patience: usize) -> usize {
    alive
        .saturating_mul(FACTOR)
        .min(alive.saturating_add(patience * MOST_GARBAGE))
        .max(FLOOR)
}

#[derive(Debug, Clone, Copy)]
struct GcConfig {
    /// The threshold at which the garbage collector will trigger a collection.
    threshold: usize,
}

impl Default for GcConfig {
    fn default() -> Self {
        Self { threshold: FLOOR }
    }
}

#[derive(Default, Debug, Clone, Copy)]
struct GcRuntimeData {
    full_collections: usize,
    /// Those of the full ones that were done in slices.
    sliced_collections: usize,
    /// How long the last full collection took, all its slices together if it was done in slices.
    full_took: std::time::Duration,
    /// How many nodes there were when it began, or at the last step.
    full_nodes: usize,
    /// The collections in which a finalizer brought something back (`control::brought_back`).
    brought_back: usize,
    bytes_allocated: usize,
    /// The sizes of the allocations in the heap since the last collection.
    new_bytes: usize,
    /// Up to so many new bytes, in the heap and outside it, and up to the next number, there is nothing
    /// to do before an allocation (`Allocator::look_later`).
    look_at: usize,
    /// The same for the bytes that are compared with the threshold.
    count_at: usize,
    /// How much of what was reported outside the heap the old objects are taken to hold. It is an
    /// estimate, since the reports name no owner. A full collection sets it to 0.
    outside_old: usize,
    /// All that was reported outside the heap in small blocks between the last full collection and
    /// the last collection.
    outside_reported: usize,
    /// What `external_memory::outside_total` said at the end of the last collection.
    outside_at_collection: usize,
    /// What `external_memory::large_total` said then.
    large_at_collection: usize,
    /// Nearly all of the last young collection survived, and that was not little. There is no other
    /// one before the next full collection: it would be work for nothing.
    young_rests: bool,
    /// The last full collection found next to no garbage among the old objects.
    old_lives: bool,
}

impl GcRuntimeData {
    /// How many times as high the limits for the next full collection are.
    fn patience(&self) -> usize {
        if self.old_lives { PATIENCE } else { 1 }
    }

    /// Lets the next allocation look whether there is something to do.
    fn look_again(&mut self) {
        self.look_at = 0;
        self.count_at = 0;
    }
}

/// How many nodes at the start of each list are old: they have survived a collection.
///
/// Between two collections the old nodes are those with the mark bit, and every node's count of
/// handles found in the heap is 0.
#[derive(Default, Debug, Clone, Copy)]
struct Old {
    strongs: usize,
    weaks: usize,
    weak_maps: usize,
}

#[derive(Debug)]
struct BoaGc {
    config: GcConfig,
    runtime: GcRuntimeData,
    strongs: Vec<GcErasedPointer>,
    weaks: Vec<EphemeronPointer>,
    weak_maps: Vec<ErasedWeakMapBoxPointer>,
    old: Old,
    /// Old ephemerons that got their key after they had become old (`Gc::new_cyclic`). They are
    /// the only old ones whose key can be new.
    late: Vec<EphemeronPointer>,
    /// The full collection that is done in slices at the moment.
    cycle: slices::Cycle,
}

impl Drop for BoaGc {
    fn drop(&mut self) {
        Collector::dump(self);
    }
}

// Whether or not the thread is currently in the sweep phase of garbage collection.
// During this phase, attempts to dereference a `Gc<T>` pointer will trigger a panic.
/// `DropGuard` flags whether the Collector is currently running `Collector::sweep()` or `Collector::dump()`
///
/// While the `DropGuard` is active, all `GcBox`s must not be dereferenced or accessed as it could cause Undefined Behavior
#[derive(Debug, Clone)]
struct DropGuard;

impl DropGuard {
    fn new() -> Self {
        GC_DROPPING.with(|dropping| dropping.set(true));
        Self
    }
}

impl Drop for DropGuard {
    fn drop(&mut self) {
        GC_DROPPING.with(|dropping| dropping.set(false));
    }
}

/// Returns `true` if it is safe for a type to run [`Finalize::finalize`].
///
/// Every use of a [`Gc`] asks this in a build with debug assertions. Inlined, it is compiled in the
/// crate that uses the `Gc`, which such a build often leaves without optimisation; as a call it is
/// always this crate's own code.
#[must_use]
#[cfg_attr(debug_assertions, inline(never))]
#[cfg_attr(not(debug_assertions), inline)]
pub fn finalizer_safe() -> bool {
    GC_DROPPING.with(|dropping| !dropping.get())
}

/// The Allocator handles allocation of garbage collected values.
///
/// The allocator can trigger a garbage collection.
#[derive(Debug, Clone, Copy)]
struct Allocator;

impl Allocator {
    /// Allocate a new garbage collected value to the Garbage Collector's heap.
    fn alloc_gc<T: Trace>(value: GcBox<T>) -> NonNull<GcBox<T>> {
        let element_size = size_of_val::<GcBox<T>>(&value);
        BOA_GC.with(|st| {
            let mut gc = st.borrow_mut();

            Self::manage_state(&mut gc);
            // Safety: value cannot be a null pointer, since `Box` cannot return null pointers.
            let ptr = unsafe { NonNull::new_unchecked(Box::into_raw(Box::new(value))) };
            let erased: NonNull<GcBox<NonTraceable>> = ptr.cast();

            gc.strongs.push(erased);
            gc.runtime.bytes_allocated += element_size;
            gc.runtime.new_bytes += element_size;

            ptr
        })
    }

    fn alloc_ephemeron<K: Trace + ?Sized, V: Trace>(
        value: EphemeronBox<K, V>,
    ) -> NonNull<EphemeronBox<K, V>> {
        let element_size = size_of_val::<EphemeronBox<K, V>>(&value);
        BOA_GC.with(|st| {
            let mut gc = st.borrow_mut();

            Self::manage_state(&mut gc);
            // Safety: value cannot be a null pointer, since `Box` cannot return null pointers.
            let ptr = unsafe { NonNull::new_unchecked(Box::into_raw(Box::new(value))) };
            let erased: NonNull<dyn ErasedEphemeronBox> = ptr;

            gc.weaks.push(erased);
            gc.runtime.bytes_allocated += element_size;
            gc.runtime.new_bytes += element_size;

            ptr
        })
    }

    /// Tells the collector that `eph` got its key only now, so that the next young collection
    /// looks at it even if it is old.
    fn key_came_late<K: Trace + ?Sized + 'static, V: Trace + 'static>(
        eph: NonNull<EphemeronBox<K, V>>,
    ) {
        let erased: NonNull<dyn ErasedEphemeronBox> = eph;
        // SAFETY: the caller has a handle to the box.
        if unsafe { eph.as_ref() }.header().is_marked() {
            BOA_GC.with(|st| {
                let mut gc = st.borrow_mut();
                gc.late.push(erased);
                gc.cycle.key_came(erased);
            });
        }
    }

    fn alloc_weak_map<K: Trace + ?Sized, V: Trace>() -> WeakMap<K, V> {
        let weak_map = WeakMap {
            inner: Gc::new(GcRefCell::new(RawWeakMap::new())),
        };
        let weak = WeakGc::new(&weak_map.inner);

        BOA_GC.with(|st| {
            let mut gc = st.borrow_mut();

            let weak_box = WeakMapBox { map: weak };

            // Safety: value cannot be a null pointer, since `Box` cannot return null pointers.
            let ptr = unsafe { NonNull::new_unchecked(Box::into_raw(Box::new(weak_box))) };
            let erased: ErasedWeakMapBoxPointer = ptr;

            gc.weak_maps.push(erased);

            weak_map
        })
    }

    fn manage_state(gc: &mut BoaGc) {
        // What was allocated outside the heap since the last collection counts towards the next
        // one, so that garbage which keeps much behind a small box is found in time. It is not
        // part of the count of the heap: with the growth rule off, the threshold means what it
        // meant before.
        let outside = external_memory::since(
            external_memory::outside_total(),
            gc.runtime.outside_at_collection,
        );
        // Below 0: strings that were alive at the last collection are freed.
        let all_outside = gc.runtime.outside_old.saturating_add_signed(outside);
        let outside = outside.max(0).cast_unsigned();
        let count = gc.runtime.bytes_allocated.saturating_add(all_outside);
        let new_bytes = gc.runtime.new_bytes.saturating_add(outside);
        // This runs at every allocation, and is compiled into every place that allocates. So it asks
        // only whether there may be something to do.
        if count > gc.runtime.count_at || new_bytes > gc.runtime.look_at {
            Self::collect_if_due(gc, count, new_bytes, outside);
        }
    }

    /// Does what is due before an allocation: nothing, a young collection, a full one, or the next
    /// slice of one. `count` is what the threshold is compared with, `new_bytes` what is new since the
    /// last collection, `outside` the part of it outside the heap.
    #[cold]
    #[inline(never)]
    fn collect_if_due(gc: &mut BoaGc, count: usize, new_bytes: usize, outside: usize) {
        let threshold = gc.config.threshold;
        let reported = gc.runtime.outside_reported.saturating_add(outside);
        let patience = gc.runtime.patience();
        let most_outside = patience * MOST_OUTSIDE;
        let young_due = new_bytes > control::young() && control::growth();
        let due = count > threshold
            || young_due && reported > patience * SLICES_OUTSIDE
            || slices::settings().always;
        if control::growth() && (gc.cycle.is_running() || due && slices::wanted(gc)) {
            // A full collection in slices starts here. If it is not done some way above the threshold,
            // the whole heap is collected in one stop.
            if count > slices::bound(threshold) || reported > most_outside {
                Self::collect_all(gc);
                return;
            }
            if !gc.cycle.is_running() {
                gc.cycle.start(new_bytes);
            }
            let room = threshold
                .saturating_add(slices::slack(threshold))
                .saturating_sub(count)
                .min(most_outside - reported);
            if slices::advance(gc, new_bytes, room) {
                // After the last step nothing is new, and the next allocation looks again.
                if gc.runtime.new_bytes > 0 {
                    Self::look_later(gc, new_bytes);
                }
                return;
            }
        } else if count > threshold && (gc.runtime.bytes_allocated > threshold || control::growth())
        {
            Self::collect_all(gc);
            return;
        }

        if young_due {
            if reported > most_outside && !gc.cycle.is_running() {
                Self::collect_all(gc);
                return;
            } else if !gc.runtime.young_rests {
                Collector::collect_young(gc);
                return;
            }
        }
        Self::look_later(gc, new_bytes);
    }

    /// Sets when there may be something to do again. [`GcRuntimeData::look_again`] takes it back after a
    /// collection, and after every change of a setting that it depends on.
    fn look_later(gc: &mut BoaGc, new_bytes: usize) {
        let young = control::young();
        // Passed, and nothing was done: young collections rest, or there are none. What is left is the
        // limit for memory outside the heap.
        let mut next = if new_bytes <= young {
            young
        } else if gc.runtime.young_rests || !control::growth() {
            new_bytes.saturating_add(LOOK)
        } else {
            new_bytes
        };
        if slices::settings().always {
            next = new_bytes;
        } else if let Some(slice) = gc.cycle.next_slice() {
            next = next.min(slice);
        }
        gc.runtime.look_at = next;
        // A cycle goes on by the new bytes, not by the threshold that it has passed.
        gc.runtime.count_at = if gc.cycle.is_running() {
            slices::bound(gc.config.threshold)
        } else {
            gc.config.threshold
        };
    }

    fn collect_all(gc: &mut BoaGc) {
        Collector::collect(gc);

        // The next full collection is some way off from what this one left, further or nearer
        // than the last one was.
        if control::growth() {
            gc.config.threshold = next_threshold(gc.runtime.bytes_allocated, gc.runtime.patience());
        }
    }
}

/// Ends the process if it is dropped, which only an unwinding panic does: [`mem::forget`] it
/// when the work is done.
///
/// A collection that is left half done cannot be taken up again: the lists, marks and counts are
/// those of no state that the next one could start from.
struct AbortOnUnwind;

impl Drop for AbortOnUnwind {
    fn drop(&mut self) {
        std::process::abort();
    }
}

struct Unreachables {
    strong: Vec<GcErasedPointer>,
    weak: Vec<NonNull<dyn ErasedEphemeronBox>>,
}

/// This collector currently functions in three main phases
///
/// Mark -> Finalize -> Sweep
///
/// 1. Mark nodes as reachable.
/// 2. Finalize the unreachable nodes and the values of the dead ephemerons, then empty those.
/// 3. Sweep and drop all dead nodes.
///
/// A panic anywhere in a collection, from a `Trace`, a [`Finalize`] or a `Drop`, ends the process:
/// see `AbortOnUnwind`.
///
/// A full collection does this with all nodes, a young one with the new nodes only, those that
/// were allocated since the last collection. What survives is old, and only a full collection
/// frees it. Old nodes keep their mark bit, so the marking stops at them.
///
/// **Why a young collection frees nothing that is reachable.** No write is noted down. A handle
/// in an old node to a new one is counted in the new node's `ref_count`, as every handle is, and
/// is not found when the handles in the new nodes are counted. So the new node has more handles
/// than were found and is a root, as if the stack held it. This rests on:
///
/// - `trace`, `trace_non_roots` and `run_finalizer` report the same handles, each of them at most
///   once and each of them counted. A handle that is found twice hides one that is not found.
///   The count after the finalizers rests on this too.
/// - An ephemeron is emptied before its key is freed. An old one has an old key, because the key
///   is there before the ephemeron and all that survives becomes old at once. The exception is
///   in `BoaGc::late`.
/// - The counts of old nodes are not touched by a young collection
///   (`GcHeader::inc_non_root_count`): nothing would set them back.
///
/// A build with debug assertions checks these (`check.rs`), but it does not see every handle that is
/// found twice: only one whose target has fewer handles than were found. If there is another handle
/// to the target, on the stack for example, no check stops, and the target may be freed while that
/// handle is in use. So whoever writes a `Trace` for a shared owner has to keep the rule: it reports
/// what it holds only while it is the sole owner.
///
/// The nodes that a young collection looks at need not be the new ones: the same holds for any set of
/// nodes, and a full collection in slices ends with one over what its slices did not reach
/// (`slices.rs`).
///
/// A finalizer can bring a dead node back: it makes a handle to it, or moves one out of the dead
/// values. So the handles in the dead values are counted again after the finalizers, and if a dead
/// node has more handles than that, there is a second marking. It costs a walk over the dead
/// values only, and none if all their finalizers are empty (`trace::finalize_one`); the second
/// marking runs only when something did come back. The counts fall later,
/// in the sweep, when the dead values are dropped: those of old nodes too, which a full collection
/// then finds dead.
///
/// A better approach in a more concurrent structure may be to reorder.
///
/// Mark -> Sweep -> Finalize
struct Collector;

impl Collector {
    /// Run a collection on the full heap.
    fn collect(gc: &mut BoaGc) {
        let begin = slices::Watch::start();
        gc.runtime.full_collections += 1;
        gc.runtime.full_nodes = gc.strongs.len() + gc.weaks.len();
        let new = gc.runtime.new_bytes;
        Self::make_all_new(gc);
        let freed = Self::collect_new(gc);
        Self::after_full(gc, new, freed);
        gc.runtime.full_took = begin.elapsed();
    }

    /// What a full collection does at its end, in one stop or in slices. `new` bytes were new when it
    /// began, or at its last step, and it freed `freed`.
    fn after_full(gc: &mut BoaGc, new: usize, freed: usize) {
        // Most of what is new dies, so all of it is taken for garbage. That way the old garbage is rather
        // too small, by at most what survived of the new.
        let old = (gc.runtime.bytes_allocated + freed).saturating_sub(new);
        gc.runtime.old_lives = freed.saturating_sub(new) < old / LITTLE;

        gc.runtime.outside_old = 0;
        gc.runtime.outside_reported = 0;
        gc.runtime.young_rests = false;

        gc.strongs.shrink_to(gc.strongs.len() >> 2);
        gc.weaks.shrink_to(gc.weaks.len() >> 2);
        gc.weak_maps.shrink_to(gc.weak_maps.len() >> 2);
    }

    /// Runs a collection on what was allocated since the last one.
    fn collect_young(gc: &mut BoaGc) {
        let (outside, large) = (
            gc.runtime.outside_at_collection,
            gc.runtime.large_at_collection,
        );
        let new = gc.runtime.new_bytes;
        let survived = new.saturating_sub(Self::collect_new(gc));
        control::count_young(new, survived);

        // What was reported outside the heap since the last collection. Read only now: the strings
        // that this one freed are no longer in it.
        let outside = external_memory::since(gc.runtime.outside_at_collection, outside);
        let large = external_memory::since(gc.runtime.large_at_collection, large);
        // Of small blocks only the allocation is reported, so this does not fall.
        let small = outside.saturating_sub(large).max(0).cast_unsigned();

        // Nobody knows whose the reported bytes are, so the survivors get their share by size. A
        // large block is charged whole: the box that holds it is as small as any other, so its
        // share would be next to nothing while it may well be alive. So are the strings, which say
        // when they are freed. `large` is below 0 if strings that were charged before are freed.
        let share = if new == 0 {
            small
        } else {
            let share = small as u128 * survived as u128 / new as u128;
            usize::try_from(share).unwrap_or(usize::MAX)
        };
        gc.runtime.outside_old = gc
            .runtime
            .outside_old
            .saturating_add(share)
            .saturating_add_signed(large);
        gc.runtime.outside_reported = gc.runtime.outside_reported.saturating_add(small);

        // More than three quarters. Not with a size of 0, which asks for a collection at every
        // allocation. And not if the heap had little new: a few large texts brought this collection
        // then, the next one costs as little, and it may free such texts.
        gc.runtime.young_rests =
            survived > new - new / 4 && new > control::young() / 4 && control::young() > 0;
    }

    /// Makes every node new again, for a full collection.
    fn make_all_new(gc: &mut BoaGc) {
        #[cfg(debug_assertions)]
        check::old_and_new(gc);

        let old = mem::take(&mut gc.old);
        for node in &gc.strongs[..old.strongs] {
            // SAFETY: the lists hold valid nodes only.
            unsafe { node.as_ref() }.header.clear();
        }
        for eph in &gc.weaks[..old.weaks] {
            // SAFETY: as above.
            unsafe { eph.as_ref() }.header().clear();
        }
        gc.late.clear();
        gc.cycle.give_up();
    }

    /// Runs a collection on the new nodes, and makes those that survive old. Returns the bytes
    /// that were freed.
    fn collect_new(gc: &mut BoaGc) -> usize {
        let abort = AbortOnUnwind;
        control::count_collection();

        #[cfg(debug_assertions)]
        check::old_and_new(gc);
        #[cfg(debug_assertions)]
        check::trace_finds_what_is_counted(gc);

        let old = gc.old;
        let late = mem::take(&mut gc.late);

        Self::trace_non_roots(&gc.strongs[old.strongs..], &gc.weaks[old.weaks..]);

        let mut tracer = Tracer::new();

        let unreachables = Self::mark_heap(
            &mut tracer,
            &gc.strongs[old.strongs..],
            &gc.weaks[old.weaks..],
            &late,
            &gc.weak_maps[old.weak_maps..],
        );

        assert!(tracer.is_empty(), "The queue should be empty");

        #[cfg(debug_assertions)]
        check::nothing_reachable_is_dead(gc);

        // Only finalize if there are any unreachable nodes.
        if !unreachables.strong.is_empty() || !unreachables.weak.is_empty() {
            trace::take_finalized();
            // Finalize all the unreachable nodes.
            // SAFETY: All passed pointers are valid, since we won't deallocate until `Self::sweep`.
            unsafe { Self::finalize(&unreachables.strong) };
            // All finalizers run before the count below, those of ephemeron values too.
            for eph in &unreachables.weak {
                // SAFETY: as above.
                unsafe { eph.as_ref() }.run_finalizer();
            }

            let finalized = trace::take_finalized();
            // SAFETY: as above.
            #[cfg(debug_assertions)]
            assert!(
                finalized || !unsafe { Self::brought_back(&unreachables) },
                "a `run_finalizer` ran a finalizer that kept something, not by `finalize_one`"
            );

            // SAFETY: as above.
            let dead_ephemerons = if finalized && unsafe { Self::brought_back(&unreachables) } {
                gc.runtime.brought_back += 1;
                // Marks what a finalizer has brought back, and all that it holds.
                Self::mark_heap(
                    &mut tracer,
                    &gc.strongs[old.strongs..],
                    &gc.weaks[old.weaks..],
                    &late,
                    &gc.weak_maps[old.weak_maps..],
                )
                .weak
            } else {
                unreachables.weak
            };

            #[cfg(debug_assertions)]
            check::nothing_reachable_is_dead(gc);

            // Only now: a key that a finalizer has brought back keeps its ephemerons.
            // The values are finalized already, so their `Drop` must not do it again.
            let _guard = DropGuard::new();
            for eph in dead_ephemerons {
                // SAFETY: as above.
                unsafe { eph.as_ref() }.finalize_and_clear();
            }
        }

        #[cfg(debug_assertions)]
        check::no_ephemeron_has_a_dead_key(gc);

        let before = gc.runtime.bytes_allocated;

        // SAFETY: The head of our linked list is always valid per the invariants of our GC.
        unsafe {
            Self::sweep(
                &mut gc.strongs,
                &mut gc.weaks,
                old,
                &mut gc.runtime.bytes_allocated,
            );
        }

        let freed = before - gc.runtime.bytes_allocated;

        // Weak maps have to be cleared after the sweep, since the process dereferences GcBoxes.
        // An old map may keep emptied entries until the next full collection. A lookup does not
        // find them.
        retain_from(&mut gc.weak_maps, old.weak_maps, |w| {
            // SAFETY: The caller must ensure the validity of every node of `heap_start`.
            let node_ref = unsafe { w.as_ref() };

            if node_ref.is_live() {
                node_ref.clear_dead_entries();

                true
            } else {
                // SAFETY:
                // The `Allocator` must always ensure its start node is a valid, non-null pointer that
                // was allocated by `Box::from_raw(Box::new(..))`.
                let _unmarked_node = unsafe { Box::from_raw(w.as_ptr()) };

                false
            }
        });

        gc.old = Old {
            strongs: gc.strongs.len(),
            weaks: gc.weaks.len(),
            weak_maps: gc.weak_maps.len(),
        };
        gc.runtime.new_bytes = 0;
        gc.runtime.look_again();
        external_memory::count_after_collection(gc);
        gc.runtime.outside_at_collection = external_memory::outside_total();
        gc.runtime.large_at_collection = external_memory::large_total();

        // Once more: a finalizer or a `Drop` may have noted an address of what is freed now.
        control::next_epoch();

        mem::forget(abort);
        freed
    }

    fn trace_non_roots(strongs: &[GcErasedPointer], weaks: &[EphemeronPointer]) {
        // Count all the handles located in these nodes.
        // Then, we can find whether there is a reference from other places, and they are the roots.
        for node in strongs {
            // SAFETY: node must be valid as this phase cannot drop any node.
            let trace_non_roots_fn = unsafe { node.as_ref() }.trace_non_roots_fn();

            // SAFETY: The function pointer is appropriate for this node type because we extract it from it's VTable.
            unsafe {
                trace_non_roots_fn(*node);
            }
        }

        for eph in weaks {
            // SAFETY: node must be valid as this phase cannot drop any node.
            let eph_ref = unsafe { eph.as_ref() };
            eph_ref.trace_non_roots();
        }
    }

    /// Walk these nodes and mark any that are deemed reachable. `late` are the ephemerons of
    /// `BoaGc::late`.
    fn mark_heap(
        tracer: &mut Tracer,
        strongs: &[GcErasedPointer],
        weaks: &[EphemeronPointer],
        late: &[EphemeronPointer],
        weak_maps: &[ErasedWeakMapBoxPointer],
    ) -> Unreachables {
        // Walk the list, tracing and marking the nodes
        let mut strong_dead = Vec::new();
        let mut pending_ephemerons = Vec::new();

        // === Preliminary mark phase ===
        //
        // 0. Get the naive list of possibly dead nodes.
        for node in strongs {
            // SAFETY: node must be valid as this phase cannot drop any node.
            let node_ref = unsafe { node.as_ref() };
            if node_ref.is_rooted() {
                tracer.enqueue(*node);

                // SAFETY: all nodes must be valid as this phase cannot drop any node.
                unsafe {
                    tracer.trace_until_empty();
                }
            } else if !node_ref.is_marked() {
                strong_dead.push(*node);
            }
        }

        // 0.1. Early return if there are no ephemerons in the GC
        if weaks.is_empty() && late.is_empty() {
            strong_dead.retain_mut(|node| {
                // SAFETY: node must be valid as this phase cannot drop any node.
                unsafe { !node.as_ref().is_marked() }
            });
            return Unreachables {
                strong: strong_dead,
                weak: Vec::new(),
            };
        }

        // === Weak mark phase ===
        //
        //
        // 1. Get the naive list of ephemerons that are supposedly dead or their key is dead and
        // trace all the ephemerons that have roots and their keys are live. Also remove from
        // this list the ephemerons that are marked but their value is dead.
        for eph in weaks.iter().chain(late) {
            // SAFETY: node must be valid as this phase cannot drop any node.
            let eph_ref = unsafe { eph.as_ref() };
            let header = eph_ref.header();
            if header.is_rooted() {
                header.mark();
            }
            // SAFETY: the garbage collector ensures `eph_ref` always points to valid data.
            if unsafe { !eph_ref.trace(tracer) } {
                pending_ephemerons.push(*eph);
            }

            // SAFETY: all nodes must be valid as this phase cannot drop any node.
            unsafe {
                tracer.trace_until_empty();
            }
        }

        // 2. Trace all the weak pointers in the live weak maps to make sure they do not get swept.
        for w in weak_maps {
            // SAFETY: node must be valid as this phase cannot drop any node.
            let node_ref = unsafe { w.as_ref() };

            // SAFETY: The garbage collector ensures that all nodes are valid.
            unsafe { node_ref.trace(tracer) };

            // SAFETY: all nodes must be valid as this phase cannot drop any node.
            unsafe {
                tracer.trace_until_empty();
            }
        }

        // 3. Iterate through all pending ephemerons, removing the ones which have been successfully
        // traced. If there are no changes in the pending ephemerons list, it means that there are no
        // more reachable ephemerons from the remaining ephemeron values.
        let mut previous_len = pending_ephemerons.len();
        loop {
            pending_ephemerons.retain_mut(|eph| {
                // SAFETY: node must be valid as this phase cannot drop any node.
                let eph_ref = unsafe { eph.as_ref() };
                // SAFETY: the garbage collector ensures `eph_ref` always points to valid data.
                let is_key_marked = unsafe { !eph_ref.trace(tracer) };

                // SAFETY: all nodes must be valid as this phase cannot drop any node.
                unsafe {
                    tracer.trace_until_empty();
                }

                is_key_marked
            });

            if previous_len == pending_ephemerons.len() {
                break;
            }

            previous_len = pending_ephemerons.len();
        }

        // 4. The remaining list should contain the ephemerons that are either unreachable or its key
        // is dead. Cleanup the strong pointers since this procedure could have marked some more strong
        // pointers.
        strong_dead.retain_mut(|node| {
            // SAFETY: node must be valid as this phase cannot drop any node.
            unsafe { !node.as_ref().is_marked() }
        });

        Unreachables {
            strong: strong_dead,
            weak: pending_ephemerons,
        }
    }

    /// # Safety
    ///
    /// Passing invalid pointers will result in Undefined Behaviour.
    unsafe fn finalize(strong: &[GcErasedPointer]) {
        for &node in strong {
            // SAFETY: The caller must ensure all pointers inside `strong` are valid.
            let node_ref = unsafe { node.as_ref() };
            let run_finalizer_fn = node_ref.run_finalizer_fn();

            // SAFETY: The function pointer is appropriate for this node type because we extract it from it's VTable.
            unsafe {
                run_finalizer_fn(node);
            }
        }
    }

    /// Whether a finalizer has left a handle to something dead outside of what dies with it: one
    /// that it made, or one that it moved there.
    ///
    /// Counts the handles in the dead values once more. What has more handles than that now is
    /// held from somewhere else, and is a root for the marking that has to follow.
    ///
    /// # Safety
    ///
    /// Passing invalid pointers will result in Undefined Behaviour.
    unsafe fn brought_back(unreachables: &Unreachables) -> bool {
        let Unreachables { strong, weak } = unreachables;

        // SAFETY (all blocks): the caller must ensure that the pointers are valid.
        for node in strong {
            unsafe { node.as_ref() }.reset_non_root_count();
        }
        for eph in weak {
            unsafe { eph.as_ref() }.header().reset_non_root_count();
        }

        for &node in strong {
            let trace_non_roots_fn = unsafe { node.as_ref() }.trace_non_roots_fn();
            // SAFETY: The function is of this node's type.
            unsafe { trace_non_roots_fn(node) };
        }
        for eph in weak {
            unsafe { eph.as_ref() }.trace_non_roots();
        }

        strong
            .iter()
            .any(|node| unsafe { node.as_ref() }.is_rooted())
            || weak.iter().any(|eph| {
                let header = unsafe { eph.as_ref() }.header();
                !header.is_marked() && header.is_rooted()
            })
    }

    /// Frees the new nodes without a mark. `old` says where the new ones start.
    ///
    /// # Safety
    ///
    /// - Providing an invalid pointer in the `heap_start` or in any of the headers of each
    ///   node will result in Undefined Behaviour.
    /// - Providing a list of pointers that weren't allocated by `Box::into_raw(Box::new(..))`
    ///   will result in Undefined Behaviour.
    unsafe fn sweep(
        strong: &mut Vec<GcErasedPointer>,
        weak: &mut Vec<EphemeronPointer>,
        old: Old,
        total_allocated: &mut usize,
    ) {
        let _guard = DropGuard::new();

        // First the values of all dead boxes are dropped, then the boxes are freed: a value
        // gives back its handles when it is dropped, which writes to the header of the target,
        // and the target may be dead too. The old nodes are marked and stay.
        for node in &strong[old.strongs..] {
            // SAFETY: The caller must ensure the validity of every node of `heap_start`.
            let node_ref = unsafe { node.as_ref() };
            if !node_ref.is_marked() {
                let drop_value_fn = node_ref.drop_value_fn();

                // SAFETY: The function is of this node's type, the node is unreachable, and its
                // value is dropped only here.
                unsafe { drop_value_fn(*node) };
            }
        }
        for eph in &weak[old.weaks..] {
            // SAFETY: The caller must ensure the validity of every node of `heap_start`.
            let eph_ref = unsafe { eph.as_ref() };
            if !eph_ref.header().is_marked() {
                eph_ref.finalize_and_clear();
            }
        }

        retain_from(strong, old.strongs, |node| {
            // SAFETY: The caller must ensure the validity of every node of `heap_start`.
            let node_ref = unsafe { node.as_ref() };
            if node_ref.is_marked() {
                // It keeps its mark: it is old now.
                node_ref.reset_non_root_count();

                true
            } else {
                // SAFETY: The algorithm ensures only unmarked/unreachable pointers are dropped.
                // The caller must ensure all pointers were allocated by `Box::into_raw(Box::new(..))`.
                let free_fn = node_ref.free_fn();
                let size = node_ref.size();
                *total_allocated -= size;

                // SAFETY: The function pointer is appropriate for this node type because we extract it from it's VTable.
                unsafe {
                    free_fn(*node);
                }

                false
            }
        });

        retain_from(weak, old.weaks, |eph| {
            // SAFETY: The caller must ensure the validity of every node of `heap_start`.
            let eph_ref = unsafe { eph.as_ref() };
            let header = eph_ref.header();
            if header.is_marked() {
                header.reset_non_root_count();

                true
            } else {
                // SAFETY: The algorithm ensures only unmarked/unreachable pointers are dropped.
                // The caller must ensure all pointers were allocated by `Box::into_raw(Box::new(..))`.
                let unmarked_eph = unsafe { Box::from_raw(eph.as_ptr()) };
                let unallocated_bytes = size_of_val(&*unmarked_eph);
                *total_allocated -= unallocated_bytes;

                false
            }
        });
    }

    // Clean up the heap when BoaGc is dropped
    fn dump(gc: &mut BoaGc) {
        let abort = AbortOnUnwind;
        gc.old = Old::default();
        gc.late.clear();
        gc.cycle.give_up();

        // Weak maps have to be dropped first, since the process dereferences GcBoxes.
        // This can be done without initializing a dropguard since no GcBox's are being dropped.
        for node in mem::take(&mut gc.weak_maps) {
            // SAFETY:
            // The `Allocator` must always ensure its start node is a valid, non-null pointer that
            // was allocated by `Box::from_raw(Box::new(..))`.
            let _unmarked_node = unsafe { Box::from_raw(node.as_ptr()) };
        }

        // Not initializing a dropguard since this should only be invoked when BOA_GC is being dropped.
        let _guard = DropGuard::new();

        // As in `sweep`: all values first, then the memory.
        let strongs = mem::take(&mut gc.strongs);
        let weaks = mem::take(&mut gc.weaks);
        for node in &strongs {
            // SAFETY:
            // The `Allocator` must always ensure its start node is a valid, non-null pointer that
            // was allocated by `Box::from_raw(Box::new(..))`.
            let drop_value_fn = unsafe { node.as_ref() }.drop_value_fn();

            // SAFETY: The function is of this node's type, and its value is dropped only here.
            unsafe { drop_value_fn(*node) };
        }
        for node in &weaks {
            // SAFETY: as above; nothing is freed yet.
            unsafe { node.as_ref() }.finalize_and_clear();
        }

        for node in strongs {
            // SAFETY: as above.
            let free_fn = unsafe { node.as_ref() }.free_fn();

            // SAFETY: The value is dropped, and no handle is dropped after this loop starts.
            unsafe { free_fn(node) };
        }

        for node in weaks {
            // SAFETY:
            // The `Allocator` must always ensure its start node is a valid, non-null pointer that
            // was allocated by `Box::from_raw(Box::new(..))`.
            let _unmarked_node = unsafe { Box::from_raw(node.as_ptr()) };
        }

        mem::forget(abort);
    }
}

/// [`Vec::retain`] for the part of `list` that starts at `start`.
fn retain_from<T>(list: &mut Vec<T>, start: usize, keep: impl FnMut(&T) -> bool) {
    if start == 0 {
        list.retain(keep);
    } else if start < list.len() {
        let mut tail = list.split_off(start);
        tail.retain(keep);
        list.append(&mut tail);
    }
}

/// Forcefully runs a garbage collection of all inaccessible nodes.
pub fn force_collect() {
    BOA_GC.with(|current| {
        let mut gc = current.borrow_mut();

        if gc.runtime.bytes_allocated > 0 {
            Collector::collect(&mut gc);
        }
    });
}

#[cfg(test)]
mod test;

/// Returns `true` is any weak maps are currently allocated.
#[cfg(test)]
#[must_use]
pub fn has_weak_maps() -> bool {
    BOA_GC.with(|current| {
        let gc = current.borrow();

        !gc.weak_maps.is_empty()
    })
}
