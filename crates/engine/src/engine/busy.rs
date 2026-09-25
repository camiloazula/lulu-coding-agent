use std::sync::PoisonError;

use model::Message;
use tokio::sync::mpsc;

use crate::{events::EngineEvent, ops::EngineOp};

use super::{
    support::{BusyDisposition, BusyResult},
    Engine,
};

impl Engine {
    /// Route an `ApprovalResponse` to whichever in-flight approval is
    /// waiting on this id. If the slot is gone, the response is stale and is
    /// ignored.
    pub(super) fn route_approval(&self, approval_id: u64, allow: bool) {
        if let Some(sender) = self
            .approval_pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&approval_id)
        {
            let _ = sender.send(allow);
        }
    }

    /// Drop every unanswered approval at a turn boundary. The waiting provider
    /// sees the closed oneshot as a denial, and any late `ApprovalResponse` for
    /// the old id has no route.
    pub(super) fn drain_pending_approvals(&self) {
        self.approval_pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Emit a fresh `ContextUsage` event. Sized against the same
    /// next-turn request shape as the `/context` report so the gauge and
    /// the report always agree.
    pub(super) async fn emit_context_usage(
        &self,
        session_id: &str,
        event_tx: &mpsc::Sender<EngineEvent>,
    ) {
        let breakdown = self.breakdown(session_id).await;
        Self::send_context_usage(&breakdown, event_tx).await;
    }

    /// [`Self::emit_context_usage`] over a conversation the caller already
    /// holds, so the record step does not re-read the store it just wrote.
    pub(super) async fn emit_context_usage_for(
        &self,
        session_id: &str,
        history: &[Message],
        event_tx: &mpsc::Sender<EngineEvent>,
    ) {
        let breakdown = self.breakdown_for(session_id, history).await;
        Self::send_context_usage(&breakdown, event_tx).await;
    }

    async fn send_context_usage(
        breakdown: &crate::context_report::ContextBreakdown,
        event_tx: &mpsc::Sender<EngineEvent>,
    ) {
        let _ = event_tx
            .send(EngineEvent::ContextUsage {
                used_tokens: breakdown.used_tokens,
                window_tokens: breakdown.window_tokens,
            })
            .await;
    }

    /// Publish the engine-authoritative slash catalog after a bundle rebuild.
    /// This includes runtime-generated commands (currently one per discovered
    /// skill), so a frontend never has to rediscover capabilities on its own.
    pub(super) async fn emit_slash_commands(&self, event_tx: &mpsc::Sender<EngineEvent>) {
        let _ = event_tx
            .send(EngineEvent::SlashCommandsUpdated {
                commands: self.slash_command_list(),
            })
            .await;
    }

    /// Handle an op that arrived while background work (a turn or a
    /// compaction) is in flight. One shared implementation so the two busy
    /// loops can't drift apart: reply-bearing mutations retain their channel
    /// and are deferred to the next idle boundary, `NewSession` becomes a
    /// reset barrier, and read-only / cheap ops are served inline. Interrupting
    /// ops are returned to the caller, which owns the in-flight work.
    pub(super) async fn handle_busy_op(&mut self, op: EngineOp, _busy: &str) -> BusyDisposition {
        match op {
            EngineOp::Cancel => return BusyDisposition::CancelWork,
            EngineOp::Shutdown => return BusyDisposition::Shutdown,
            EngineOp::ApprovalResponse { approval_id, allow } => {
                // The in-flight work may be blocked awaiting exactly this
                // answer — route it through.
                self.route_approval(approval_id, allow);
            }
            EngineOp::ContextReport { session_id, reply } => {
                // Read-only against session memory: a turn saves its pair
                // only after it settles, and the store replaces a transcript
                // atomically, so a compaction in flight is seen either before
                // or after its rewrite. Answering inline keeps `/context`
                // responsive instead of dropping the reply (M1).
                let _ = reply.send(self.breakdown(&session_id).await);
            }
            EngineOp::StatusSnapshot { reply } => {
                // Read-only against the immutable live bundle, just like the
                // command catalog. Keep `/status` responsive mid-turn without
                // making the frontend rediscover capabilities.
                let _ = reply.send(self.status_snapshot().await);
            }
            op @ (EngineOp::SetModel { .. } | EngineOp::ReloadConfig { .. }) => {
                // Settings can be selected deliberately while a turn is still
                // running. Preserve the reply-bearing op and run it at the
                // next idle boundary; rejecting it would lose a user choice.
                self.deferred.push_back(op);
            }
            op @ (EngineOp::LoadSession { .. }
            | EngineOp::ReserveSessionId { .. }
            | EngineOp::Compact { .. }
            | EngineOp::Slash { .. }) => {
                // These operations mutate conversation/capability state and
                // carry their own reply. Keep FIFO order and retain the sender
                // until the engine is idle, rather than returning a transient
                // busy error for a command the user already submitted.
                self.deferred.push_back(op);
            }
            EngineOp::SlashCommands { reply } => {
                // Read-only: capabilities are fixed for the in-flight work, so
                // the list is safe to answer inline (like ContextReport).
                let _ = reply.send(self.slash_command_list());
            }
            EngineOp::NewSession => {
                // A session reset is a destructive boundary, not ordinary
                // FIFO work. Cancel the active turn/maintenance, discard
                // conversation-scoped work already deferred behind it, and
                // make reset the very next idle op. Process settings rebuilds
                // remain authoritative across a reset.
                self.deferred.retain(|pending| {
                    !matches!(
                        pending,
                        EngineOp::Chat { .. }
                            | EngineOp::LoadSession { .. }
                            | EngineOp::Compact { .. }
                            | EngineOp::Slash { .. }
                            | EngineOp::NewSession
                    )
                });
                self.deferred.push_front(EngineOp::NewSession);
                return BusyDisposition::CancelWork;
            }
            op @ EngineOp::RefreshConfig { .. } => {
                // A capability toggle during a turn: defer the rebuild to the
                // next idle boundary so the in-flight run keeps its full tool
                // set and the change applies to the upcoming turn. This is the
                // fire-and-forget sibling of the reply-bearing deferred reload
                // above.
                self.deferred.push_back(op);
            }
            op @ EngineOp::ModelMetadataReady { .. } => {
                // Recompute against settled history at the next idle boundary.
                // Generation checking in the outer loop discards stale probes.
                self.deferred.push_back(op);
            }
            // A concurrent frontend can submit another user turn while work is
            // still busy. Defer it to the next idle boundary instead of
            // dropping it: dropping silently loses the TUI message and wedges
            // an ACP prompt waiting for events from a turn that never started.
            op @ EngineOp::Chat { .. } => {
                self.deferred.push_back(op);
            }
        }
        BusyDisposition::Handled
    }

    /// Drive an in-flight `fut` while keeping the engine's control ops live,
    /// returning when the future completes OR a `Cancel` / `Shutdown` arrives.
    ///
    /// This owns the one biased-`select!` ordering both busy loops share: ops
    /// are polled FIRST (`biased`, op arm ahead of the completion arm) so an
    /// `ApprovalResponse` the in-flight work is blocked awaiting is always
    /// routed through before the future is re-polled — the work can't finish
    /// until we answer, so prioritising the op side keeps the approval
    /// handshake from wedging under event backpressure (H1). Reply-bearing
    /// mutations retain their sender in the deferred FIFO rather than being
    /// dropped or spuriously rejected. Keeping this in exactly one place is
    /// what stops the turn and compaction loops drifting apart.
    ///
    /// The future is passed by value (e.g. `&mut handle` for a `JoinHandle`, so
    /// the caller retains ownership to `.abort()` it on `Cancelled` / `Shutdown`).
    pub(super) async fn multiplex_busy<F: std::future::Future + Unpin>(
        &mut self,
        op_rx: &mut mpsc::Receiver<EngineOp>,
        mut fut: F,
        busy_msg: &str,
    ) -> BusyResult<F::Output> {
        loop {
            tokio::select! {
                biased;
                Some(mid_op) = op_rx.recv() => {
                    match self.handle_busy_op(mid_op, busy_msg).await {
                        BusyDisposition::Handled => {}
                        BusyDisposition::CancelWork => return BusyResult::Cancelled,
                        BusyDisposition::Shutdown => return BusyResult::Shutdown,
                    }
                }
                out = &mut fut => return BusyResult::Completed(out),
            }
        }
    }
}
