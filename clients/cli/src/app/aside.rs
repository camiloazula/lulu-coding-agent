//! The aside card's state (design spec §9.17): a side question and its answer.
//!
//! An aside never enters the conversation, so this is all of it: the question,
//! and what the agent has answered so far. `tui::aside` draws it above the
//! input, and `esc` dismisses it (the esc ladder, §6.2).

use std::cell::RefCell;

use ratatui::text::Line;

use super::App;
use crate::turn::TurnBlock;

/// Where an aside is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AsideStatus {
    /// Asked, no answer yet.
    Waiting,
    /// The model's answer.
    Answered(String),
    /// Why there is no answer.
    Failed(String),
}

/// The open aside: the one side question on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Aside {
    /// Names this question, so a reply to one dismissed or replaced is
    /// ignored.
    pub(crate) id: u64,
    pub(crate) question: String,
    pub(crate) status: AsideStatus,
    /// The answer's rows as `tui::aside` last wrapped them, with the width
    /// they were wrapped at: the card is measured and drawn every frame.
    pub(crate) rows: RefCell<Option<(usize, Vec<Line<'static>>)>>,
}

impl App {
    /// Open a card for `question`, replacing any card on screen, and return
    /// the id its reply carries.
    pub(crate) fn open_aside(&mut self, question: &str) -> u64 {
        self.aside_serial = self.aside_serial.saturating_add(1);
        let id = self.aside_serial;
        self.aside = Some(Aside {
            id,
            question: question.to_string(),
            status: AsideStatus::Waiting,
            rows: RefCell::new(None),
        });
        id
    }

    /// Record the reply to aside `id`. A reply to a card that is gone (it was
    /// dismissed, or another aside replaced it) is dropped.
    pub(crate) fn settle_aside(&mut self, id: u64, result: Result<String, String>) {
        let Some(aside) = self.aside.as_mut().filter(|aside| aside.id == id) else {
            return;
        };
        aside.status = match result {
            Ok(answer) => AsideStatus::Answered(answer),
            Err(reason) => AsideStatus::Failed(reason),
        };
        aside.rows.replace(None);
    }

    /// Close the card.
    pub(crate) fn dismiss_aside(&mut self) {
        self.aside = None;
    }

    /// `enter keep`: print the card into the terminal, a notice with the
    /// question (§9.9) and the answer as assistant text (§9.8), and close it.
    /// The blocks are the view's: the transcript stays as it was. A card with
    /// no answer yet, or none at all, has nothing to keep and stays.
    pub(crate) fn keep_aside(&mut self) {
        let Some(aside) = self.aside.take() else {
            return;
        };
        let AsideStatus::Answered(answer) = aside.status else {
            self.aside = Some(aside);
            return;
        };
        self.conversation
            .transcript
            .pending_blocks
            .push(TurnBlock::System {
                text: agent::present::aside_notice(&aside.question),
            });
        self.conversation
            .transcript
            .pending_blocks
            .push(TurnBlock::Text { text: answer });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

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

    #[test]
    fn an_answer_settles_the_card_it_names() {
        let mut app = test_app();
        let id = app.open_aside("what is a hook?");
        assert_eq!(status(&app), Some(AsideStatus::Waiting));

        app.settle_aside(id, Ok("A script git runs.".to_string()));

        assert_eq!(
            status(&app),
            Some(AsideStatus::Answered("A script git runs.".to_string()))
        );
    }

    #[test]
    fn a_failure_is_shown_as_the_reason() {
        let mut app = test_app();
        let id = app.open_aside("what is a hook?");

        app.settle_aside(id, Err("The model gave no answer.".to_string()));

        assert_eq!(
            status(&app),
            Some(AsideStatus::Failed("The model gave no answer.".to_string()))
        );
    }

    /// An answer to a card that was dismissed, or replaced by a newer
    /// question, is dropped: it never lands on the wrong card.
    #[test]
    fn a_reply_to_a_gone_card_is_dropped() {
        let mut app = test_app();
        let first = app.open_aside("first?");
        let second = app.open_aside("second?");
        assert_ne!(first, second);

        app.settle_aside(first, Ok("late".to_string()));
        assert_eq!(
            status(&app),
            Some(AsideStatus::Waiting),
            "the older answer does not land on the newer card"
        );

        app.dismiss_aside();
        app.settle_aside(second, Ok("later".to_string()));
        assert!(app.aside.is_none(), "nothing reopens a dismissed card");
    }

    /// Kept, the card becomes a notice with its question and the answer as
    /// assistant text, in that order, and closes; a card still waiting has
    /// nothing to keep and stays.
    #[test]
    fn keeping_prints_the_question_and_the_answer_and_closes_the_card() {
        let mut app = test_app();
        app.open_aside("why?");
        app.keep_aside();
        assert!(app.aside.is_some(), "nothing to keep yet");
        assert!(app.conversation.transcript.pending_blocks.is_empty());

        let id = app.open_aside("why?");
        app.settle_aside(id, Ok("Because.".to_string()));
        app.keep_aside();

        assert!(app.aside.is_none());
        let blocks: Vec<(&str, &str)> = app
            .conversation
            .transcript
            .pending_blocks
            .iter()
            .map(|block| match block {
                TurnBlock::System { text } => ("notice", text.as_str()),
                TurnBlock::Text { text } => ("text", text.as_str()),
                _ => ("other", ""),
            })
            .collect();
        assert_eq!(blocks, [("notice", "Aside · why?"), ("text", "Because.")]);
    }

    /// `/clear` resets the conversation view, and the card with it: an aside
    /// was about the conversation that is gone (`/resume` closes it in
    /// `events::pending_reply`).
    #[test]
    fn a_new_conversation_closes_the_card() {
        let mut app = test_app();
        let id = app.open_aside("about the old one?");

        app.clear_conversation_view();

        assert!(app.aside.is_none());
        app.settle_aside(id, Ok("late".to_string()));
        assert!(app.aside.is_none(), "its answer does not reopen it");
    }
}
