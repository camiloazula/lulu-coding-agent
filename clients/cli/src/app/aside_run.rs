//! The aside card's state (design spec §9.17): a side question and its answer.
//!
//! What an aside is (one card, replaced by the next question, an answer to a
//! gone card dropped, keeping it as a notice and assistant text) is
//! `agent::aside::Asides`, the same in every frontend. What stays here is the
//! terminal's: the answer's rows as `tui::aside_card` last wrapped them, and where
//! a kept card is printed. `tui::aside_card` draws the card above the input, and
//! `esc` dismisses it (the esc ladder, §6.2).

use std::cell::RefCell;

use agent::aside::{Asides, Card};
use ratatui::text::Line;

use super::App;

/// The aside card: the side question on screen and the rows its answer was
/// last drawn as.
#[derive(Default)]
pub(crate) struct AsideCard {
    /// The side question on screen (§9.17), if any. It is never part of the
    /// conversation.
    asides: Asides,
    /// The answer's rows as `tui::aside_card` last wrapped them, with the width
    /// they were wrapped at: the card is measured and drawn every frame.
    pub(crate) rows: RefCell<Option<(usize, Vec<Line<'static>>)>>,
}

impl AsideCard {
    /// Whether a card is on screen.
    pub(crate) fn is_open(&self) -> bool {
        self.asides.is_open()
    }

    /// The card on screen, if any.
    pub(crate) fn card(&self) -> Option<&Card> {
        self.asides.card()
    }

    /// Whether the card on screen has its answer.
    pub(crate) fn has_answer(&self) -> bool {
        self.asides.has_answer()
    }
}

impl App {
    /// Open a card for `question`, replacing any card on screen, and return
    /// the id its reply carries.
    pub(crate) fn open_aside(&mut self, question: &str) -> u64 {
        self.aside.rows.replace(None);
        self.aside.asides.open(question)
    }

    /// Record the reply to aside `id`. A reply to a card that is gone (it was
    /// dismissed, or another aside replaced it) is dropped.
    pub(crate) fn settle_aside(
        &mut self,
        id: u64,
        result: Result<String, agent::aside::AsideError>,
    ) {
        if self.aside.asides.settle(id, result) {
            self.aside.rows.replace(None);
        }
    }

    /// Close the card.
    pub(crate) fn dismiss_aside(&mut self) {
        self.aside.asides.dismiss();
        self.aside.rows.replace(None);
    }

    /// `enter keep`: print the card into the terminal, a notice with the
    /// question (§9.9) and the answer as assistant text (§9.8), and close it.
    /// The blocks are the view's: the transcript stays as it was. A card with
    /// no answer yet, or none at all, has nothing to keep and stays.
    pub(crate) fn keep_aside(&mut self) {
        for block in self.aside.asides.keep() {
            self.aside.rows.replace(None);
            self.conversation.transcript.pending_blocks.push(block);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::turn::TurnBlock;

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

    /// Kept, the card is printed as a notice with its question and the
    /// answer as assistant text, in that order, and closes; a card still
    /// waiting has nothing to keep and stays.
    #[test]
    fn keeping_prints_the_question_and_the_answer_and_closes_the_card() {
        let mut app = test_app();
        app.open_aside("why?");
        app.keep_aside();
        assert!(app.aside.is_open(), "nothing to keep yet");
        assert!(app.conversation.transcript.pending_blocks.is_empty());

        let id = app.open_aside("why?");
        app.settle_aside(id, Ok("Because.".to_string()));
        app.keep_aside();

        assert!(!app.aside.is_open());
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

        assert!(!app.aside.is_open());
        app.settle_aside(id, Ok("late".to_string()));
        assert!(!app.aside.is_open(), "its answer does not reopen it");
    }
}
