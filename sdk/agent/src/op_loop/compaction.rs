use super::recorder::EventOut;
use capabilities_core::{HistoryMaintenanceOutcome, HistoryMaintenanceTrigger};
use std::ops::ControlFlow;

use tokio::sync::mpsc;

use super::{events::AgentEvent, ops::AgentOp};

use super::{
    interruption::{CompactionEnd, Interrupted, Shutdown},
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
    /// [`Interrupted::Cancelled`] means the agent stopped waiting. The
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
    ) -> Result<CompactionEnd, Interrupted> {
        // No compaction capability or no session memory: a structural fact
        // (there is no maintainer to ask or no store to compact), not a policy
        // decision. The threshold decision belongs to the maintainer, which
        // returns `Unchanged` when a pass isn't warranted.
        let pass = match self.bundle.history_maintenance(session_id, trigger).await {
            Ok(pass) => pass,
            Err(HistoryMaintenanceOutcome::Failed(reason)) => {
                return Ok(CompactionEnd::Failed { reason })
            }
            Err(_) => return Ok(CompactionEnd::Unavailable),
        };
        // The future borrows the owned `pass`, not `self`, so `self` is free
        // for the busy-op arm.
        let maintain_fut = std::pin::pin!(pass.run());

        let outcome = self.multiplex_busy(op_rx, maintain_fut, event_tx).await?;

        Ok(match outcome {
            HistoryMaintenanceOutcome::Unchanged => CompactionEnd::Unchanged,
            HistoryMaintenanceOutcome::Unavailable => CompactionEnd::Unavailable,
            HistoryMaintenanceOutcome::Failed(reason) => CompactionEnd::Failed { reason },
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
                CompactionEnd::Applied { before, after }
            }
        })
    }

    /// `AgentOp::Compact`: a manual `/compact` of `session_id`, answering
    /// `reply` with the transcript's size before and after.
    pub(super) async fn compact_op(
        &mut self,
        op: AgentOp,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        event_tx: &impl EventOut,
    ) -> ControlFlow<Shutdown> {
        // The op loop sends only a `Compact` here.
        let AgentOp::Compact { session_id, reply } = op else {
            debug_assert!(false, "compact_op takes only a `Compact` op");
            return ControlFlow::Continue(());
        };
        match self
            .run_history_maintenance(
                &session_id,
                HistoryMaintenanceTrigger::Manual,
                op_rx,
                event_tx,
            )
            .await
        {
            Ok(CompactionEnd::Applied { before, after }) => {
                let _ = reply.send(Ok((before, after)));
            }
            Ok(CompactionEnd::Unchanged) => {
                // Nothing to compact — the conversation is already
                // compact. Report the unchanged size rather than an
                // error (the maintainer declined; that's not a
                // failure).
                let n = self.bundle.saved_message_count(&session_id).await;
                let _ = reply.send(Ok((n, n)));
            }
            Err(Interrupted::Cancelled) => {
                let _ = reply.send(Err("compaction cancelled".into()));
            }
            Ok(CompactionEnd::Unavailable) => {
                let _ = reply.send(Err(
                    "compaction is unavailable: no compaction capability is loaded".into(),
                ));
            }
            Ok(CompactionEnd::Failed { reason }) => {
                let _ = reply.send(Err(reason));
            }
            Err(Interrupted::Shutdown) => return ControlFlow::Break(Shutdown),
        }
        ControlFlow::Continue(())
    }
}
