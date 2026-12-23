//! Keeps recursion on the depth of a script or of its data from overflowing the stack.
//!
//! The parser, the compiler and some built-ins call themselves once for each level of nesting. At the
//! entry of those functions they check the stack that is left. When little is left, the work goes on
//! on a new piece of stack from the heap, and [`guard`] refuses once the pieces would be larger than
//! the budget of the thread, which the embedder sets with [`set_budget`].
//!
//! A syntax tree is also dropped by recursion, which nothing can check, and a sum of many terms makes
//! a deep tree without any recursion of the parser. So the parser limits the depth of the tree to
//! [`MAX_TREE_DEPTH`].

use std::cell::Cell;

/// The largest depth of a syntax tree that the parser builds.
///
/// Nesting and the links of a chain (`a+b+c`, `a.b.c`, `f()()`) both count.
pub const MAX_TREE_DEPTH: usize = 10_000;

/// The stack that one level of the recursion of the compiler, of a visitor or of a built-in may
/// need before the next check. With less left, a check continues on a new piece.
const RED_ZONE: usize = if cfg!(debug_assertions) {
    1024 * 1024
} else {
    256 * 1024
};

/// The same where a syntax tree is built or given up, which is by recursion without any check: it
/// has to hold the drop of a tree of [`MAX_TREE_DEPTH`], measured at 160 bytes a level in a debug
/// build and 64 in a release build.
const TREE_ZONE: usize = if cfg!(debug_assertions) {
    3 * 1024 * 1024
} else {
    1024 * 1024
};

/// The most levels that [`guard`] lets run inside each other, whatever the budget, so that what
/// ends in an error does not depend on how large the frames of a build are.
pub const MAX_RECURSION: usize = 50_000;

/// The size of one new piece of stack.
const SEGMENT: usize = if cfg!(debug_assertions) {
    32 * 1024 * 1024
} else {
    8 * 1024 * 1024
};

/// The budget of a thread that has not set one. A debug build has frames about five times as large.
pub const DEFAULT_BUDGET: usize = if cfg!(debug_assertions) {
    384 * 1024 * 1024
} else {
    64 * 1024 * 1024
};

thread_local! {
    static BUDGET: Cell<usize> = const { Cell::new(DEFAULT_BUDGET) };
    static GROWN: Cell<usize> = const { Cell::new(0) };
    static LEVELS: Cell<usize> = const { Cell::new(0) };
}

/// Sets how many bytes of stack, beyond the thread's own, recursion on this thread may take.
///
/// The memory is taken in pieces of several `MiB` while the recursion lasts. A budget smaller than one
/// piece allows none.
pub fn set_budget(bytes: usize) {
    BUDGET.set(bytes);
}

/// The budget that [`set_budget`] set.
#[must_use]
pub fn budget() -> usize {
    BUDGET.get()
}

/// The bytes left of the stack or piece that is running, where the platform tells.
///
/// Where it does not, the checks of this module let everything through.
#[must_use]
pub fn remaining() -> Option<usize> {
    stacker::remaining_stack()
}

fn is_below(needed: usize) -> bool {
    // Where the stack that is left is unknown, nothing is done.
    remaining().is_some_and(|left| left < needed)
}

/// Whether [`guard_tree`] would run its closure where it is: the usual case, which a caller can take
/// without passing its result through the `Option`.
#[inline]
#[must_use]
pub fn has_tree_room() -> bool {
    !is_below(TREE_ZONE)
}

/// A parsed tree that is kept: wherever it is dropped, which may be deep in a recursion or in a
/// sweep of the collector, the drop has [`with_tree_room`].
#[derive(Clone, Debug, Default)]
pub struct DeepTree<T: Default>(T);

impl<T: Default> DeepTree<T> {
    /// Keeps `tree`.
    pub const fn new(tree: T) -> Self {
        Self(tree)
    }
}

impl<T: Default> std::ops::Deref for DeepTree<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Default> Drop for DeepTree<T> {
    fn drop(&mut self) {
        let tree = std::mem::take(&mut self.0);
        with_tree_room(|| drop(tree));
    }
}

fn on_new_segment<T>(f: impl FnOnce() -> T) -> T {
    /// Takes the piece off the count again, also when `f` panics.
    struct Count;
    impl Drop for Count {
        fn drop(&mut self) {
            GROWN.set(GROWN.get() - SEGMENT);
        }
    }
    GROWN.set(GROWN.get() + SEGMENT);
    let _count = Count;
    stacker::grow(SEGMENT, f)
}

fn within_budget<T>(needed: usize, f: impl FnOnce() -> T) -> Option<T> {
    if !is_below(needed) {
        return Some(f());
    }
    if GROWN.get().saturating_add(SEGMENT) > budget() {
        return None;
    }
    Some(on_new_segment(f))
}

/// Runs `f`, which is one level of a recursion that has no other bound.
///
/// Returns `None`, without running `f`, if the recursion is too deep: [`MAX_RECURSION`] levels are
/// running, or the stack is low and the budget does not hold another piece.
pub fn guard<T>(f: impl FnOnce() -> T) -> Option<T> {
    /// Takes the level off the count again, also when `f` panics.
    struct Level;
    impl Drop for Level {
        fn drop(&mut self) {
            LEVELS.set(LEVELS.get() - 1);
        }
    }
    if LEVELS.get() >= MAX_RECURSION {
        return None;
    }
    LEVELS.set(LEVELS.get() + 1);
    let _level = Level;
    within_budget(RED_ZONE, f)
}

/// [`guard`] for a level of the parser, which [`MAX_TREE_DEPTH`] counts itself: the stack that it
/// keeps free holds the drop of what was parsed.
pub fn guard_tree<T>(f: impl FnOnce() -> T) -> Option<T> {
    within_budget(TREE_ZONE, f)
}

/// Runs `f`, which is one level of a recursion over a tree that [`MAX_TREE_DEPTH`] bounds, so that it
/// cannot fail: the budget is not looked at.
pub fn with_room<T>(f: impl FnOnce() -> T) -> T {
    if is_below(RED_ZONE) {
        on_new_segment(f)
    } else {
        f()
    }
}

/// Runs `f`, which parses a script or compiles what was parsed, and drops it: the outermost step,
/// which asks for twice what [`guard_tree`] keeps free, so that the levels inside it do not each
/// take a new piece.
pub fn with_tree_room<T>(f: impl FnOnce() -> T) -> T {
    if is_below(2 * TREE_ZONE) {
        on_new_segment(f)
    } else {
        f()
    }
}
