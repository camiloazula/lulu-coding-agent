//! History-maintenance strategy (compaction), as a capability-owned
//! [`HistoryMaintainer`].
//!
//! All compaction policy lives here, together with the read-modify-write
//! against the session-memory store:
//!
//! - the auto-threshold — an [`HistoryMaintenanceTrigger::AutoAfterTurn`] pass
//!   only fires once the agent's request-shaped `used_tokens` crosses
//!   [`WindowPlan::compact_trigger`] of a bounded window;
//! - the transcript is loaded from [`HistoryMaintenanceContext::memory`], the
//!   one store that holds the conversation;
//! - result acceptance — a rewrite is saved only when it actually shrank the
//!   estimated history tokens, and never wipes the conversation;
//! - failure wording and no-op behavior.
//!
//! The agent only triggers [`HistoryMaintainer::maintain`] at safe lifecycle
//! points and relays the outcome; it holds no copy of the conversation.

use async_trait::async_trait;
use capabilities_core::budget::WindowPlan;
use capabilities_core::{
    CompactionEstimate, HistoryMaintainer, HistoryMaintenanceContext, HistoryMaintenanceOutcome,
    HistoryMaintenanceTrigger, MemoryError,
};
use model::Message;

use crate::compactor::LlmSummaryCompactor;

/// The concrete compaction maintainer: an LLM-summary strategy with a mechanical
/// fallback, gated by the auto-threshold and validated for actual shrinkage.
pub(crate) struct CompactionMaintainer;

#[async_trait]
impl HistoryMaintainer for CompactionMaintainer {
    async fn maintain(&self, ctx: &HistoryMaintenanceContext) -> HistoryMaintenanceOutcome {
        // Auto triggers are subject to the compaction threshold; a manual
        // `/compact` bypasses it and always attempts a pass. Decided before
        // touching the store, so a declined auto pass costs no read.
        if ctx.trigger == HistoryMaintenanceTrigger::AutoAfterTurn && !over_threshold(ctx) {
            return HistoryMaintenanceOutcome::Unchanged;
        }
        if ctx.session_id.is_empty() {
            return HistoryMaintenanceOutcome::Unchanged;
        }

        let messages = match ctx.memory.load_transcript(&ctx.session_id).await {
            Ok(messages) => messages,
            // A reserved id whose first turn has not been saved yet: there is
            // no conversation to compact.
            Err(MemoryError::NotFound(_)) => return HistoryMaintenanceOutcome::Unchanged,
            Err(error) => {
                return HistoryMaintenanceOutcome::Failed(format!(
                    "could not read the conversation: {error}"
                ))
            }
        };

        let before = messages.len();
        let before_tokens = model::estimate::history_tokens(&messages);
        // Run the LLM-summary strategy (mechanical fallback inside). It never
        // returns an empty history, and its mechanical path guarantees
        // no-op-or-shrink by construction.
        let mut summary = None;
        let candidate = LlmSummaryCompactor
            .compact(messages, ctx.model.clone(), &mut summary)
            .await;
        let candidate = match classify(before_tokens, candidate) {
            Ok(candidate) => candidate,
            Err(outcome) => return outcome,
        };
        // Messages the pass wrote (the summary pair) belong to this
        // conversation too; kept messages already carry their ids.
        let candidate: Vec<Message> = candidate
            .into_iter()
            .map(|message| {
                if message.conversation_id.is_some() {
                    message
                } else {
                    message.stamped(None, Some(&ctx.session_id))
                }
            })
            .collect();

        // One save, written as one record (a `history` line appended to the
        // log in one write): the agent may drop this future on cancel, and
        // the transcript is then either the old conversation or the rewrite,
        // never a mix.
        if let Err(error) = ctx
            .memory
            .save_transcript(&ctx.session_id, &candidate, &ctx.model_label, &ctx.cwd)
            .await
        {
            return HistoryMaintenanceOutcome::Failed(format!(
                "could not save the compacted conversation: {error}"
            ));
        }
        HistoryMaintenanceOutcome::Replaced {
            before,
            after: candidate.len(),
            summary,
        }
    }

    fn estimate(&self, messages: &[Message]) -> Option<CompactionEstimate> {
        LlmSummaryCompactor.estimate(messages)
    }
}

/// Whether an auto pass is warranted: the agent's request-shaped estimate has
/// crossed the compaction trigger of the model's limits. Sized off the same
/// [`WindowPlan`] the request cycle uses, so an input limit below the
/// window (an engine's, or one learned from an out-of-memory refusal) moves
/// the trigger under it. An unbounded window never triggers.
fn over_threshold(ctx: &HistoryMaintenanceContext) -> bool {
    let plan = WindowPlan::compute(&ctx.limits, &ctx.engine_profile);
    plan.is_bounded() && ctx.used_tokens > plan.compact_trigger
}

/// Judge a strategy's `candidate` against the pre-compaction token size. This
/// is the result-acceptance policy:
///
/// - empty candidate → [`HistoryMaintenanceOutcome::Failed`] (never wipe the
///   conversation, even if a strategy is buggy);
/// - strictly fewer estimated tokens → `Ok(candidate)`, to be saved;
/// - equal tokens → [`HistoryMaintenanceOutcome::Unchanged`] (a genuine no-op,
///   e.g. a history too short to summarize meaningfully);
/// - more tokens → [`HistoryMaintenanceOutcome::Failed`] (the rewrite would grow
///   the prompt; leave history untouched rather than loop on the next
///   over-threshold check).
fn classify(
    before_tokens: usize,
    candidate: Vec<Message>,
) -> Result<Vec<Message>, HistoryMaintenanceOutcome> {
    if candidate.is_empty() {
        return Err(HistoryMaintenanceOutcome::Failed(
            "compactor produced an empty conversation; history left unchanged".to_string(),
        ));
    }
    let after_tokens = model::estimate::history_tokens(&candidate);
    match after_tokens.cmp(&before_tokens) {
        std::cmp::Ordering::Less => Ok(candidate),
        std::cmp::Ordering::Equal => Err(HistoryMaintenanceOutcome::Unchanged),
        std::cmp::Ordering::Greater => Err(HistoryMaintenanceOutcome::Failed(format!(
            "compactor did not shrink estimated history tokens \
             ({before_tokens} in, {after_tokens} out); history left unchanged"
        ))),
    }
}

#[cfg(test)]
mod tests;
