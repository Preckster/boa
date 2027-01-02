//! Execution engine bits.

use crate::api::Match;
use crate::insn::CompiledRegex;
use crate::position::PositionType;

/// A trait for finding the next match in a regex.
/// This is broken out from Executor to avoid needing to thread lifetimes
/// around.
pub trait MatchProducer: core::fmt::Debug {
    /// The position type of our indexer.
    type Position: PositionType;

    /// \return an initial position for the given start offset.
    fn initial_position(&self, offset: usize) -> Option<Self::Position>;

    /// Attempt to match at the given location.
    /// \return either the Match and the position to start looking for the next
    /// match, or None on failure.
    fn next_match(
        &mut self,
        pos: Self::Position,
        next_start: &mut Option<Self::Position>,
    ) -> Option<Match>;

    /// Attempt to match at exactly the given position without searching forward.
    /// \return the Match if a match begins at `pos`, or None otherwise.
    fn match_at(&mut self, pos: Self::Position) -> Option<Match>;
}

/// A trait for executing a regex.
pub trait Executor<'r, 't>: MatchProducer {
    /// The ASCII variant.
    type AsAscii: Executor<'r, 't>;

    /// Construct a new Executor.
    fn new(re: &'r CompiledRegex, text: &'t str) -> Self;
}

/// A struct which enables iteration over matches.
#[derive(Debug)]
pub struct Matches<Producer: MatchProducer> {
    mp: Producer,
    position: Option<Producer::Position>,
}

impl<Producer: MatchProducer> Matches<Producer> {
    pub fn new(mp: Producer, start: usize) -> Self {
        let position = mp.initial_position(start);
        Matches { mp, position }
    }
}

impl<Producer: MatchProducer> Iterator for Matches<Producer> {
    type Item = Match;
    fn next(&mut self) -> Option<Self::Item> {
        let pos = self.position?;
        self.mp.next_match(pos, &mut self.position)
    }
}

impl<'r, Input: crate::indexing::InputIndexer>
    Matches<crate::classicalbacktrack::BacktrackExecutor<'r, Input>>
{
    /// Gives up the search soon after `stop` is set, which any thread may do. The iterator then
    /// yields `None`, or in rare cases (inside a negative lookaround) a match that means nothing:
    /// the caller must read the flag before it uses the result. (A change of the Boa fork.)
    #[must_use]
    pub fn stop_on(mut self, stop: &'r core::sync::atomic::AtomicBool) -> Self {
        self.mp.set_stop(stop);
        self
    }

    /// With `true`, a match has to begin where the search does (the flag `y` of ECMAScript): the
    /// positions after it are not tried. (A change of the Boa fork.)
    #[must_use]
    pub fn only_here(mut self, only_here: bool) -> Self {
        self.mp.set_only_here(only_here);
        self
    }
}
