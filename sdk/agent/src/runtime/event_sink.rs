//! Where a run's events go: [`Events`], the one sender every stage of the loop sends through.

use tokio::sync::mpsc;

use super::RunEvent;

/// Where a run's events go. A closed sink is ignored: the run ends by its own
/// rules, not because nobody listens.
pub(super) struct Events<O> {
    tx: mpsc::Sender<RunEvent<O>>,
}

impl<O> Events<O> {
    pub(super) fn new(tx: mpsc::Sender<RunEvent<O>>) -> Self {
        Self { tx }
    }

    /// Send `event`, waiting for room; a sink nobody reads any more drops it.
    pub(super) async fn send(&self, event: RunEvent<O>) {
        let _ = self.tx.send(event).await;
    }
}
