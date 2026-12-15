//! `AgentOp::WatchChanges`: a frontend that shows the session's working set
//! hears of each change to its record as `AgentEvent::WorkingSetChanged`, in
//! place of asking `AgentOp::WorkingSet` again each time it might have moved.

use super::recorder::EventOut;

use super::{events::AgentEvent, Agent};

impl Agent {
    /// Forward the changes of `session_id`'s record to `event_tx` from now
    /// on. Asking again replaces the earlier watch (the record of a session
    /// that was cleared is a new one, and the old watch ended with it).
    /// Answered at once while work is in flight: it reads nothing and writes
    /// nothing, it only starts a task.
    pub(super) async fn watch_changes(&mut self, session_id: &str, event_tx: &impl EventOut) {
        self.change_watchers.retain(|_, task| !task.is_finished());
        if let Some(earlier) = self.change_watchers.remove(session_id) {
            earlier.abort();
        }
        let Some(mut changes) = self.bundle.watch_working_set(session_id).await else {
            return;
        };
        let (event_tx, id) = (event_tx.clone(), session_id.to_string());
        let task = tokio::spawn({
            let id = id.clone();
            async move {
                while let Some(change) = changes.recv().await {
                    let event = AgentEvent::WorkingSetChanged {
                        session_id: id.clone(),
                        change,
                    };
                    if event_tx.send(event).await.is_err() {
                        break;
                    }
                }
            }
        });
        self.change_watchers.insert(id, task);
    }
}
