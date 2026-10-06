//! `/aside`: a side question, answered on a card and never saved (§9.17).

use crate::app::App;
use crate::events::pending_reply::{self, PendingReplySender};

use super::feedback::error_msg;

pub(crate) fn aside(app: &mut App, pending_tx: &PendingReplySender, question: &str) {
    let question = question.trim();
    if question.is_empty() {
        error_msg(app, agent::present::ASIDE_NEEDS_QUESTION);
        return;
    }
    pending_reply::start_aside(app, pending_tx, question);
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tokio::sync::mpsc;

    use crate::app::aside::AsideStatus;

    use super::*;

    fn test_app() -> App {
        App::new(
            Some(agent::ModelRef::new(
                agent::BackendProtocol::OpenAi,
                "test-model",
            )),
            Arc::new(agent::Config::default()),
            Arc::new(agent::Config::default()),
            None,
            Vec::new(),
        )
    }

    fn status(app: &App) -> Option<AsideStatus> {
        app.aside.as_ref().map(|aside| aside.status.clone())
    }

    /// No question is an error row, and no card.
    #[test]
    fn an_empty_aside_asks_nothing() {
        let mut app = test_app();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

        aside(&mut app, &pending_tx, "   ");

        assert!(app.aside.is_none());
        assert!(app
            .conversation
            .pending_blocks
            .iter()
            .any(|block| matches!(block, crate::turn::TurnBlock::Error { .. })));
    }

    /// The card opens at once, waiting, with the question trimmed; the
    /// answer is the side agent's business (`crate::aside`), and lands
    /// through the pending-reply channel (`events::pending_reply`).
    #[tokio::test]
    async fn an_aside_opens_the_card_at_once() {
        let mut app = test_app();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

        aside(&mut app, &pending_tx, " what does --no-verify do? ");

        assert_eq!(
            app.aside.as_ref().map(|aside| aside.question.as_str()),
            Some("what does --no-verify do?")
        );
        assert_eq!(status(&app), Some(AsideStatus::Waiting));
    }

    /// An aside takes no pending slot, so it neither waits for a model
    /// change in flight nor holds one up.
    #[tokio::test]
    async fn an_aside_runs_beside_a_pending_operation() {
        let mut app = test_app();
        let generation = app
            .begin_agent_reply(crate::app::PendingAgentReplyKind::ModelChange)
            .expect("a free slot");
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

        aside(&mut app, &pending_tx, "why?");

        assert_eq!(status(&app), Some(AsideStatus::Waiting));
        assert_eq!(
            app.pending_reply.pending.map(|pending| pending.generation),
            Some(generation),
            "the slot is still the model change's"
        );
    }
}
