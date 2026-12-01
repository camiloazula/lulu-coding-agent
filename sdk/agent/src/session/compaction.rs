use super::record::EventOut;
use capabilities_core::{HistoryMaintenanceOutcome, HistoryMaintenanceTrigger};
use tokio::sync::mpsc;

use super::{events::AgentEvent, ops::AgentOp};

use super::{
    support::{BusyResult, CompactOutcome},
    Agent,
};

impl Agent {
    /// Run one history-maintenance pass for `trigger`.
    ///
    /// The agent only triggers and relays here. The bundle prepares the pass
    /// ([`crate::AgentBundle::history_maintenance`]: the sole maintainer and a
    /// context naming `session_id` and the store that holds it), and the
    /// agent drives it multiplexed against `op_rx` so `Cancel` / `Shutdown` /
    /// `ContextReport` stay live during a multi-second summary. The maintainer
    /// reads the transcript from the store, decides, and saves any rewrite
    /// back; the agent never holds a copy. On
    /// [`HistoryMaintenanceOutcome::Replaced`] the agent emits
    /// [`AgentEvent::Compacted`] and refreshes the gauge.
    ///
    /// [`CompactOutcome::Cancelled`] means the agent stopped waiting. The
    /// store replaces a transcript atomically, so it holds either the old
    /// conversation or the whole rewrite, and the next turn or gauge refresh
    /// reads whichever landed. Shared by the manual `/compact` op
    /// ([`HistoryMaintenanceTrigger::Manual`]) and the after-turn auto trigger
    /// ([`HistoryMaintenanceTrigger::AutoAfterTurn`]).
    pub(super) async fn run_history_maintenance(
        &mut self,
        session_id: &str,
        trigger: HistoryMaintenanceTrigger,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        event_tx: &impl EventOut,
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

        let outcome = match self.multiplex_busy(op_rx, maintain_fut, event_tx).await {
            BusyResult::Completed(outcome) => outcome,
            BusyResult::Cancelled => return CompactOutcome::Cancelled,
            BusyResult::Shutdown => return CompactOutcome::Shutdown,
        };

        match outcome {
            HistoryMaintenanceOutcome::Unchanged => CompactOutcome::Unchanged,
            HistoryMaintenanceOutcome::Unavailable => CompactOutcome::Unavailable,
            HistoryMaintenanceOutcome::Failed(reason) => CompactOutcome::Failed { reason },
            HistoryMaintenanceOutcome::Replaced {
                before,
                after,
                summary,
            } => {
                let _ = event_tx
                    .send(AgentEvent::Compacted {
                        before,
                        after,
                        in_turn: false,
                        summary,
                    })
                    .await;
                self.emit_context_usage(session_id, event_tx).await;
                CompactOutcome::Applied { before, after }
            }
        }
    }
}
