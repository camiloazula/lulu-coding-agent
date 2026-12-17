//! What the run loop's handlers send on: the agent's ops, and the three
//! channels that wake the loop again once something done off it settles.

use agent::shell::Ended;
use agent::AgentOp;
use tokio::sync::mpsc;

use super::key_action::OperationNotice;
use super::pending_reply::PendingReplySender;

/// The four senders a key, a slash command or a pending reply may need,
/// passed together: a function that needs one takes that one.
pub(crate) struct LoopSenders {
    /// The agent's ops.
    pub(crate) op_tx: mpsc::Sender<AgentOp>,
    /// A spawned `!cmd` shell escape's end.
    pub(crate) local_tx: mpsc::UnboundedSender<Ended>,
    /// How a panel-started background operation settled.
    pub(crate) notice_tx: mpsc::UnboundedSender<OperationNotice>,
    /// An agent's reply the loop waits on without blocking.
    pub(crate) pending_tx: PendingReplySender,
}

#[cfg(test)]
impl LoopSenders {
    /// `op_tx` and `pending_tx` with a `!cmd` end and a notice sent nowhere:
    /// what a test that reads neither passes.
    pub(crate) fn for_test(op_tx: &mpsc::Sender<AgentOp>, pending_tx: &PendingReplySender) -> Self {
        Self {
            op_tx: op_tx.clone(),
            local_tx: mpsc::unbounded_channel().0,
            notice_tx: mpsc::unbounded_channel().0,
            pending_tx: pending_tx.clone(),
        }
    }

    /// The same, with `!cmd` ends sent to `local_tx`.
    pub(crate) fn with_local(mut self, local_tx: &mpsc::UnboundedSender<Ended>) -> Self {
        self.local_tx = local_tx.clone();
        self
    }

    /// The same, with notices sent to `notice_tx`.
    pub(crate) fn with_notice(
        mut self,
        notice_tx: &mpsc::UnboundedSender<OperationNotice>,
    ) -> Self {
        self.notice_tx = notice_tx.clone();
        self
    }
}
