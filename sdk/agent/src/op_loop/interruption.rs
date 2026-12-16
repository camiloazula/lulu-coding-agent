//! How in-flight work ends when it does not settle: an op that interrupted
//! it ([`Interrupted`], [`Shutdown`]), and how a turn task or a compaction
//! ended on its own ([`TurnTaskEnd`], [`CompactionEnd`]).

use crate::{SettledTurn, TurnError};

/// Why in-flight work (a turn, a compaction, a gated action) stopped before
/// it finished: an op that arrived while it ran
/// ([`Agent::serve_busy_op`]) interrupted it.
pub(super) enum Interrupted {
    /// `Cancel` or a session-reset barrier arrived: the in-flight work stops,
    /// the agent stays alive.
    Cancelled,
    /// `Shutdown` arrived: the in-flight work stops and the op loop ends.
    Shutdown,
}

/// The op loop must end: a `Shutdown` arrived.
pub(super) struct Shutdown;

/// How [`Agent::drive_turn`] resolved the in-flight turn task when no op
/// interrupted it: it settled, the turn failed (the conversation could not
/// be loaded or the agent errored), or the task panicked. The caller records
/// and saves the pair only on `Settled`; a cancel saves the request with an
/// interruption marker, and every other end leaves the saved conversation
/// untouched.
pub(super) enum TurnTaskEnd {
    /// The turn settled with a final answer.
    Settled(SettledTurn),
    /// The turn failed (surfaced to the CLI, history preserved).
    Failed(TurnError),
    /// The turn task panicked mid-flight.
    Panicked(tokio::task::JoinError),
}

/// Result of a history-maintenance run that no op interrupted (shared by the
/// manual `/compact` op and the after-turn auto trigger). The agent maps the
/// capability's [`capabilities_core::HistoryMaintenanceOutcome`] onto these.
/// The maintainer, not the agent, writes any rewrite to session memory.
pub(super) enum CompactionEnd {
    /// Compaction landed in session memory; history shrank from `before` to
    /// `after` messages.
    Applied { before: usize, after: usize },
    /// The maintainer declined to change history — below its auto-threshold,
    /// too short, or a genuine no-op. Not an error; history is untouched.
    Unchanged,
    /// No compaction capability is loaded (there is no maintainer to ask).
    Unavailable,
    /// The maintainer attempted a pass but the result was unacceptable (it
    /// didn't shrink, would have wiped the conversation, or the store failed),
    /// or there is no session memory to compact. History is left untouched.
    /// `reason` is surfaced verbatim.
    Failed { reason: String },
}
