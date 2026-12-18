//! The aside card's state (design spec §9.17), for every frontend that draws
//! one: a side question and its answer.
//!
//! An aside never enters the conversation by itself, so this is all of it:
//! the question, and what the side agent has answered so far. A card is
//! replaced by the next question; an answer to a card that is gone is
//! dropped; keeping an answer is the one way it reaches the conversation, as
//! a notice with the question and the answer as assistant text.

use crate::present;
use crate::turn::Block;

/// Where an aside is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AsideStatus {
    /// Asked, no answer yet.
    Waiting,
    /// The model's answer.
    Answered(String),
    /// Why there is no answer.
    Failed(String),
}

/// The open aside: the one side question on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    /// Names this question, so a reply to one dismissed or replaced is
    /// ignored.
    pub id: u64,
    pub question: String,
    pub status: AsideStatus,
}

impl Card {
    /// The answer, once there is one.
    #[must_use]
    pub fn answer(&self) -> Option<&str> {
        match &self.status {
            AsideStatus::Answered(answer) => Some(answer),
            _ => None,
        }
    }
}

/// The asides a frontend shows: at most one card, and the serial that names
/// the next.
#[derive(Clone, Debug, Default)]
pub struct Asides {
    serial: u64,
    card: Option<Card>,
}

impl Asides {
    /// The open card.
    #[must_use]
    pub fn card(&self) -> Option<&Card> {
        self.card.as_ref()
    }

    /// Whether a card is open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.card.is_some()
    }

    /// Whether the open card has its answer: `enter` keeps it then.
    #[must_use]
    pub fn has_answer(&self) -> bool {
        self.card.as_ref().and_then(Card::answer).is_some()
    }

    /// Open a card for `question`, replacing any card on screen, and return
    /// the id its reply carries.
    pub fn open(&mut self, question: &str) -> u64 {
        self.serial = self.serial.saturating_add(1);
        let id = self.serial;
        self.card = Some(Card {
            id,
            question: question.to_string(),
            status: AsideStatus::Waiting,
        });
        id
    }

    /// Record the reply to aside `id`, whether the card changed. A reply to
    /// a card that is gone (it was dismissed, or another aside replaced it)
    /// is dropped. A failure becomes the card's words here: an
    /// [`AsideError`](super::AsideError), or what kept the client from asking.
    pub fn settle<E: std::fmt::Display>(&mut self, id: u64, result: Result<String, E>) -> bool {
        let Some(card) = self.card.as_mut().filter(|card| card.id == id) else {
            return false;
        };
        card.status = match result {
            Ok(answer) => AsideStatus::Answered(answer),
            Err(reason) => AsideStatus::Failed(reason.to_string()),
        };
        true
    }

    /// Close the card.
    pub fn dismiss(&mut self) {
        self.card = None;
    }

    /// Keep: close the card and give what goes into the conversation, a
    /// notice with the question (§9.9) and the answer as assistant text
    /// (§9.8). A card with no answer yet, or none at all, has nothing to
    /// keep and stays.
    pub fn keep(&mut self) -> Vec<Block> {
        let Some(card) = self.card.take() else {
            return Vec::new();
        };
        let AsideStatus::Answered(answer) = card.status else {
            self.card = Some(card);
            return Vec::new();
        };
        vec![
            Block::System {
                text: present::aside_notice(&card.question),
            },
            Block::Text { text: answer },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aside::AsideError;

    fn status(asides: &Asides) -> Option<AsideStatus> {
        asides.card().map(|card| card.status.clone())
    }

    #[test]
    fn an_answer_settles_the_card_it_names() {
        let mut asides = Asides::default();
        let id = asides.open("what is a hook?");
        assert_eq!(status(&asides), Some(AsideStatus::Waiting));

        assert!(asides.settle(id, Ok::<_, AsideError>("A script git runs.".to_string())));

        assert_eq!(
            status(&asides),
            Some(AsideStatus::Answered("A script git runs.".to_string()))
        );
        assert!(asides.has_answer());
    }

    #[test]
    fn a_failure_is_the_reason() {
        let mut asides = Asides::default();
        let id = asides.open("what is a hook?");

        asides.settle(id, Err("The model gave no answer.".to_string()));

        assert_eq!(
            status(&asides),
            Some(AsideStatus::Failed("The model gave no answer.".to_string()))
        );
        assert!(!asides.has_answer(), "a failure is not kept");
    }

    /// An answer to a card that was dismissed, or replaced by a newer
    /// question, is dropped: it never lands on the wrong card.
    #[test]
    fn a_reply_to_a_gone_card_is_dropped() {
        let mut asides = Asides::default();
        let first = asides.open("first?");
        let second = asides.open("second?");
        assert_ne!(first, second);

        assert!(!asides.settle(first, Ok::<_, AsideError>("late".to_string())));
        assert_eq!(status(&asides), Some(AsideStatus::Waiting));

        asides.dismiss();
        assert!(!asides.settle(second, Ok::<_, AsideError>("later".to_string())));
        assert!(!asides.is_open(), "nothing reopens a dismissed card");
    }

    /// Kept, the card becomes a notice with its question and the answer as
    /// assistant text, in that order, and closes; a card still waiting has
    /// nothing to keep and stays.
    #[test]
    fn keeping_gives_the_question_and_the_answer_and_closes_the_card() {
        let mut asides = Asides::default();
        asides.open("why?");
        assert!(asides.keep().is_empty());
        assert!(asides.is_open(), "nothing to keep yet");

        let id = asides.open("why?");
        asides.settle(id, Ok::<_, AsideError>("Because.".to_string()));
        let kept = asides.keep();

        assert!(!asides.is_open());
        let blocks: Vec<(&str, &str)> = kept
            .iter()
            .map(|block| match block {
                Block::System { text } => ("notice", text.as_str()),
                Block::Text { text } => ("text", text.as_str()),
                _ => ("other", ""),
            })
            .collect();
        assert_eq!(blocks, [("notice", "Aside · why?"), ("text", "Because.")]);
    }
}
