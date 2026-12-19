//! What the turn's answers claimed and were sent back for: each problem
//! goes back once a turn.

use std::collections::HashSet;

use crate::claims_pass::Issue;

/// What was claimed and put back this turn, a part of the [`super::Ledger`].
#[derive(Default, Debug)]
pub(crate) struct Claims {
    /// Whether the partial-read rule has bounced an answer this turn.
    pub(crate) coverage_bounced: bool,
    /// The keys of the claims-pass problems put to the model this turn: each
    /// goes back once ([`crate::claims_pass::Issue::key`]).
    pub(crate) claims_bounced: HashSet<String>,
    /// The count problems sent back this turn: an identical one goes back
    /// once ([`crate::feedback::contradicted_count_feedback`]).
    pub(crate) counts_bounced: HashSet<String>,
    /// The answer the claims pass last read and what it found, until the
    /// next tool call: the finish note reuses it rather than run the pass
    /// again on the same answer.
    pub(crate) last_pass: Option<(String, Vec<Issue>)>,
}
