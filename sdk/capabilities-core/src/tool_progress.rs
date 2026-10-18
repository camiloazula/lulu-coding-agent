//! What a running tool says before it ends: the output it has produced so far.
//!
//! The run loop gives a tool call a [`ToolProgress`] on its
//! [`CapabilityContext`](crate::CapabilityContext) and forwards every chunk the
//! tool reports as an event of that call, so a frontend can show a command's
//! lines while it runs. A tool reports only what it would also return: the
//! result stays the one record the model sees.

use tokio::sync::mpsc;

/// The sending end of a tool call's progress. Cheap to clone.
#[derive(Clone, Debug)]
pub struct ToolProgress {
    chunks: mpsc::UnboundedSender<String>,
}

impl ToolProgress {
    /// A progress and the receiver the run loop forwards from. The channel is
    /// unbounded so a tool never waits on a slow frontend: a tool bounds what
    /// it reports (a command's output is held to its tool-output budget).
    #[must_use]
    pub fn channel() -> (Self, mpsc::UnboundedReceiver<String>) {
        let (chunks, receiver) = mpsc::unbounded_channel();
        (Self { chunks }, receiver)
    }

    /// Report `chunk`, whole lines of the output so far. Nothing happens once
    /// the call has ended.
    pub fn report(&self, chunk: impl Into<String>) {
        let _ = self.chunks.send(chunk.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn chunks_arrive_in_order_and_a_closed_receiver_is_not_an_error() {
        let (progress, mut chunks) = ToolProgress::channel();
        progress.report("one\n");
        progress.clone().report(String::from("two\n"));
        assert_eq!(chunks.recv().await.as_deref(), Some("one\n"));
        assert_eq!(chunks.recv().await.as_deref(), Some("two\n"));
        drop(chunks);
        progress.report("late\n");
    }
}
