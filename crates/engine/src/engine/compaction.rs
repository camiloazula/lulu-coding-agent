use capabilities_core::{HistoryMaintenanceOutcome, HistoryMaintenanceTrigger};
use tokio::sync::mpsc;

use crate::{events::EngineEvent, ops::EngineOp};

use super::{
    support::{BusyResult, CompactOutcome},
    Engine,
};

impl Engine {
    /// Run one history-maintenance pass for `trigger`.
    ///
    /// The engine only triggers and relays here. The bundle prepares the pass
    /// ([`agent::AgentBundle::history_maintenance`]: the sole maintainer and a
    /// context naming `session_id` and the store that holds it), and the
    /// engine drives it multiplexed against `op_rx` so `Cancel` / `Shutdown` /
    /// `ContextReport` stay live during a multi-second summary. The maintainer
    /// reads the transcript from the store, decides, and saves any rewrite
    /// back; the engine never holds a copy. On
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
        // No compaction capability or no session memory: a structural fact
        // (there is no maintainer to ask or no store to compact), not a policy
        // decision. The threshold decision belongs to the maintainer, which
        // returns `Unchanged` when a pass isn't warranted.
        let pass = match self.bundle.history_maintenance(session_id, trigger).await {
            Ok(pass) => pass,
            Err(HistoryMaintenanceOutcome::Failed(reason)) => {
                return CompactOutcome::Failed { reason }
            }
            Err(_) => return CompactOutcome::Unavailable,
        };
        // The future borrows the owned `pass`, not `self`, so `self` is free
        // for the busy-op arm.
        let maintain_fut = std::pin::pin!(pass.run());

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
