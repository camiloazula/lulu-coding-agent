use std::sync::Arc;

use capabilities_core::{
    HistoryMaintainer, HistoryMaintenanceContext, HistoryMaintenanceOutcome,
    HistoryMaintenanceTrigger,
};
use tokio::sync::mpsc;
use tracing::warn;

use crate::{events::EngineEvent, ops::EngineOp};

use super::{
    support::{BusyResult, CompactOutcome},
    Engine,
};

impl Engine {
    /// The history-maintenance strategy contributed by the loaded capability,
    /// or `None` if no compaction capability is active. Bundle construction
    /// rejects multiple contributors and snapshots the selected handle, so this
    /// lookup remains unambiguous even if a capability's live state changes.
    fn history_maintainer(&self) -> Option<Arc<dyn HistoryMaintainer>> {
        self.bundle.history_maintainer()
    }

    /// Run one history-maintenance pass for `trigger`.
    ///
    /// The engine is a pure orchestrator + transaction boundary here: it finds
    /// the contributed [`HistoryMaintainer`], hands it a read-only snapshot plus
    /// a [`HistoryMaintenanceContext`], and drives it multiplexed against
    /// `op_rx` so `Cancel` / `Shutdown` / `ContextReport` stay live during a
    /// multi-second summary. EVERY policy decision — whether an auto trigger is
    /// over threshold, whether the rewritten history is acceptable, the wording
    /// of a failure, and no-op behavior — lives in the maintainer. On
    /// [`HistoryMaintenanceOutcome::Replace`] the engine refuses an empty result
    /// (a transaction-boundary integrity guard, not shrink policy), then
    /// atomically replaces `self.messages`, emits [`EngineEvent::Compacted`],
    /// refreshes the gauge, and persists the session.
    ///
    /// `self.messages` is cloned (not moved) so a cancel/shutdown, a declined
    /// pass, or a failure leaves durable history exactly as it was — nothing is
    /// mutated until a `Replace` lands. Shared by the manual `/compact` op
    /// ([`HistoryMaintenanceTrigger::Manual`]) and the after-turn auto trigger
    /// ([`HistoryMaintenanceTrigger::AutoAfterTurn`]).
    pub(super) async fn run_history_maintenance(
        &mut self,
        trigger: HistoryMaintenanceTrigger,
        op_rx: &mut mpsc::Receiver<EngineOp>,
        event_tx: &mpsc::Sender<EngineEvent>,
    ) -> CompactOutcome {
        // No compaction capability loaded → nothing can maintain history. This
        // is a structural fact (there is no maintainer to ask), not a policy
        // decision.
        let Some(maintainer) = self.history_maintainer() else {
            return CompactOutcome::Unavailable;
        };

        // The threshold decision now belongs to the maintainer, so the engine
        // builds the context + snapshot unconditionally and lets the maintainer
        // return `Unchanged` when a pass isn't warranted. That is deliberate:
        // the old `should_auto_compact` gate is gone precisely because it *was*
        // policy. The cost is one request-shaped `breakdown()` plus a history
        // clone per pass even when the maintainer declines — bounded by, and
        // dwarfed by, the per-turn history work already on this idle boundary
        // (the gauge's own `breakdown()` and the full `save_session`), so it is
        // an accepted trade for keeping compaction policy in one place.
        let before = self.messages.len();
        let ctx = HistoryMaintenanceContext {
            trigger,
            session_id: Arc::from(self.session_id.as_deref().unwrap_or("")),
            model: self.bundle.agent.model().clone(),
            context_window: self.context_window(),
            // The same request-shaped estimate the `/context` gauge shows; the
            // maintainer measures its auto-threshold against this.
            used_tokens: self.breakdown().await.used_tokens,
        };

        // Clone (not `mem::take`) so `self.messages` stays intact for a
        // read-only ContextReport and for a clean cancel/shutdown. The future
        // borrows these owned locals (`ctx`, `maintainer`, `snapshot`), not
        // `self`, so `self` is free for the busy-op arm.
        let snapshot = self.messages.clone();
        let maintain_fut = maintainer.maintain(&ctx, snapshot);

        const BUSY: &str = "engine busy: finish or cancel the current compaction first";
        let outcome = match self.multiplex_busy(op_rx, maintain_fut, BUSY).await {
            BusyResult::Completed(outcome) => outcome,
            BusyResult::Cancelled => return CompactOutcome::Cancelled,
            BusyResult::Shutdown => return CompactOutcome::Shutdown,
        };

        match outcome {
            HistoryMaintenanceOutcome::Unchanged => CompactOutcome::Unchanged,
            HistoryMaintenanceOutcome::Unavailable => CompactOutcome::Unavailable,
            HistoryMaintenanceOutcome::Failed(reason) => CompactOutcome::Failed { reason },
            HistoryMaintenanceOutcome::Replace(new_messages) => {
                // Transaction-boundary integrity guard — NOT shrink policy (the
                // maintainer owns that). Never commit/persist a wiped
                // conversation, even if a maintainer is buggy.
                if new_messages.is_empty() {
                    return CompactOutcome::Failed {
                        reason: "history maintenance returned an empty conversation; \
                                 history left unchanged"
                            .to_string(),
                    };
                }
                self.messages = new_messages;
                let after = self.messages.len();
                let _ = event_tx
                    .send(EngineEvent::Compacted { before, after })
                    .await;
                self.emit_context_usage(event_tx).await;
                self.persist_maintained_session().await;
                CompactOutcome::Applied { before, after }
            }
        }
    }

    /// Persist the durable session right after a committed history-maintenance
    /// pass, so a restart cannot resurrect the pre-compaction transcript. Shared
    /// by manual `/compact` and the after-turn auto trigger. Best-effort: a save
    /// failure is logged, not surfaced (the in-memory history is already
    /// updated and the next settled turn will persist again).
    async fn persist_maintained_session(&mut self) {
        let Some(session_id) = self.session_id.clone() else {
            return;
        };
        let cwd = self
            .bundle
            .workspace_dirs()
            .iter()
            .next()
            .cloned()
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let model = self.bundle.model_label();
        let cwd = cwd.to_string_lossy().to_string();
        match self.save_current_session(&model, &cwd).await {
            Ok(saved_id) => {
                self.session_id = Some(saved_id);
                self.session_reservation = None;
            }
            Err(error) => {
                warn!(session.id = %session_id, %error, "failed to persist compacted session");
            }
        }
    }
}
