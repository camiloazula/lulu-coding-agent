//! `/aside`: a side question, answered on a card and never saved (§9.17).

use crate::app::App;
use crate::events::pending_reply::{self, PendingReplySender};

use super::feedback::error_msg;

/// `question` is as typed: the card shows it so, its chips in their colours,
/// and the side agent is asked the text the chips stand for (§9.17).
pub(crate) fn aside(app: &mut App, pending_tx: &PendingReplySender, question: &str) {
    let Some((shown, asked)) = question_pair(app, question) else {
        error_msg(app, agent::present::ASIDE_NEEDS_QUESTION);
        return;
    };
    pending_reply::start_aside(app, pending_tx, &shown, asked);
}

/// The question as the card shows it and as the side agent is asked it, or
/// `None` when nothing was asked.
fn question_pair(app: &App, question: &str) -> Option<(String, String)> {
    let shown = question.trim();
    if shown.is_empty() {
        return None;
    }
    let asked = app.expand_pastes(shown).trim().to_string();
    // A chip of blank lines is a question with nothing in it.
    if asked.is_empty() {
        return None;
    }
    Some((shown.to_string(), asked))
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
                agent::ProviderName::openai(),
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
            .transcript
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

    /// The card shows the question as typed, chip and all; the side agent is
    /// asked the text the chip stands for (§9.17).
    #[tokio::test]
    async fn the_card_keeps_the_chip_and_the_agent_gets_the_text() {
        let mut app = test_app();
        let pasted: String = (1..=9)
            .map(|n| format!("line {n}\n"))
            .collect::<Vec<_>>()
            .concat();
        app.paste_into_input(&pasted);
        let typed = format!(" what is {}? ", app.composer.input_buf);
        app.composer.input_buf.clear();

        let (shown, asked) = question_pair(&app, &typed).expect("a question");
        assert_eq!(shown, typed.trim());
        assert_eq!(asked, format!("what is {pasted}?"));
        assert_eq!(question_pair(&app, "  "), None);
        app.paste_into_input(&"\n".repeat(20));
        let blank_chip = app.composer.input_buf.clone();
        app.composer.input_buf.clear();
        assert_eq!(
            question_pair(&app, &blank_chip),
            None,
            "a paste of blank lines asks nothing"
        );

        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        aside(&mut app, &pending_tx, &typed);
        assert_eq!(
            app.aside.as_ref().map(|aside| aside.question.as_str()),
            Some(typed.trim())
        );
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
