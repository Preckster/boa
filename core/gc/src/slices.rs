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
//! This file belongs to the topic `gc-slices` of the Preckster fork of Boa (see `PRECK.md`). It is
//! not part of Boa 0.22.0.

use std::{cell::Cell, collections::HashSet, fmt, mem, time::Duration};

use crate::{
    AbortOnUnwind, BoaGc, Collector, EphemeronPointer, Old, control, next_threshold, trace::Tracer,
};

/// So many new bytes, in the heap and reported outside it, bring the next slice.
const EVERY: usize = 256 << 10;
/// A cycle starts so many bytes before the threshold, or a quarter of the threshold if that is less.
/// As far above it the whole heap is collected in one stop.
const SLACK: usize = 16 << 20;
/// With fewer old nodes than this a full collection is short enough in one stop.
const LEAST: usize = 32 << 10;
/// The longest slice, where little room is left before the bound.
const LONGEST: Duration = Duration::from_millis(40);
/// Only if the last full collection took so long is the next one done in slices. A shorter one costs
/// less in one stop, and nobody sees it.
const LONG: Duration = Duration::from_millis(100);
/// How long a slice takes. It cannot stop inside one node.
const SHORTEST: Duration = Duration::from_millis(5);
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
    /// How long the last full collection took, at least, if the next one is a cycle.
    pub(crate) long: Duration,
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
        Settings { every: 0, work: 200, least: 0, long: Duration::ZERO, always: true }
    } else {
        Settings { every: EVERY, work: WORK, least: LEAST, long: LONG, always: false }
    }
) });
thread_local!(static GUESS: Cell<Guess> = Cell::new(match option_env!("BOA_GC_GUESS") {
    None => Guess::Honest,
    Some("nothing") => Guess::Nothing,
    Some("everything") => Guess::Everything,
    Some("random") => Guess::Random,
    Some(other) => panic!("BOA_GC_GUESS={other}"),
}));

/// Measures how long something takes. Where there may be no clock, everything takes no time.
pub(crate) struct Watch(#[cfg(not(target_family = "wasm"))] std::time::Instant);

impl Watch {
    pub(crate) fn start() -> Self {
        Self(
            #[cfg(not(target_family = "wasm"))]
            std::time::Instant::now(),
        )
    }

    #[cfg_attr(target_family = "wasm", allow(clippy::unused_self))]
    pub(crate) fn elapsed(&self) -> Duration {
        #[cfg(not(target_family = "wasm"))]
        return self.0.elapsed();
        #[cfg(target_family = "wasm")]
        Duration::ZERO
    }
}

pub(crate) fn settings() -> Settings {
    SETTINGS.with(Cell::get)
}

pub(crate) fn set_settings(settings: Settings) {
    SETTINGS.with(|current| current.set(settings));
    control::look_again();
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
    /// How many new bytes there were at the last slice.
    at: usize,
    /// How long the slices of this cycle took together.
    took: Duration,
    /// How long the next slice takes.
    pace: Duration,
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
            tracer: Tracer::counting(),
            pending: Vec::new(),
            keyed: Vec::new(),
            at: 0,
            took: Duration::ZERO,
            pace: SHORTEST,
        }
    }

    pub(crate) fn is_running(&self) -> bool {
        self.phase != Phase::Idle
    }

    /// Whether old nodes may have a count or the bit "reached" now.
    pub(crate) fn uses_old_headers(&self) -> bool {
        !matches!(self.phase, Phase::Idle | Phase::WeakMaps { .. })
    }

    #[cfg(test)]
    pub(crate) fn time(&mut self) -> &mut Duration {
        &mut self.took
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
        self.took = Duration::ZERO;
        // The last cycle has left the tracer that marks.
        self.tracer = Tracer::counting();
    }

    /// How many new bytes bring the next slice, if a cycle runs.
    pub(crate) fn next_slice(&self) -> Option<usize> {
        // The next is due when there are at least so many, and the allocator asks for more than that.
        self.is_running()
            .then(|| self.at.saturating_add(settings().every).saturating_sub(1))
    }

    /// Forgets the cycle. The caller sets the headers of the old nodes back.
    pub(crate) fn give_up(&mut self) {
        *self = Self::new();
    }
}

/// How far from the threshold a cycle starts, and where it ends in one stop.
pub(crate) fn slack(threshold: usize) -> usize {
    (threshold / 4).min(SLACK)
}

/// The rules of this trial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    Flat,
    Both,
    Paced,
    Paced50,
}

thread_local!(static RULE: Cell<Rule> = Cell::new(match std::env::var("BOA_GC_LIMIT").as_deref() {
    Ok("flat") => Rule::Flat,
    Ok("both") => Rule::Both,
    Err(_) | Ok("paced") => Rule::Paced,
    Ok("paced50") => Rule::Paced50,
    Ok(other) => panic!("BOA_GC_LIMIT={other}"),
}));

fn rule() -> Rule {
    RULE.with(Cell::get)
}

/// How far above the bound a cycle goes on, with the longest slices. A large block can bring the count
/// there at once.
pub(crate) fn overtime(threshold: usize) -> usize {
    match rule() {
        Rule::Flat | Rule::Both => 0,
        Rule::Paced | Rule::Paced50 => 3 * slack(threshold),
    }
}

/// How long the next slice takes, so that the cycle is done within `room` more bytes.
fn pace(gc: &BoaGc, room: usize, settings: Settings) -> Duration {
    if matches!(rule(), Rule::Flat | Rule::Both) {
        return SHORTEST;
    }
    // Together the slices take somewhat longer than one stop.
    let whole = forecast(gc, settings.least) * 5 / 4;
    let rest = whole.saturating_sub(gc.cycle.took).max(whole / 8);
    let slices = u32::try_from(room / settings.every.max(1)).unwrap_or(u32::MAX);
    (rest / slices.max(1)).clamp(SHORTEST, LONGEST)
}

/// Whether the next full collection is one in slices.
pub(crate) fn wanted(gc: &BoaGc) -> bool {
    let settings = settings();
    let long = if rule() == Rule::Paced50 {
        settings.long / 2
    } else {
        settings.long
    };
    rule() != Rule::Flat
        && settings.every != usize::MAX
        && gc.old.strongs + gc.old.weaks >= settings.least
        && forecast(gc, settings.least) >= long
}

/// How long a full collection in one stop would take now: the time of the last one, times the growth
/// of the heap since. A small heap says nothing about a large one.
fn forecast(gc: &BoaGc, least: usize) -> Duration {
    let nodes = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
    let then = nodes(gc.runtime.full_nodes);
    if then == 0 || gc.runtime.full_nodes < least {
        return gc.runtime.full_took;
    }
    gc.runtime.full_took * nodes(gc.strongs.len() + gc.weaks.len()) / then
}

/// Does the next part of the running cycle, if it is time for it. `new_bytes` are those since the
/// last collection, `room` those that are left before the bound. Returns whether the allocator has
/// stopped long enough.
pub(crate) fn advance(gc: &mut BoaGc, new_bytes: usize, room: usize) -> bool {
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
    gc.cycle.pace = pace(gc, room, settings);
    slice(gc, settings.work);
    settings.every > 0
}

/// Runs one slice of at most `work` nodes.
pub(crate) fn slice(gc: &mut BoaGc, work: usize) {
    let abort = AbortOnUnwind;
    let begin = Watch::start();

    let mut done = 0;
    while done < work && !matches!(gc.cycle.phase, Phase::Idle | Phase::Ready { .. }) {
        step(gc);
        done += 1;

        #[cfg(not(target_family = "wasm"))]
        if done.is_multiple_of(64) && begin.elapsed() >= gc.cycle.pace {
            break;
        }
    }
    gc.cycle.took += begin.elapsed();
    mem::forget(abort);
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
                cycle
                    .tracer
                    .settling(|tracer| unsafe { trace_fn(node, tracer) });
            } else if *weaks < old.weaks {
                let eph = gc.weaks[*weaks];
                *weaks += 1;
                // SAFETY: as above.
                let eph_ref = unsafe { eph.as_ref() };
                cycle.tracer.settling(|tracer| eph_ref.trace_value(tracer));
            } else {
                cycle.tracer = Tracer::reaching();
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
                    cycle.tracer.settling(|tracer| tracer.enqueue(node));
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
                if !cycle
                    .tracer
                    .settling(|tracer| unsafe { eph_ref.trace(tracer) })
                {
                    cycle.pending.push(eph);
                }
            } else if let Some(eph) = cycle.pending.get(*pending) {
                // SAFETY: old nodes are freed by the last step only.
                if cycle
                    .tracer
                    .settling(|tracer| unsafe { eph.as_ref().trace(tracer) })
                {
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
                cycle.phase = Phase::Idle;
            }
        }
    }
}

/// The one stop of a cycle: a collection over S, which takes the place of the next young one. What it
/// leaves is old. It is the full collection in every count.
pub(crate) fn last_step(gc: &mut BoaGc) {
    let Phase::Ready { strongs, mut weaks } = gc.cycle.phase else {
        return;
    };

    let begin = Watch::start();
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
    gc.runtime.full_nodes = gc.strongs.len() + gc.weaks.len();
    Collector::collect_new(gc);
    Collector::after_full(gc);
    // All its parts: in one stop it would take about as long.
    gc.runtime.full_took = gc.cycle.took + begin.elapsed();
    if control::growth() {
        gc.config.threshold = next_threshold(gc.runtime.bytes_allocated);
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
