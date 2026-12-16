//! `AgentOp::RunShell`: a frontend's shell run is gated as a `bash` call and
//! is ordered against turns like any other write.

use super::recorder::EventOut;
use std::ops::ControlFlow;

use tokio::sync::mpsc;

use super::{
    approval::frontend_approval_channel,
    interruption::{Interrupted, Shutdown},
    ops::AgentOp,
    Agent,
};
use crate::ShellError;

impl Agent {
    /// `AgentOp::RunShell`: run `command` in `session_id`'s shell through the
    /// bundle's gate, asking over the session's approval route, and answer the
    /// op's `reply`. Multiplexed against `op_rx`, so the answer to the question
    /// (`ApprovalResponse`) reaches the route while the run waits, and a
    /// `Cancel` stops waiting for it.
    pub(super) async fn run_shell_op(
        &mut self,
        op: AgentOp,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        event_tx: &impl EventOut,
    ) -> ControlFlow<Shutdown> {
        // The op loop sends only a `RunShell` here.
        let AgentOp::RunShell {
            session_id,
            command,
            timeout_secs,
            call_id,
            reply,
        } = op
        else {
            debug_assert!(false, "run_shell_op takes only a `RunShell` op");
            return ControlFlow::Continue(());
        };
        // The block drops the run's future before the op is answered.
        let ran = {
            let approval = frontend_approval_channel(self, event_tx);
            // The future owns a clone of the bundle handle and does not
            // borrow `self`, so `self` is free for the busy-op arm.
            let bundle = self.bundle.clone();
            let run = std::pin::pin!(async move {
                bundle
                    .run_shell(&session_id, &command, timeout_secs, &call_id, approval)
                    .await
            });
            self.multiplex_busy(op_rx, run, event_tx).await
        };
        match ran {
            Ok(result) => {
                let _ = reply.send(result);
            }
            Err(Interrupted::Cancelled) => {
                let _ = reply.send(Err(ShellError::Denied("cancelled".into())));
            }
            Err(Interrupted::Shutdown) => return ControlFlow::Break(Shutdown),
        }
        ControlFlow::Continue(())
    }
}
