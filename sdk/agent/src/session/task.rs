//! [`AgentTask`], the handle [`Agent::start`](super::Agent::start) returns,
//! and the out-of-band shutdown lane it holds.

use tokio::sync::watch;

/// Awaitable agent task with an out-of-band shutdown lane.
///
/// Ordinary [`AgentOp`](super::AgentOp) traffic is intentionally bounded, but process
/// teardown must never wait for space in that FIFO. `request_shutdown` wakes
/// the agent supervisor directly, cancelling whichever operation currently
/// owns the op loop before capability cleanup begins.
pub struct AgentTask {
    pub(super) shutdown_tx: watch::Sender<bool>,
    pub(super) task: tokio::task::JoinHandle<()>,
}

impl AgentTask {
    /// Request graceful teardown without entering the ordinary operation FIFO.
    pub fn request_shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    /// Abort the supervisor immediately. Reserved for a repeated termination
    /// signal or an expired graceful-shutdown deadline.
    pub fn abort(&self) {
        self.task.abort();
    }

    /// Obtain an abort handle that remains usable while this task is borrowed
    /// by a graceful-cleanup future.
    pub fn abort_handle(&self) -> tokio::task::AbortHandle {
        self.task.abort_handle()
    }
}

impl std::future::Future for AgentTask {
    type Output = Result<(), tokio::task::JoinError>;

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        std::pin::Pin::new(&mut self.task).poll(cx)
    }
}

impl Drop for AgentTask {
    fn drop(&mut self) {
        // Dropping a Tokio JoinHandle normally detaches its task. Requesting
        // shutdown here keeps accidental handle loss from silently orphaning
        // the agent and its capability resources.
        self.request_shutdown();
    }
}

/// Resolves once `request_shutdown` has been called (at once if it already
/// was), and never if every sender is gone without one.
pub(super) async fn shutdown_requested(shutdown_rx: &mut watch::Receiver<bool>) {
    if *shutdown_rx.borrow() {
        return;
    }
    while shutdown_rx.changed().await.is_ok() {
        if *shutdown_rx.borrow_and_update() {
            return;
        }
    }
    std::future::pending::<()>().await;
}
