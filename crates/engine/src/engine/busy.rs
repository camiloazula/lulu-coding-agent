use std::sync::PoisonError;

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
    pub(super) async fn emit_context_usage(&self, event_tx: &mpsc::Sender<EngineEvent>) {
        let breakdown = self.breakdown().await;
        let _ = event_tx
            .send(EngineEvent::ContextUsage {
                used_tokens: breakdown.used_tokens,
                window_tokens: breakdown.window_tokens,
            })
            .await;
    }

    /// Handle an op that arrived while background work (a turn or a
    /// compaction) is in flight. One shared implementation so the two busy
    /// loops can't drift apart: ops with a reply channel that can't run now
    /// are answered with `busy` rather than dropped (H2), `NewSession` is
    /// deferred to the next idle boundary (M1), read-only / cheap ops are
    /// served inline. `Cancel` and `Shutdown` are returned to the caller,
    /// which owns the in-flight work.
    pub(super) async fn handle_busy_op(&mut self, op: EngineOp, busy: &str) -> BusyDisposition {
        match op {
            EngineOp::Cancel => return BusyDisposition::CancelWork,
            EngineOp::Shutdown => return BusyDisposition::Shutdown,
            EngineOp::ApprovalResponse { approval_id, allow } => {
                // The in-flight work may be blocked awaiting exactly this
                // answer — route it through.
                self.route_approval(approval_id, allow);
            }
            EngineOp::ContextReport { reply } => {
                // Read-only against the live history: a turn works on a
                // clone and a compaction snapshots, so `self.messages` is
                // unchanged until the work lands. Answering inline keeps
                // `/context` responsive instead of dropping the reply (M1).
                let _ = reply.send(self.breakdown().await);
            }
            EngineOp::SetModel { reply, .. } | EngineOp::ReloadConfig { reply, .. } => {
                let _ = reply.send(Err(busy.into()));
            }
            EngineOp::LoadSession { reply, .. } => {
                let _ = reply.send(Err(busy.into()));
            }
            EngineOp::Compact { reply } => {
                let _ = reply.send(Err(busy.into()));
            }
            EngineOp::NewSession => {
                // `/clear` while busy: defer instead of dropping. The outer
                // loop applies it through the normal handler at the next
                // safe boundary (M1).
                self.deferred.push_back(EngineOp::NewSession);
            }
            op @ EngineOp::RefreshConfig { .. } => {
                // A capability toggle during a turn: defer the rebuild to the
                // next idle boundary so the in-flight run keeps its full tool
                // set and the change applies to the upcoming turn. (Unlike
                // ReloadConfig, which is reply-bearing and refused while busy,
                // this is fire-and-forget so deferral can't hang an awaiter.)
                self.deferred.push_back(op);
            }
            // Chat / Orchestrate are queued CLI-side (`pending_user_msgs`);
            // a stray one here is safe to ignore.
            EngineOp::Chat { .. } => {}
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
    /// handshake from wedging under event backpressure (H1). Ops that carry a
    /// reply channel but can't run now are answered with `busy_msg` rather than
    /// dropped, which would hang the CLI's awaiter (H2). Keeping this in exactly
    /// one place is what stops the turn and compaction loops drifting apart.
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
