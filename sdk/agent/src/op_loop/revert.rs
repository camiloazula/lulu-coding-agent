//! `AgentOp::RevertChange`: a revert is a write of the session's, so it asks
//! the permission gate and is ordered against turns like any other write.

use super::recorder::EventOut;
use std::ops::ControlFlow;

use tokio::sync::mpsc;

use super::{
    approval::frontend_approval_channel,
    interruption::{Interrupted, Shutdown},
    ops::AgentOp,
    Agent,
};
use crate::RevertError;

impl Agent {
    /// Revert `path` in `session_id` through the bundle's gate, asking over
    /// the session's approval route. Multiplexed against `op_rx`, so the
    /// answer to the question (`ApprovalResponse`) reaches the route while
    /// the revert waits, and a `Cancel` stops waiting for it.
    pub(super) async fn run_revert(
        &mut self,
        session_id: &str,
        path: &str,
        call_id: &str,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        event_tx: &impl EventOut,
    ) -> Result<Result<(), RevertError>, Interrupted> {
        let approval = frontend_approval_channel(self, event_tx);
        // The future borrows the bundle handle, not `self`, so `self` is free
        // for the busy-op arm.
        let bundle = self.bundle.clone();
        let revert = std::pin::pin!(async move {
            bundle
                .revert_change(session_id, path, call_id, approval)
                .await
        });
        self.multiplex_busy(op_rx, revert, event_tx).await
    }

    /// `AgentOp::RevertChange`: `run_revert`, answering the op's `reply`.
    pub(super) async fn revert_op(
        &mut self,
        op: AgentOp,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        event_tx: &impl EventOut,
    ) -> ControlFlow<Shutdown> {
        // The op loop sends only a `RevertChange` here.
        let AgentOp::RevertChange {
            session_id,
            path,
            call_id,
            reply,
        } = op
        else {
            debug_assert!(false, "revert_op takes only a `RevertChange` op");
            return ControlFlow::Continue(());
        };
        match self
            .run_revert(&session_id, &path, &call_id, op_rx, event_tx)
            .await
        {
            Ok(result) => {
                let _ = reply.send(result);
            }
            Err(Interrupted::Cancelled) => {
                let _ = reply.send(Err(RevertError::Denied("cancelled".into())));
            }
            Err(Interrupted::Shutdown) => return ControlFlow::Break(Shutdown),
        }
        ControlFlow::Continue(())
    }
}
