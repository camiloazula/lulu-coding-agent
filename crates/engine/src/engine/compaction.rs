use std::sync::Arc;

use capabilities_core::{
    HistoryMaintenanceContext, HistoryMaintenanceOutcome, HistoryMaintenanceTrigger,
};
use tokio::sync::mpsc;

use crate::{events::EngineEvent, ops::EngineOp};

use super::{
    support::{BusyResult, CompactOutcome},
    Engine,
};

impl Engine {
    /// Run one history-maintenance pass for `trigger`.
    ///
    /// The engine only triggers and relays here. It finds the contributed
    /// [`capabilities_core::HistoryMaintainer`], hands it a
    /// [`HistoryMaintenanceContext`] naming `session_id` and the session-memory
    /// store that holds it, and drives the pass multiplexed against `op_rx` so
    /// `Cancel` / `Shutdown` / `ContextReport` stay live during a multi-second
    /// summary. The maintainer reads the transcript from the store, decides,
    /// and saves any rewrite back; the engine never holds a copy. On
    /// [`HistoryMaintenanceOutcome::Replaced`] the engine emits
    /// [`EngineEvent::Compacted`] and refreshes the gauge.
    ///
    /// [`CompactOutcome::Cancelled`] means the engine stopped waiting. The
    /// store replaces a transcript atomically, so it holds either the old
    /// conversation or the whole rewrite, and the next turn or gauge refresh
    /// reads whichever landed. Shared by the manual `/compact` op
    /// ([`HistoryMaintenanceTrigger::Manual`]) and the after-turn auto trigger
    /// ([`HistoryMaintenanceTrigger::AutoAfterTurn`]).
    pub(super) async fn run_history_maintenance(
        &mut self,
        session_id: &str,
        trigger: HistoryMaintenanceTrigger,
        op_rx: &mut mpsc::Receiver<EngineOp>,
        event_tx: &mpsc::Sender<EngineEvent>,
    ) -> CompactOutcome {
        // No compaction capability loaded → nothing can maintain history. This
        // is a structural fact (there is no maintainer to ask), not a policy
        // decision. Bundle construction rejects multiple contributors.
        let Some(maintainer) = self.bundle.history_maintainer() else {
            return CompactOutcome::Unavailable;
        };
        // The conversation lives only in session memory; without it there is
        // no store to compact.
        let memory = match self.session_memory() {
            Ok(memory) => memory,
            Err(reason) => return CompactOutcome::Failed { reason },
        };

        // The threshold decision belongs to the maintainer, so the engine
        // builds the context unconditionally and lets the maintainer return
        // `Unchanged` when a pass isn't warranted.
        let cwd = self
            .bundle
            .workspace_dirs()
            .first()
            .cloned()
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let ctx = HistoryMaintenanceContext {
            trigger,
            session_id: Arc::from(session_id),
            memory,
            model_label: Arc::from(self.bundle.model_label()),
            cwd: Arc::from(cwd.to_string_lossy().as_ref()),
            model: self.bundle.agent.model().clone(),
            context_window: self.context_window(),
            // The same request-shaped estimate the `/context` gauge shows; the
            // maintainer measures its auto-threshold against this.
            used_tokens: self.breakdown(session_id).await.used_tokens,
        };

        // The future borrows the owned locals (`ctx`, `maintainer`), not
        // `self`, so `self` is free for the busy-op arm.
        let maintain_fut = maintainer.maintain(&ctx);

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
            HistoryMaintenanceOutcome::Replaced { before, after } => {
                let _ = event_tx
                    .send(EngineEvent::Compacted { before, after })
                    .await;
                self.emit_context_usage(session_id, event_tx).await;
                CompactOutcome::Applied { before, after }
            }
        }
    }
}
