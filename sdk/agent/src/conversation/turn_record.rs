//! A turn's types: what a caller hands the bundle ([`TurnRequest`]), how
//! the turn ended ([`TurnEnd`], [`TurnError`]), the answer not yet recorded
//! ([`SettledTurn`]), the record ready to save ([`TurnRecord`]), and a
//! history-maintenance pass the bundle prepared ([`HistoryMaintenancePass`]).

use std::sync::Arc;

use capabilities_core::{
    AsyncCleanupTracker, HistoryMaintainer, HistoryMaintenanceContext, HistoryMaintenanceOutcome,
    MemoryError,
};
use model::{ApprovalProvider, DeferredCall, Message, Part, Usage};
use thiserror::Error;

use crate::commands::context_report::ContextBreakdown;
use crate::run::{RunError, TurnIncomplete};

/// One user turn in a session, as a caller hands it to
/// [`AgentBundle::run_turn`](crate::AgentBundle::run_turn).
pub struct TurnRequest {
    /// The conversation the turn continues. Empty: a conversation that is
    /// neither loaded nor saved.
    pub session_id: String,
    /// The id the run stamps on every message it appends
    /// ([`tool_offload::new_run_id`](crate::bundle::tool_offload::new_run_id) makes
    /// one). The caller keeps it: a cancelled run returns nothing, and its
    /// record
    /// ([`AgentBundle::record_cancelled_turn`](crate::AgentBundle::record_cancelled_turn))
    /// is stamped with it.
    pub run_id: String,
    /// The user's message, with `@file` mentions already expanded
    /// ([`AgentBundle::expand_input`](crate::AgentBundle::expand_input)).
    pub text: String,
    /// Images carried out-of-band from `text` so the agent builds a
    /// multimodal request.
    pub images: Vec<Part>,
    /// The approval channel the permission capability's gate asks.
    pub approval: Arc<dyn ApprovalProvider>,
    /// Completion registry for cancellation-only async lifecycle hooks. A
    /// caller that may abort the turn keeps a clone and awaits it before its
    /// next boundary.
    pub cleanup_tracker: AsyncCleanupTracker,
    /// `/retry`: `text` is the last question
    /// ([`AgentBundle::retry_question`](crate::AgentBundle::retry_question))
    /// run again from scratch. The model does not see that question's
    /// earlier attempts, and nothing is resumed. Otherwise the turn resumes
    /// the session's unfinished last turn, if there is one.
    pub retry: bool,
}

/// How a turn ended.
pub enum TurnEnd {
    /// The agent produced its answer; record it with
    /// [`AgentBundle::record_turn`](crate::AgentBundle::record_turn).
    Settled(SettledTurn),
    /// The run stopped on tool calls that need a decision.
    Deferred(Vec<DeferredCall>),
}

/// Why a turn produced no end.
#[derive(Debug, Error)]
pub enum TurnError {
    /// The conversation saved under the session id could not be read.
    #[error("failed to load the conversation: {0}")]
    Load(MemoryError),
    /// The agent's run failed.
    #[error(transparent)]
    Agent(#[from] RunError),
}

/// A turn whose answer is final but not yet recorded. Opaque: the durable
/// conversation it carries is only ever handed back to the bundle.
pub struct SettledTurn {
    pub(super) session_id: String,
    /// The conversation the turn started from.
    pub(super) history: Vec<Message>,
    pub(super) text: String,
    pub(super) images: Vec<Part>,
    /// Every message the run appended, user message first.
    pub(super) new_messages: Vec<Message>,
    /// The final answer with leaked meta-tags filtered out; empty when the
    /// turn ended incomplete.
    pub(super) output: String,
    /// Why the turn stopped before finishing, when it did.
    pub(super) incomplete: Option<TurnIncomplete>,
    /// What the model reported when the turn ran out of steps
    /// ([`crate::IncompleteReason::has_report`]): its last message; empty for
    /// any other ending.
    pub(super) report: String,
    /// The turn resumed an unfinished one: the message the model saw led
    /// with the recovery note, and the durable pair keeps the user's words.
    pub(super) recovered: bool,
    pub(super) usage: Usage,
}

impl SettledTurn {
    /// The final user-facing answer, filtered the same way as the live
    /// stream. Empty for an incomplete turn, which has no answer.
    #[must_use]
    pub fn output(&self) -> &str {
        &self.output
    }

    /// Why the turn stopped before finishing, or `None` when it answered.
    #[must_use]
    pub fn incomplete(&self) -> Option<&TurnIncomplete> {
        self.incomplete.as_ref()
    }

    #[must_use]
    pub fn usage(&self) -> &Usage {
        &self.usage
    }
}

/// A recorded turn ready to save: the conversation extended by the turn's
/// durable pair, and the context gauge measured over it.
pub struct TurnRecord {
    pub(super) session_id: String,
    pub(super) conversation: Vec<Message>,
    pub(super) context: ContextBreakdown,
}

impl TurnRecord {
    /// The next request's size over the extended conversation.
    #[must_use]
    pub fn context(&self) -> &ContextBreakdown {
        &self.context
    }
}

/// A history-maintenance pass the bundle prepared: the session's sole
/// maintainer and the context naming the store that holds the conversation.
pub struct HistoryMaintenancePass {
    pub(super) maintainer: Arc<dyn HistoryMaintainer>,
    pub(super) ctx: HistoryMaintenanceContext,
}

impl HistoryMaintenancePass {
    /// Run the pass. The maintainer reads the transcript, decides, and saves
    /// any rewrite back in one atomic save; dropping this future mid-pass
    /// leaves either the old conversation or the whole rewrite.
    pub async fn run(&self) -> HistoryMaintenanceOutcome {
        self.maintainer.maintain(&self.ctx).await
    }
}
