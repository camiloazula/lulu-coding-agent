//! History-maintenance strategy (compaction), as a capability-owned
//! [`HistoryMaintainer`].
//!
//! This is where the compaction *policy* the engine used to own now lives:
//!
//! - the auto-threshold — an [`HistoryMaintenanceTrigger::AutoAfterTurn`] pass
//!   only fires once the engine's request-shaped `used_tokens` crosses
//!   [`BudgetLadder::compact_trigger`] of a bounded window;
//! - result acceptance — a rewrite is committed only when it actually shrank
//!   the estimated history tokens, and never wipes the conversation;
//! - failure wording and no-op behavior.
//!
//! The engine only calls [`HistoryMaintainer::maintain`] at safe lifecycle
//! points and commits a [`HistoryMaintenanceOutcome::Replace`] transactionally.

use async_trait::async_trait;
use capabilities_core::budget::BudgetLadder;
use capabilities_core::{
    HistoryMaintainer, HistoryMaintenanceContext, HistoryMaintenanceOutcome,
    HistoryMaintenanceTrigger,
};
use model::Message;

use crate::compactor::LlmSummaryCompactor;

/// The concrete compaction maintainer: an LLM-summary strategy with a mechanical
/// fallback, gated by the auto-threshold and validated for actual shrinkage.
pub(crate) struct CompactionMaintainer;

#[async_trait]
impl HistoryMaintainer for CompactionMaintainer {
    async fn maintain(
        &self,
        ctx: &HistoryMaintenanceContext,
        messages: Vec<Message>,
    ) -> HistoryMaintenanceOutcome {
        // Auto triggers are subject to the compaction threshold; a manual
        // `/compact` bypasses it and always attempts a pass. This is the
        // auto-compaction decision the engine used to own.
        if ctx.trigger == HistoryMaintenanceTrigger::AutoAfterTurn && !over_threshold(ctx) {
            return HistoryMaintenanceOutcome::Unchanged;
        }

        let before_tokens = model::estimate::history_tokens(&messages);
        // Run the LLM-summary strategy (mechanical fallback inside). It never
        // returns an empty history, and its mechanical path guarantees
        // no-op-or-shrink by construction.
        let candidate = LlmSummaryCompactor
            .compact(messages, ctx.model.clone())
            .await;

        classify(before_tokens, candidate)
    }
}

/// Whether an auto pass is warranted: the engine's request-shaped estimate has
/// crossed the compaction-trigger fraction of the (bounded) window. Sized off
/// the same [`BudgetLadder`] the `/context` gauge uses, so the trigger is
/// exactly the gauge's "Autocompact buffer" boundary. An unbounded window
/// (`0`) never triggers.
fn over_threshold(ctx: &HistoryMaintenanceContext) -> bool {
    let ladder = BudgetLadder::new(ctx.context_window);
    ladder.is_bounded() && ctx.used_tokens > ladder.compact_trigger
}

/// Classify a strategy's `candidate` against the pre-compaction token size.
/// This is the result-acceptance policy the engine used to own:
///
/// - empty candidate → [`HistoryMaintenanceOutcome::Failed`] (never wipe the
///   conversation, even if a strategy is buggy);
/// - strictly fewer estimated tokens → [`HistoryMaintenanceOutcome::Replace`];
/// - equal tokens → [`HistoryMaintenanceOutcome::Unchanged`] (a genuine no-op,
///   e.g. a history too short to summarize meaningfully);
/// - more tokens → [`HistoryMaintenanceOutcome::Failed`] (the rewrite would grow
///   the prompt; leave history untouched rather than loop on the next
///   over-threshold check).
fn classify(before_tokens: usize, candidate: Vec<Message>) -> HistoryMaintenanceOutcome {
    if candidate.is_empty() {
        return HistoryMaintenanceOutcome::Failed(
            "compactor produced an empty conversation; history left unchanged".to_string(),
        );
    }
    let after_tokens = model::estimate::history_tokens(&candidate);
    match after_tokens.cmp(&before_tokens) {
        std::cmp::Ordering::Less => HistoryMaintenanceOutcome::Replace(candidate),
        std::cmp::Ordering::Equal => HistoryMaintenanceOutcome::Unchanged,
        std::cmp::Ordering::Greater => HistoryMaintenanceOutcome::Failed(format!(
            "compactor did not shrink estimated history tokens \
             ({before_tokens} in, {after_tokens} out); history left unchanged"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use model::{
        BoxStream, CompletionRequest, CompletionResponse, Model, ModelError, StopReason, Usage,
    };

    /// Builds a maintenance context with an explicit window / usage so the
    /// threshold and model-call behavior can be exercised in isolation.
    fn ctx(
        trigger: HistoryMaintenanceTrigger,
        context_window: usize,
        used_tokens: usize,
        model: Arc<dyn Model>,
    ) -> HistoryMaintenanceContext {
        HistoryMaintenanceContext {
            trigger,
            session_id: Arc::from("test-session"),
            model,
            context_window,
            used_tokens,
        }
    }

    /// A model that returns a short fixed summary — long histories shrink.
    struct ShortSummaryModel;
    #[async_trait::async_trait]
    impl Model for ShortSummaryModel {
        fn name(&self) -> &'static str {
            "short-summary-model"
        }
        async fn complete(
            &self,
            _req: CompletionRequest,
        ) -> Result<CompletionResponse, ModelError> {
            Ok(CompletionResponse {
                message: Message::assistant_text("Short summary."),
                usage: Usage::default(),
                stop_reason: StopReason::EndTurn,
            })
        }
        fn stream(&self, _req: CompletionRequest) -> BoxStream {
            Box::pin(futures::stream::empty())
        }
    }

    /// A model that panics if the summarizer ever calls it — proves the
    /// below-threshold path never reaches the model.
    struct NeverCalledModel;
    #[async_trait::async_trait]
    impl Model for NeverCalledModel {
        fn name(&self) -> &'static str {
            "never-called-model"
        }
        async fn complete(
            &self,
            _req: CompletionRequest,
        ) -> Result<CompletionResponse, ModelError> {
            panic!("model must not be called when maintenance is below threshold");
        }
        fn stream(&self, _req: CompletionRequest) -> BoxStream {
            panic!("model must not be streamed when maintenance is below threshold");
        }
    }

    fn long_history() -> Vec<Message> {
        (0..10)
            .flat_map(|i| {
                [
                    Message::user(format!("request {i}: {}", "u".repeat(2_000))),
                    Message::assistant_text(format!("answer {i}: {}", "a".repeat(2_000))),
                ]
            })
            .collect()
    }

    #[test]
    fn over_threshold_requires_bounded_window_and_usage_above_trigger() {
        // Unbounded window never triggers, no matter the usage.
        assert!(!over_threshold(&ctx(
            HistoryMaintenanceTrigger::AutoAfterTurn,
            0,
            1_000_000,
            Arc::new(NeverCalledModel),
        )));
        // Bounded, but usage under the 90% trigger (90_000 for a 100k window).
        assert!(!over_threshold(&ctx(
            HistoryMaintenanceTrigger::AutoAfterTurn,
            100_000,
            80_000,
            Arc::new(NeverCalledModel),
        )));
        // Bounded and over the trigger.
        assert!(over_threshold(&ctx(
            HistoryMaintenanceTrigger::AutoAfterTurn,
            100_000,
            95_000,
            Arc::new(NeverCalledModel),
        )));
    }

    #[test]
    fn classify_covers_shrink_noop_grow_and_empty() {
        let one = vec![Message::user("hello there friend")];
        // Empty is refused, never wiped.
        assert!(matches!(
            classify(100, Vec::new()),
            HistoryMaintenanceOutcome::Failed(_)
        ));
        // Shrunk → Replace.
        let after = model::estimate::history_tokens(&one);
        assert!(matches!(
            classify(after + 100, one.clone()),
            HistoryMaintenanceOutcome::Replace(_)
        ));
        // Equal tokens → Unchanged (a genuine no-op).
        assert!(matches!(
            classify(after, one.clone()),
            HistoryMaintenanceOutcome::Unchanged
        ));
        // Grew → Failed (before < after).
        assert!(matches!(
            classify(after.saturating_sub(1), one),
            HistoryMaintenanceOutcome::Failed(_)
        ));
    }

    #[tokio::test]
    async fn auto_below_threshold_declines_without_calling_model() {
        // Huge window + tiny usage → below threshold → Unchanged, and the model
        // (which panics if called) is never reached.
        let out = CompactionMaintainer
            .maintain(
                &ctx(
                    HistoryMaintenanceTrigger::AutoAfterTurn,
                    1_000_000,
                    10,
                    Arc::new(NeverCalledModel),
                ),
                long_history(),
            )
            .await;
        assert!(matches!(out, HistoryMaintenanceOutcome::Unchanged));
    }

    #[tokio::test]
    async fn manual_compacts_long_history_via_replace() {
        // Manual bypasses the threshold; a long history summarized to a short
        // fixed string shrinks → Replace.
        let out = CompactionMaintainer
            .maintain(
                &ctx(
                    HistoryMaintenanceTrigger::Manual,
                    100_000,
                    0,
                    Arc::new(ShortSummaryModel),
                ),
                long_history(),
            )
            .await;
        assert!(
            matches!(out, HistoryMaintenanceOutcome::Replace(ref m) if !m.is_empty()),
            "a long history summarized to a short string must shrink and Replace"
        );
    }

    #[tokio::test]
    async fn auto_over_threshold_compacts_long_history() {
        let out = CompactionMaintainer
            .maintain(
                &ctx(
                    HistoryMaintenanceTrigger::AutoAfterTurn,
                    100_000,
                    95_000,
                    Arc::new(ShortSummaryModel),
                ),
                long_history(),
            )
            .await;
        assert!(matches!(out, HistoryMaintenanceOutcome::Replace(_)));
    }

    #[tokio::test]
    async fn manual_short_history_is_unchanged() {
        // Too short to summarize: the strategy returns it unchanged → equal
        // tokens → Unchanged (not an error), even on a manual trigger.
        let short = vec![
            Message::user("hi"),
            Message::assistant_text("hello"),
            Message::user("bye"),
        ];
        let out = CompactionMaintainer
            .maintain(
                &ctx(
                    HistoryMaintenanceTrigger::Manual,
                    100_000,
                    0,
                    Arc::new(NeverCalledModel),
                ),
                short,
            )
            .await;
        assert!(matches!(out, HistoryMaintenanceOutcome::Unchanged));
    }
}
