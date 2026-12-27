use std::{cell::Cell, fmt};

const MARK_MASK: u32 = 1 << (u32::BITS - 1);
/// Set on old nodes by a full collection in slices (topic `gc-slices`).
const REACHED_MASK: u32 = 1 << (u32::BITS - 2);
const NON_ROOTS_MASK: u32 = !(MARK_MASK | REACHED_MASK);
const NON_ROOTS_MAX: u32 = NON_ROOTS_MASK;

/// The `Gcheader` contains the `GcBox`'s and `EphemeronBox`'s current state for the `Collector`'s
/// Mark/Sweep as well as a pointer to the next node in the heap.
///
/// `ref_count` is the number of Gc instances, and `non_root_count` is the number of
/// Gc instances in the heap. `non_root_count` also includes Mark Flag bit.
///
/// The next node is set by the `Allocator` during initialization and by the
/// `Collector` during the sweep phase.
pub(crate) struct GcHeader {
    ref_count: Cell<u32>,
    non_root_count: Cell<u32>,
}

impl GcHeader {
    /// Creates a new [`GcHeader`] with a root of 1 and next set to None.
    pub(crate) fn new() -> Self {
        Self {
            ref_count: Cell::new(1),
            non_root_count: Cell::new(0),
        }
    }

    /// Returns the [`GcHeader`]'s current ref count.
    pub(crate) fn ref_count(&self) -> u32 {
        self.ref_count.get()
    }

    /// Returns the [`GcHeader`]'s current non-roots count
    pub(crate) fn non_root_count(&self) -> u32 {
        self.non_root_count.get() & NON_ROOTS_MASK
    }

    /// Increments [`GcHeader`]'s non-roots count, unless the node is marked.
    ///
    /// Handles are counted before anything is marked, so a marked node is an old one in a young
    /// collection. Its count has to stay 0: a young collection does not sweep it and would not set
    /// it back, and a later full collection would find fewer handles from outside than there are.
    pub(crate) fn inc_non_root_count(&self) {
        if self.is_marked() {
            return;
        }

        let non_root_count = self.non_root_count.get() & NON_ROOTS_MASK;

        // `non_root_count` must not exceed `ref_count`.
        // This prevents `is_rooted()` from returning false on live objects,
        // which would cause a UAF.
        // `inc_ref_count` caps `ref_count` at `NON_ROOTS_MAX`, ensuring
        // `ref_count` is always reachable.
        if non_root_count < self.ref_count.get() {
            self.non_root_count
                .set(self.non_root_count.get().wrapping_add(1));
        } else {
            // Saturated: `non_root_count` has reached `ref_count`.
            // The debug assertion below catches corrupted state (non_root_count > ref_count),
            // which is unreachable through this function but can occur via direct field writes
            // in unsafe code or tests.
            debug_assert_eq!(
                non_root_count,
                self.ref_count.get(),
                "non_root_count exceeded ref_count: state corruption detected \
                 (only reachable via direct field writes that bypass the saturation cap)"
            );
        }
    }

    /// Counts a handle that a slice has found, if the node is old. The count of a new node stays 0:
    /// young collections run between the slices.
    ///
    /// The count can be higher than the number of handles that there are now, because the program
    /// runs between the slices and may have dropped some. So it stops there, and nothing is wrong.
    pub(crate) fn inc_old_non_root_count(&self) {
        if self.is_marked() && self.is_rooted() {
            self.non_root_count.set(self.non_root_count.get() + 1);
        }
    }

    /// Decreases [`GcHeader`]'s current non-roots count.
    pub(crate) fn reset_non_root_count(&self) {
        self.non_root_count
            .set(self.non_root_count.get() & !NON_ROOTS_MASK);
    }

    /// Returns a bool for whether [`GcHeader`]'s mark bit is 1.
    pub(crate) fn is_marked(&self) -> bool {
        self.non_root_count.get() & MARK_MASK != 0
    }

    #[inline]
    pub(crate) fn inc_ref_count(&self) {
        // Mark this as `cold` since the ref count will
        // (almost) never overflow.
        #[cold]
        #[inline(never)]
        fn overflow_panic() {
            panic!("too many references to a gc allocation");
        }

        let count = self.ref_count.get().wrapping_add(1);

        // `non_root_count` shares storage with the mark bit and the bit "reached" (using 30 bits).
        // A `ref_count` > `NON_ROOTS_MAX` would make `is_rooted()` always true,
        // leaking memory. Treat this as a hard error identically to `u32` wrap.
        // Check before writing to maintain a clean `ref_count` on `catch_unwind`.
        if count == 0 || count > NON_ROOTS_MAX {
            overflow_panic();
        }

        self.ref_count.set(count);
    }

    #[inline]
    pub(crate) fn dec_ref_count(&self) {
        self.ref_count.set(self.ref_count.get() - 1);
    }

    /// Check if the gc object is rooted.
    ///
    /// # Note
    ///
    /// This only gives valid result if the we have run through the
    /// tracing non roots phase.
    pub(crate) fn is_rooted(&self) -> bool {
        self.non_root_count() < self.ref_count()
    }

    /// Sets [`GcHeader`]'s mark bit to 1.
    pub(crate) fn mark(&self) {
        self.non_root_count
            .set(self.non_root_count.get() | MARK_MASK);
    }

    /// Whether a slice has reached this node. Only old ones are.
    pub(crate) fn is_reached(&self) -> bool {
        self.non_root_count.get() & REACHED_MASK != 0
    }

    /// Notes that a slice has reached this node, if it is old. Returns whether that is new.
    pub(crate) fn reach(&self) -> bool {
        let new = self.is_marked() && !self.is_reached();
        if new {
            self.set_reached(true);
        }
        new
    }

    pub(crate) fn set_reached(&self, reached: bool) {
        let rest = self.non_root_count.get() & !REACHED_MASK;
        self.non_root_count
            .set(rest | if reached { REACHED_MASK } else { 0 });
    }

    /// Leaves the mark bit alone, as an old node has it between two collections.
    pub(crate) fn set_old(&self) {
        self.non_root_count.set(MARK_MASK);
    }

    /// Sets [`GcHeader`]'s mark bit and its non-roots count to 0.
    pub(crate) fn clear(&self) {
        self.non_root_count.set(0);
    }

    /// The mark bit and the non-roots count, for [`Self::set_state`].
    #[cfg(debug_assertions)]
    pub(crate) fn state(&self) -> u32 {
        self.non_root_count.get()
    }

    /// Takes one handle out of the non-roots count. Returns `false` if there is none left.
    #[cfg(debug_assertions)]
    pub(crate) fn take_from_non_root_count(&self) -> bool {
        if self.non_root_count() == 0 {
            return false;
        }
        self.non_root_count.set(self.non_root_count.get() - 1);
        true
    }

    #[cfg(debug_assertions)]
    pub(crate) fn set_state(&self, state: u32) {
        self.non_root_count.set(state);
    }
}

impl fmt::Debug for GcHeader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GcHeader")
            .field("marked", &self.is_marked())
            .field("ref_count", &self.ref_count.get())
            .field("non_root_count", &self.non_root_count())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_to_a_marked_node_are_not_counted() {
        let header = GcHeader::new();
        header.inc_ref_count();
        header.inc_non_root_count();
        header.mark();
        assert!(header.is_marked());

        header.inc_non_root_count();
        assert!(header.is_marked());
        assert_eq!(header.non_root_count(), 1);
    }

    #[test]
    fn reset_preserves_mark() {
        let header = GcHeader::new();
        header.inc_non_root_count();
        header.mark();

        header.reset_non_root_count();
        assert_eq!(header.non_root_count(), 0);
        assert!(header.is_marked());
    }

    #[test]
    #[should_panic(expected = "too many references to a gc allocation")]
    fn inc_ref_panics() {
        let header = GcHeader::new();
        header.ref_count.set(NON_ROOTS_MAX);

        header.inc_ref_count();
    }

    #[test]
    fn is_rooted_before_saturation() {
        let header = GcHeader::new();
        header.inc_ref_count();

        header.inc_non_root_count();
        assert!(header.is_rooted());

        header.inc_non_root_count();
        assert!(!header.is_rooted());
    }

    #[test]
    fn saturation_at_higher_ref_count() {
        let header = GcHeader::new();
        header.inc_ref_count();
        header.inc_ref_count();

        header.inc_non_root_count();
        header.inc_non_root_count();
        header.inc_non_root_count(); // saturates at ref_count
        header.inc_non_root_count(); // no-op
        assert_eq!(header.non_root_count(), 3);
        assert!(!header.is_rooted());
    }

    #[test]
    fn slices_leave_new_nodes_alone() {
        let header = GcHeader::new();
        header.inc_old_non_root_count();
        assert!(!header.reach());
        assert_eq!(header.non_root_count.get(), 0);

        header.mark();
        header.inc_old_non_root_count();
        // More than there are.
        header.inc_old_non_root_count();
        assert_eq!(header.non_root_count(), 1);
        assert!(header.reach());
        assert!(!header.reach());
        assert!(header.is_reached() && header.is_marked());
        assert_eq!(header.non_root_count(), 1);

        header.set_old();
        assert!(!header.is_reached() && header.is_marked());
        assert_eq!(header.non_root_count(), 0);
    }

    #[test]
    fn clear_takes_the_mark_and_the_count() {
        let header = GcHeader::new();
        header.inc_ref_count();
        header.inc_non_root_count();
        header.mark();
        header.clear();
        assert!(!header.is_marked());
        assert_eq!(header.non_root_count(), 0);
        assert_eq!(header.ref_count(), 2);
    }

    /// Verifies `debug_assert!` panics if `inc_non_root_count` exceeds `ref_count`.
    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "non_root_count exceeded ref_count: state corruption detected")]
    fn debug_assert_fires_when_non_root_exceeds_ref_count() {
        let header = GcHeader::new();
        // Corrupt the state to bypass the cap.
        header.non_root_count.set(2);
        header.inc_non_root_count(); // triggers debug_assert_eq!
    }
}
