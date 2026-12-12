//! `AgentOp::RunShell`: a frontend's shell run is gated as a `bash` call and
//! is ordered against turns like any other write.

use super::record::EventOut;
use tokio::sync::mpsc;

use super::{ops::AgentOp, support::Interrupted, Agent};
use crate::ShellError;

impl Agent {
    /// Run `command` in `session_id`'s shell through the bundle's gate,
    /// asking over the session's approval route. Multiplexed against
    /// `op_rx`, so the answer to the question (`ApprovalResponse`) reaches
    /// the route while the run waits, and a `Cancel` stops waiting for it.
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    pub(super) async fn run_shell(
        &mut self,
        session_id: &str,
        command: &str,
        timeout_secs: u32,
        call_id: &str,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        event_tx: &impl EventOut,
    ) -> Result<Result<String, ShellError>, Interrupted> {
        let approval = self.frontend_approval_channel(event_tx);
        // The future borrows the bundle handle, not `self`, so `self` is free
        // for the busy-op arm.
        let bundle = self.bundle.clone();
        let run = std::pin::pin!(async move {
            bundle
                .run_shell(session_id, command, timeout_secs, call_id, approval)
                .await
        });
        self.multiplex_busy(op_rx, run, event_tx).await
    }
}
