//! A full collection in slices: the search for old garbage runs a few milliseconds at a time,
//! between the program's own work, and one short stop decides.
//!
//! **The slices only guess.** They count the handles in the old nodes, mark from what looks like a
//! root and put what they did not reach at the end of the lists. The program runs in between, so
//! the guess can be wrong: a handle that is *moved* from a node which is not looked at yet into one
//! that is done is seen nowhere. No write is noted down.
//!
//! **The last step decides, and trusts none of it.** It is a young collection (see
//! `Collector` in `lib.rs`) over a set S: the nodes that were not reached, and all that are
//! new or became old since. The argument for young collections does not need S to be the new nodes.
//! A handle from outside S to a node in it is counted in `ref_count` and not found among the
//! handles in S, so the node is a root. It needs three things at that moment:
//!
//! - **S1.** Every node outside S has the mark bit and every count of it is 0; every node in S has
//!   neither.
//! - **S2.** An ephemeron whose key is in S is in S. The key is the one pointer into the heap that
//!   is not a counted handle. An ephemeron that gets its key during the cycle is put into S for
//!   that (`Cycle::keyed`).
//! - **S3.** What young collections rely on: `trace` and `trace_non_roots` report the same handles,
//!   each once and each counted.
//!
//! So a wrong guess costs time: what lives is looked at again, or garbage stays until the next
//! cycle. It never frees what is reachable.
//!
//! **Between two slices** young collections run as always. Their premise is that new nodes have no
//! mark and no count, so the slices never write to the header of a new node, and keep no pointer to
//! one: a young collection may free it. Old nodes are freed by the last step alone. What is promoted
//! during a cycle is added at the end of the old part of the lists.
//!
//! **What is dead is dropped and freed in slices too** ([`Dead`]). The last step runs the finalizers
//! and empties the ephemerons, so nothing can reach the dead any more, and takes them out of the
//! lists. Their values still hold handles, which are counted: what they point to in the lists looks
//! like a root to a collection that comes between, and stays. No node in the lists holds a handle to
//! a dead one, or that would not be dead. A handle that is dropped writes to the header of its
//! target, which may be dead as well, so the first box is freed after the last value is dropped.
//! The next cycle begins after that, and a full collection in one stop finishes them first.
//!
//! This file belongs to the topic `gc-slices` of the Preckster fork of Boa (see `PRECK.md`). It is
//! not part of Boa 0.22.0.

use std::{cell::Cell, collections::HashSet, fmt, mem};

use crate::{
    AbortOnUnwind, BoaGc, Collector, DropGuard, EphemeronPointer, GcErasedPointer, Old, control,
    external_memory, next_threshold, trace::Tracer,
};

/// So many new bytes, in the heap and reported outside it, bring the next slice.
const EVERY: usize = 256 << 10;
/// A cycle starts so many bytes before the threshold, or a quarter of the threshold if that is less.
/// As far above it the whole heap is collected in one stop.
const SLACK: usize = 16 << 20;
/// With fewer old nodes than this a full collection is short enough in one stop.
const LEAST: usize = 32 << 10;
/// How long a slice takes. It cannot stop inside one node.
#[cfg(not(target_family = "wasm"))]
const MILLISECONDS: u64 = 5;
/// The most nodes of a slice.
#[cfg(not(target_family = "wasm"))]
const WORK: usize = usize::MAX;
/// There may be no clock.
#[cfg(target_family = "wasm")]
const WORK: usize = 32 << 10;
/// So often the ephemerons without a reached key are gone through again. The rest is left to the last
/// step.
const ROUNDS: usize = 8;

/// When slices run, and how long they are.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Settings {
    /// New bytes for each slice. `usize::MAX`: no slices.
    pub(crate) every: usize,
    /// The most nodes of a slice.
    pub(crate) work: usize,
    /// The fewest old nodes for a cycle.
    pub(crate) least: usize,
    /// Whether a new cycle starts as soon as the last one has ended, whatever the threshold is.
    pub(crate) always: bool,
}

/// What the split is told that the slices have reached. All but the first are for tests of the claim
/// that a wrong guess frees nothing that is alive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Guess {
    Honest,
    Nothing,
    Everything,
    Random,
}

// Both can be set for a whole build, to run a test suite with them.
thread_local!(static SETTINGS: Cell<Settings> = const { Cell::new(
    if option_env!("BOA_GC_SLICES_ALWAYS").is_some() {
        Settings { every: 0, work: 200, least: 0, always: true }
    } else {
        Settings { every: EVERY, work: WORK, least: LEAST, always: false }
    }
) });
thread_local!(static GUESS: Cell<Guess> = Cell::new(match option_env!("BOA_GC_GUESS") {
    None => Guess::Honest,
    Some("nothing") => Guess::Nothing,
    Some("everything") => Guess::Everything,
    Some("random") => Guess::Random,
    Some(other) => panic!("BOA_GC_GUESS={other}"),
}));

pub(crate) fn settings() -> Settings {
    SETTINGS.with(Cell::get)
}

pub(crate) fn set_settings(settings: Settings) {
    SETTINGS.with(|current| current.set(settings));
}

#[cfg(test)]
pub(crate) fn set_guess(guess: Guess) {
    GUESS.with(|current| current.set(guess));
}

/// Where a cycle is. The numbers are places in the lists of [`BoaGc`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// No cycle.
    #[default]
    Idle,
    /// Counts the handles in the old nodes, those to other old nodes only.
    Count { strongs: usize, weaks: usize },
    /// Sets the bit "reached" on what has more handles than were found, and on all that it holds.
    Mark {
        strongs: usize,
        weaks: usize,
        /// The place in [`Cycle::pending`].
        pending: usize,
        rounds: usize,
        /// Whether something was reached since the last round over the pending ones began.
        changed: bool,
    },
    /// Puts the ephemerons that were not reached, or whose key was not, at the end of the old ones.
    /// What is before `front` stays, what is from `back` on goes.
    SplitWeaks { front: usize, back: usize },
    /// The same for the other nodes. `weaks` is where S begins among the ephemerons.
    SplitStrongs {
        weaks: usize,
        front: usize,
        back: usize,
    },
    /// The last step can run. S begins at these places.
    Ready { strongs: usize, weaks: usize },
    /// The last step is done. The old weak maps lose their emptied entries.
    WeakMaps { next: usize },
    /// The values of the dead are dropped, those before `next` are.
    Drop { next: usize },
    /// The boxes of the dead are freed.
    Free,
}

/// What the last step has found dead and is not freed yet.
#[derive(Default)]
pub(crate) struct Dead {
    strongs: Vec<GcErasedPointer>,
    /// Emptied already.
    weaks: Vec<EphemeronPointer>,
    /// The sizes of all of them. They are in the count of the heap until they are freed.
    bytes: usize,
}

impl Dead {
    pub(crate) fn push_strong(&mut self, node: GcErasedPointer, size: usize) {
        self.strongs.push(node);
        self.bytes += size;
    }

    pub(crate) fn push_weak(&mut self, eph: EphemeronPointer, size: usize) {
        self.weaks.push(eph);
        self.bytes += size;
    }
}

/// The state of a full collection in slices.
pub(crate) struct Cycle {
    phase: Phase,
    /// Holds old nodes only, which nothing frees between two slices.
    tracer: Tracer,
    /// The ephemerons that are not reached, or whose key is not. Old ones only.
    pending: Vec<EphemeronPointer>,
    /// The old ephemerons that got their key during this cycle. Young collections empty
    /// `BoaGc::late`, and leave this alone.
    keyed: Vec<EphemeronPointer>,
    dead: Dead,
    /// How many new bytes there were at the last slice.
    at: usize,
}

impl fmt::Debug for Cycle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cycle")
            .field("phase", &self.phase)
            .finish_non_exhaustive()
    }
}

impl Cycle {
    pub(crate) fn new() -> Self {
        Self {
            phase: Phase::Idle,
            tracer: Tracer::reaching(),
            pending: Vec::new(),
            keyed: Vec::new(),
            dead: Dead::default(),
            at: 0,
        }
    }

    pub(crate) fn is_running(&self) -> bool {
        self.phase != Phase::Idle
    }

    /// Whether old nodes may have a count or the bit "reached" now.
    pub(crate) fn uses_old_headers(&self) -> bool {
        !matches!(self.phase, Phase::Idle) && !self.is_past_the_last_step()
    }

    /// Whether only the rests of a cycle are left to do.
    pub(crate) fn is_past_the_last_step(&self) -> bool {
        matches!(
            self.phase,
            Phase::WeakMaps { .. } | Phase::Drop { .. } | Phase::Free
        )
    }

    pub(crate) fn dead(&mut self) -> &mut Dead {
        &mut self.dead
    }

    pub(crate) fn dead_bytes(&self) -> usize {
        self.dead.bytes
    }

    /// How many allocations of the dead are not freed.
    pub(crate) fn dead_allocations(&self) -> usize {
        self.dead.strongs.len() + self.dead.weaks.len()
    }

    #[cfg(test)]
    pub(crate) fn phase(&self) -> Phase {
        self.phase
    }

    /// Notes that an old ephemeron got its key only now.
    pub(crate) fn key_came(&mut self, eph: EphemeronPointer) {
        if self.uses_old_headers() {
            self.keyed.push(eph);
        }
    }

    /// Begins a cycle. The old nodes have a mark and no count.
    pub(crate) fn start(&mut self, new_bytes: usize) {
        debug_assert!(!self.is_running());
        self.phase = Phase::Count {
            strongs: 0,
            weaks: 0,
        };
        self.at = new_bytes;
    }

    /// Forgets the cycle. The caller sets the headers of the old nodes back, and has called
    /// [`finish_the_dead`].
    pub(crate) fn give_up(&mut self) {
        debug_assert_eq!(self.dead_allocations(), 0);
        *self = Self::new();
    }
}

/// How far from the threshold a cycle starts, and where it ends in one stop.
pub(crate) fn slack(threshold: usize) -> usize {
    (threshold / 4).min(SLACK)
}

/// Whether the next full collection is one in slices.
pub(crate) fn wanted(gc: &BoaGc) -> bool {
    let settings = settings();
    settings.every != usize::MAX && gc.old.strongs + gc.old.weaks >= settings.least
}

/// Does the next part of the running cycle, if it is time for it. `new_bytes` are those since the
/// last collection. Returns whether the allocator has stopped long enough.
pub(crate) fn advance(gc: &mut BoaGc, new_bytes: usize) -> bool {
    let settings = settings();
    // A collection has set the count of new bytes back.
    let last = if new_bytes < gc.cycle.at {
        0
    } else {
        gc.cycle.at
    };
    if new_bytes - last < settings.every {
        gc.cycle.at = last;
        return false;
    }

    gc.cycle.at = new_bytes;
    if matches!(gc.cycle.phase, Phase::Ready { .. }) {
        last_step(gc);
        return true;
    }
    slice(gc, settings.work);
    settings.every > 0
}

/// Runs one slice of at most `work` nodes.
pub(crate) fn slice(gc: &mut BoaGc, work: usize) {
    let abort = AbortOnUnwind;
    #[cfg(not(target_family = "wasm"))]
    let begin = std::time::Instant::now();
    let before = gc.cycle.is_past_the_last_step().then(|| {
        (
            external_memory::outside_total(),
            external_memory::large_total(),
        )
    });

    let mut done = 0;
    while done < work && !matches!(gc.cycle.phase, Phase::Idle | Phase::Ready { .. }) {
        step(gc);
        done += 1;

        #[cfg(not(target_family = "wasm"))]
        if done.is_multiple_of(64)
            && begin.elapsed() >= std::time::Duration::from_millis(MILLISECONDS)
        {
            break;
        }
    }
    if let Some(before) = before {
        count_what_was_given_back(gc, before);
    }
    mem::forget(abort);
}

/// Brings the counts up to date after values of the dead were dropped. `outside` and `large` are the
/// totals of `external_memory` before that.
fn count_what_was_given_back(gc: &mut BoaGc, (outside, large): (usize, usize)) {
    // The heap was borrowed, so a `Drop` could not change its count.
    external_memory::count_after_collection(gc);
    // The last step has set the estimate of what the old objects hold to 0, with the large strings of
    // the dead in it. That they are freed now makes no room for new ones.
    let runtime = &mut gc.runtime;
    let given = external_memory::outside_total().wrapping_sub(outside);
    runtime.outside_at_collection = runtime.outside_at_collection.wrapping_add(given);
    let given = external_memory::large_total().wrapping_sub(large);
    runtime.large_at_collection = runtime.large_at_collection.wrapping_add(given);
}

/// Drops and frees what is left of the dead, in one stop.
pub(crate) fn finish_the_dead(gc: &mut BoaGc) {
    if gc.cycle.is_past_the_last_step() {
        while gc.cycle.is_running() {
            slice(gc, usize::MAX);
        }
    }
}

/// Looks at one node, or goes on to the next phase.
#[allow(clippy::too_many_lines)] // One arm for each phase.
pub(crate) fn step(gc: &mut BoaGc) {
    let old = gc.old;
    let cycle = &mut gc.cycle;
    match &mut cycle.phase {
        Phase::Idle | Phase::Ready { .. } => {}

        Phase::Count { strongs, weaks } => {
            if *strongs < old.strongs {
                let node = gc.strongs[*strongs];
                *strongs += 1;
                // SAFETY: the lists hold valid nodes only.
                let trace_fn = unsafe { node.as_ref() }.trace_fn();
                // SAFETY: the function is of this node's type.
                unsafe { trace_fn(node, &mut Tracer::counting()) };
            } else if *weaks < old.weaks {
                let eph = gc.weaks[*weaks];
                *weaks += 1;
                // SAFETY: as above.
                unsafe { eph.as_ref() }.trace_value(&mut Tracer::counting());
            } else {
                cycle.phase = Phase::Mark {
                    strongs: 0,
                    weaks: 0,
                    pending: 0,
                    rounds: 0,
                    changed: true,
                };
            }
        }

        Phase::Mark {
            strongs,
            weaks,
            pending,
            rounds,
            changed,
        } => {
            // SAFETY: the queue holds old nodes only, and nothing has freed one since.
            if unsafe { cycle.tracer.trace_next() } {
                *changed = true;
            } else if *strongs < old.strongs {
                // What a young collection promotes meanwhile comes here too. It has no count, so it
                // is taken for a root.
                let node = gc.strongs[*strongs];
                *strongs += 1;
                // SAFETY: the lists hold valid nodes only.
                if unsafe { node.as_ref() }.is_rooted() {
                    cycle.tracer.enqueue(node);
                }
            } else if *weaks < old.weaks {
                let eph = gc.weaks[*weaks];
                *weaks += 1;
                // SAFETY: as above.
                let eph_ref = unsafe { eph.as_ref() };
                if eph_ref.header().is_rooted() {
                    eph_ref.header().reach();
                }
                // SAFETY: as above, and the value is only traced.
                if !unsafe { eph_ref.trace(&mut cycle.tracer) } {
                    cycle.pending.push(eph);
                }
            } else if let Some(eph) = cycle.pending.get(*pending) {
                // SAFETY: old nodes are freed by the last step only.
                if unsafe { eph.as_ref().trace(&mut cycle.tracer) } {
                    cycle.pending.swap_remove(*pending);
                    *changed = true;
                } else {
                    *pending += 1;
                }
            } else if *changed && *rounds < ROUNDS {
                *pending = 0;
                *rounds += 1;
                *changed = false;
            } else {
                cycle.pending = Vec::new();
                cycle.phase = Phase::SplitWeaks {
                    front: 0,
                    back: old.weaks,
                };
                spoil_the_guess(gc);
            }
        }

        // The ephemerons come first: the bit of their keys goes in the next phase.
        Phase::SplitWeaks { front, back } => {
            if front < back {
                // SAFETY: the lists hold valid nodes only.
                let eph_ref = unsafe { gc.weaks[*front].as_ref() };
                if eph_ref.header().is_reached() && eph_ref.has_no_key_or_a_reached_one() {
                    eph_ref.header().set_old();
                    *front += 1;
                } else {
                    *back -= 1;
                    gc.weaks.swap(*front, *back);
                }
            } else {
                cycle.phase = Phase::SplitStrongs {
                    weaks: *front,
                    front: 0,
                    back: old.strongs,
                };
            }
        }

        Phase::SplitStrongs { weaks, front, back } => {
            if front < back {
                // SAFETY: the lists hold valid nodes only.
                let header = &unsafe { gc.strongs[*front].as_ref() }.header;
                if header.is_reached() {
                    header.set_old();
                    *front += 1;
                } else {
                    *back -= 1;
                    gc.strongs.swap(*front, *back);
                }
            } else {
                cycle.phase = Phase::Ready {
                    strongs: *front,
                    weaks: *weaks,
                };
            }
        }

        Phase::WeakMaps { next } => {
            if *next < old.weak_maps {
                let map = gc.weak_maps[*next];
                // SAFETY: the list holds valid boxes only.
                let map_ref = unsafe { map.as_ref() };
                if map_ref.is_live() {
                    map_ref.clear_dead_entries();
                    *next += 1;
                } else {
                    // The old ones stay in front of the new ones.
                    let last = old.weak_maps - 1;
                    gc.weak_maps.swap(*next, last);
                    gc.weak_maps.swap_remove(last);
                    gc.old.weak_maps = last;
                    // SAFETY: it was made by `Box::into_raw`, and is in the list no longer.
                    drop(unsafe { Box::from_raw(map.as_ptr()) });
                }
            } else {
                cycle.phase = Phase::Drop { next: 0 };
            }
        }

        Phase::Drop { next } => {
            if let Some(node) = cycle.dead.strongs.get(*next) {
                *next += 1;
                let _guard = DropGuard::new();
                // SAFETY: the boxes of the dead are freed in the next phase.
                let drop_value_fn = unsafe { node.as_ref() }.drop_value_fn();
                // SAFETY: the function is of this node's type, nothing reaches the node, and its
                // value is dropped only here.
                unsafe { drop_value_fn(*node) };
            } else {
                cycle.phase = Phase::Free;
            }
        }

        Phase::Free => {
            let size = if let Some(node) = cycle.dead.strongs.pop() {
                // SAFETY: the box is freed only here.
                let node_ref = unsafe { node.as_ref() };
                let (free_fn, size) = (node_ref.free_fn(), node_ref.size());
                // SAFETY: the function is of this node's type. All values are dropped, so nobody has
                // a handle to it.
                unsafe { free_fn(node) };
                size
            } else if let Some(eph) = cycle.dead.weaks.pop() {
                // SAFETY: it was made by `Box::into_raw`, and is freed only here. As above.
                let eph = unsafe { Box::from_raw(eph.as_ptr()) };
                size_of_val(&*eph)
            } else {
                cycle.dead = Dead::default();
                cycle.phase = Phase::Idle;
                0
            };
            cycle.dead.bytes -= size;
            gc.runtime.bytes_allocated -= size;
        }
    }
}

/// The one stop of a cycle: a collection over S, which takes the place of the next young one. What it
/// leaves is old. It is the full collection in every count.
pub(crate) fn last_step(gc: &mut BoaGc) {
    let Phase::Ready { strongs, mut weaks } = gc.cycle.phase else {
        return;
    };

    // S2 has to hold now, not when the ephemerons were split.
    let keyed: HashSet<*const ()> = mem::take(&mut gc.cycle.keyed)
        .into_iter()
        .map(|eph| eph.as_ptr().cast_const().cast())
        .collect();
    let mut i = 0;
    while !keyed.is_empty() && i < weaks {
        if keyed.contains(&gc.weaks[i].as_ptr().cast_const().cast()) {
            weaks -= 1;
            gc.weaks.swap(i, weaks);
        } else {
            i += 1;
        }
    }

    // S1. What was promoted during the split lies behind the boundary too.
    for node in &gc.strongs[strongs..gc.old.strongs] {
        // SAFETY: the lists hold valid nodes only.
        unsafe { node.as_ref() }.header.clear();
    }
    for eph in &gc.weaks[weaks..gc.old.weaks] {
        // SAFETY: as above.
        unsafe { eph.as_ref() }.header().clear();
    }
    gc.old = Old {
        strongs,
        weaks,
        weak_maps: gc.old.weak_maps,
    };
    // All of them are in S: their keys are new, or came during the cycle.
    gc.late.clear();
    gc.cycle.phase = Phase::WeakMaps { next: 0 };

    gc.runtime.full_collections += 1;
    gc.runtime.sliced_collections += 1;
    Collector::collect_new(gc, Collector::set_aside);
    Collector::after_full(gc);
    if control::growth() {
        gc.config.threshold = next_threshold(gc.runtime.bytes_allocated - gc.cycle.dead.bytes);
    }
}

/// Makes the guess wrong, if a test asks for it. The split takes the bits as they are then, so S2
/// holds with any guess.
fn spoil_the_guess(gc: &BoaGc) {
    let guess = GUESS.with(Cell::get);
    if guess == Guess::Honest {
        return;
    }

    // Random numbers (xorshift), others in every cycle and the same in every run.
    let mut random = 0x9E37_79B9_7F4A_7C15_u64
        .wrapping_mul(u64::try_from(gc.runtime.full_collections).unwrap_or(0) + 1);
    let mut reached = || match guess {
        Guess::Nothing => false,
        Guess::Everything => true,
        Guess::Honest | Guess::Random => {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random >> 63 == 0
        }
    };
    for node in &gc.strongs[..gc.old.strongs] {
        // SAFETY: the lists hold valid nodes only.
        unsafe { node.as_ref() }.header.set_reached(reached());
    }
    for eph in &gc.weaks[..gc.old.weaks] {
        // SAFETY: as above.
        unsafe { eph.as_ref() }.header().set_reached(reached());
    }
}
