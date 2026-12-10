use super::record::EventOut;
use std::sync::PoisonError;

use tokio::sync::mpsc;

use super::{events::AgentEvent, ops::AgentOp};

use super::{
    support::{BusyDisposition, BusyResult},
    Agent,
};

impl Agent {
    /// Route an `ApprovalResponse` to whichever in-flight approval is
    /// waiting on this id. If the slot is gone, the response is stale and is
    /// ignored.
    pub(super) fn route_approval(&self, approval_id: u64, answer: super::ApprovalAnswer) {
        if let Some(sender) = self
            .approval_pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&approval_id)
        {
            let _ = sender.send(answer);
        }
    }

    /// Apply an `AgentOp::SetSessionSetting`, idle or mid-turn alike: write
    /// the value into the session's state, confirm it with
    /// `SessionSettingChanged`, and reply with the canonical value or the
    /// reason it was rejected.
    pub(super) async fn set_session_setting(
        &self,
        session_id: &str,
        name: &str,
        value: &str,
        reply: tokio::sync::oneshot::Sender<Result<String, String>>,
        event_tx: &impl EventOut,
    ) {
        // What it ran at before, for a reader of the change.
        let was = self.bundle.session_setting(session_id, name);
        let result = self
            .bundle
            .set_session_setting(session_id, name, value)
            .map(str::to_string);
        if let Ok(value) = &result {
            let _ = event_tx
                .send(AgentEvent::SessionSettingChanged {
                    session_id: session_id.to_string(),
                    name: name.to_string(),
                    value: value.clone(),
                    was: was.map(str::to_string),
                })
                .await;
        }
        let _ = reply.send(result);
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
    pub(super) async fn emit_context_usage(&self, session_id: &str, event_tx: &impl EventOut) {
        let breakdown = self.bundle.context_breakdown(session_id).await;
        Self::send_context_usage(&breakdown, event_tx).await;
    }

    pub(super) async fn send_context_usage(
        breakdown: &crate::ContextBreakdown,
        event_tx: &impl EventOut,
    ) {
        let _ = event_tx
            .send(AgentEvent::ContextUsage {
                used_tokens: breakdown.used_tokens,
                window_tokens: breakdown.window_tokens,
                split: breakdown.split(),
            })
            .await;
    }

    /// Publish the agent-authoritative slash catalog after a bundle rebuild.
    /// This includes runtime-generated commands (currently one per discovered
    /// skill), so a frontend never has to rediscover capabilities on its own.
    pub(super) async fn emit_slash_commands(&self, session_id: &str, event_tx: &impl EventOut) {
        let _ = event_tx
            .send(AgentEvent::SlashCommandsUpdated {
                commands: self.slash_command_list(session_id),
            })
            .await;
    }

    /// Handle an op that arrived while background work (a turn or a
    /// compaction) is in flight. One shared implementation so the two busy
    /// loops can't drift apart: reply-bearing mutations retain their channel
    /// and are deferred to the next idle boundary, `NewSession` becomes a
    /// reset barrier, and read-only / cheap ops are served inline. Interrupting
    /// ops are returned to the caller, which owns the in-flight work.
    pub(super) async fn handle_busy_op(
        &mut self,
        op: AgentOp,
        event_tx: &impl EventOut,
    ) -> BusyDisposition {
        match op {
            AgentOp::Cancel => return BusyDisposition::CancelWork,
            AgentOp::CancelDenied => {
                // The stop that follows a person's deny: the turn ends, its
                // jobs stay. Said here and taken by the very abort this op
                // returns, so no later stop can read it.
                self.denied_stop = true;
                return BusyDisposition::CancelWork;
            }
            AgentOp::Shutdown => return BusyDisposition::Shutdown,
            AgentOp::ApprovalResponse {
                approval_id,
                answer,
            } => {
                // The in-flight work may be blocked awaiting exactly this
                // answer — route it through.
                self.route_approval(approval_id, answer);
            }
            AgentOp::SetSessionSetting {
                session_id,
                name,
                value,
                reply,
            } => {
                // Never deferred: switching a runaway turn out of `bypass`
                // must reach its very next tool call, and the turn shares
                // the session state this writes.
                self.set_session_setting(&session_id, &name, &value, reply, event_tx)
                    .await;
            }
            AgentOp::ContextReport { session_id, reply } => {
                // Read-only against session memory: a turn saves its pair
                // only after it settles, and the store replaces a transcript
                // atomically, so a compaction in flight is seen either before
                // or after its rewrite. Answering inline keeps `/context`
                // responsive instead of dropping the reply (M1).
                let _ = reply.send(self.bundle.context_breakdown(&session_id).await);
            }
            AgentOp::StatusSnapshot { session_id, reply } => {
                // Read-only against the immutable live bundle, just like the
                // command catalog. Keep `/status` responsive mid-turn without
                // making the frontend rediscover capabilities.
                let _ = reply.send(self.bundle.status_report(&session_id).await);
            }
            op @ (AgentOp::SetModel { .. } | AgentOp::ReloadConfig { .. }) => {
                // Settings can be selected deliberately while a turn is still
                // running. Preserve the reply-bearing op and run it at the
                // next idle boundary; rejecting it would lose a user choice.
                self.deferred.push_back(op);
            }
            op @ (AgentOp::LoadSession { .. }
            | AgentOp::ResetSession { .. }
            | AgentOp::ReserveSessionId { .. }
            | AgentOp::Compact { .. }
            | AgentOp::RevertChange { .. }
            | AgentOp::RunShell { .. }
            | AgentOp::Slash { .. }) => {
                // These operations mutate conversation/capability state and
                // carry their own reply. Keep FIFO order and retain the sender
                // until the agent is idle, rather than returning a transient
                // busy error for a command the user already submitted.
                self.deferred.push_back(op);
            }
            AgentOp::WorkingSet { session_id, reply } => {
                // Read-only: it reads the files and the record, writes none.
                let _ = reply.send(self.bundle.working_set_changes(&session_id).await);
            }
            AgentOp::FileSides {
                session_id,
                path,
                reply,
            } => {
                let _ = reply.send(self.bundle.file_sides(&session_id, &path).await);
            }
            AgentOp::WatchChanges { session_id } => {
                // Reads nothing and writes nothing: it only starts a task.
                self.watch_changes(&session_id, event_tx).await;
            }
            AgentOp::OneShot { session_id } => {
                // A flag of the session's, set at once.
                self.bundle.mark_one_shot(&session_id);
            }
            AgentOp::SlashCommands { session_id, reply } => {
                // Read-only: capabilities are fixed for the in-flight work, so
                // the list is safe to answer inline (like ContextReport).
                let _ = reply.send(self.slash_command_list(&session_id));
            }
            AgentOp::NewSession => {
                // A session reset is a destructive boundary, not ordinary
                // FIFO work. Cancel the active turn/maintenance, discard
                // conversation-scoped work already deferred behind it, and
                // make reset the very next idle op. Process settings rebuilds
                // remain authoritative across a reset.
                self.deferred.retain(|pending| {
                    !matches!(
                        pending,
                        AgentOp::Chat { .. }
                            | AgentOp::Retry { .. }
                            | AgentOp::LoadSession { .. }
                            | AgentOp::Compact { .. }
                            | AgentOp::Slash { .. }
                            | AgentOp::NewSession
                    )
                });
                self.deferred.push_front(AgentOp::NewSession);
                return BusyDisposition::CancelWork;
            }
            op @ AgentOp::RefreshConfig { .. } => {
                // A capability toggle during a turn: defer the rebuild to the
                // next idle boundary so the in-flight run keeps its full tool
                // set and the change applies to the upcoming turn. This is the
                // fire-and-forget sibling of the reply-bearing deferred reload
                // above.
                self.deferred.push_back(op);
            }
            op @ AgentOp::ModelMetadataReady { .. } => {
                // Recompute against settled history at the next idle boundary.
                // Generation checking in the outer loop discards stale probes.
                self.deferred.push_back(op);
            }
            // A concurrent frontend can submit another user turn while work is
            // still busy. Defer it to the next idle boundary instead of
            // dropping it: dropping silently loses the TUI message and wedges
            // an ACP prompt waiting for events from a turn that never started.
            op @ (AgentOp::Chat { .. } | AgentOp::Retry { .. }) => {
                self.deferred.push_back(op);
            }
        }
        BusyDisposition::Handled
    }

    /// Drive an in-flight `fut` while keeping the agent's control ops live,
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
        op_rx: &mut mpsc::Receiver<AgentOp>,
        mut fut: F,
        event_tx: &impl EventOut,
    ) -> BusyResult<F::Output> {
        loop {
            tokio::select! {
                biased;
                Some(mid_op) = op_rx.recv() => {
                    match self.handle_busy_op(mid_op, event_tx).await {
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
