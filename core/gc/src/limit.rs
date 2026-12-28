//! Trial for issue #2013 of the browser, not for merging: rules for the limit of bytes that are reported
//! outside the heap in small blocks before the whole heap is collected. The variable `BOA_GC_LIMIT`
//! chooses one, so that one program can be measured with all of them:
//!
//! - `now`: 64 `MiB`, as today.
//! - `flat`: 128 `MiB`.
//! - `heap`: 64 `MiB` and as much as the last full collection left alive in the heap.
//! - `gave`: twice as much after each collection by the limit that freed less than a quarter of the
//!   heap, up to 256 `MiB`; back to 64 after one that freed more.
//! - `cycle`: at 64 `MiB` a collection in slices starts, if one stop is expected to take 100 ms or
//!   more. Above 128 the whole heap is collected in one stop.
//! - `both`: the same, and at the threshold too.

use std::cell::Cell;

use crate::{BoaGc, MOST_OUTSIDE};

/// A cycle that is not done when so much was reported is given up for one stop.
pub(crate) const HARD: usize = 2 * MOST_OUTSIDE;
/// The most that `gave` allows.
const MOST: usize = 4 * MOST_OUTSIDE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    Now,
    Flat,
    Heap,
    Gave,
    Cycle,
    Both,
}

thread_local!(static RULE: Cell<Rule> = Cell::new(match std::env::var("BOA_GC_LIMIT").as_deref() {
    Err(_) | Ok("now") => Rule::Now,
    Ok("flat") => Rule::Flat,
    Ok("heap") => Rule::Heap,
    Ok("gave") => Rule::Gave,
    Ok("cycle") => Rule::Cycle,
    Ok("both") => Rule::Both,
    Ok(other) => panic!("BOA_GC_LIMIT={other}"),
}));

fn rule() -> Rule {
    RULE.with(Cell::get)
}

pub(crate) fn limit(gc: &BoaGc) -> usize {
    match rule() {
        Rule::Now | Rule::Cycle | Rule::Both => MOST_OUTSIDE,
        Rule::Flat => 2 * MOST_OUTSIDE,
        Rule::Heap => MOST_OUTSIDE.saturating_add(gc.runtime.full_alive),
        Rule::Gave => gc.runtime.limit_now.max(MOST_OUTSIDE),
    }
}

/// Whether the limit starts a cycle.
pub(crate) fn starts() -> bool {
    matches!(rule(), Rule::Cycle | Rule::Both)
}

/// Whether the threshold does.
pub(crate) fn threshold_starts() -> bool {
    rule() == Rule::Both
}

/// Called after a full collection by the limit. `before` bytes were in the heap when it began.
pub(crate) fn gave(gc: &mut BoaGc, before: usize) {
    let freed = before.saturating_sub(gc.runtime.bytes_allocated);
    gc.runtime.limit_now = if freed < before / 4 {
        gc.runtime
            .limit_now
            .max(MOST_OUTSIDE)
            .saturating_mul(2)
            .min(MOST)
    } else {
        MOST_OUTSIDE
    };
}
