//! A saved transcript read into turns: the one reader every frontend opens a
//! session with, so none draws a different conversation from the same file.
//!
//! A user message of a saved transcript is the person's words and whatever
//! went with them: the images they attached and the `!cmd` runs saved into
//! it, each a text part of its own after the words
//! ([`crate::commands::shell::Runs::take_parts`]). Live, a frontend shows the words as
//! your message and each run as the step it ended as; a replay does the
//! same, so the typed words are kept apart from the rest here and a run is
//! read back as a [`SavedRun`] ([`SavedRun::block`] is its step).
//!
//! A turn is what one user message began: the words, the images and runs
//! that went with them, and the answer, the text of the assistant messages
//! that follow. Messages that are neither (the system's, a tool's result) are
//! no turn; they stay in the turn's message range, for the frontend that
//! replays what the model did between ([`SavedTurn::messages`]).

use std::ops::Range;

use model::{Message, Part, Role};

use crate::commands::shell::SavedRun;

/// One turn of a saved transcript.
#[derive(Debug, Clone, Default)]
pub struct SavedTurn {
    /// The words the person typed, with nothing attached to them.
    pub said: String,
    /// The images that went with them, as the message kept them.
    pub images: Vec<Part>,
    /// The `!cmd` runs saved into the message, in the order they ran. Live,
    /// each is a step shown before the message that carried it. They are
    /// numbered over the transcript ([`SavedRun::n`]).
    pub runs: Vec<SavedRun>,
    /// What the assistant wrote in answer, its text parts apart by a blank
    /// line.
    pub answer: String,
    /// The run its messages carry: what its record is kept under.
    pub run: Option<String>,
    /// The messages of the transcript the turn spans: the one that began it
    /// first, then what followed up to the next turn's.
    pub messages: Range<usize>,
}

/// A user message taken apart.
#[derive(Debug, Clone, Default)]
pub struct UserMessageParts {
    /// The words typed, as many text parts as there were, one to a line.
    pub words: String,
    /// Its image parts.
    pub images: Vec<Part>,
    /// Its saved `!cmd` runs.
    pub runs: Vec<SavedRun>,
}

impl UserMessageParts {
    /// Whether the message holds nothing a turn would show: no words, no
    /// image and no run.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.words.trim().is_empty() && self.images.is_empty() && self.runs.is_empty()
    }
}

/// The words, images and runs of `parts`, a user message's.
#[must_use]
pub fn said(parts: &[Part]) -> UserMessageParts {
    let mut said = UserMessageParts::default();
    let mut words: Vec<&str> = Vec::new();
    for part in parts {
        match part {
            Part::Text { content } => match SavedRun::read(content) {
                Some(run) => said.runs.push(run),
                None => words.push(content),
            },
            Part::Image { .. } => said.images.push(part.clone()),
            _ => {}
        }
    }
    said.words = words.join("\n");
    said
}

/// The turns `messages` hold: a user message with something to show begins
/// one, and the text of the assistant messages after it is its answer.
#[must_use]
pub fn turns(messages: &[Message]) -> Vec<SavedTurn> {
    let mut turns: Vec<SavedTurn> = Vec::new();
    let mut ran = 0;
    for (at, message) in messages.iter().enumerate() {
        match message.role {
            Role::User => {
                let mut said = said(&message.parts);
                if said.is_empty() {
                    continue;
                }
                for run in &mut said.runs {
                    ran += 1;
                    run.n = ran;
                }
                if let Some(last) = turns.last_mut() {
                    last.messages.end = at;
                }
                turns.push(SavedTurn {
                    said: said.words,
                    images: said.images,
                    runs: said.runs,
                    answer: String::new(),
                    run: message.run_id.as_deref().map(str::to_string),
                    messages: at..at + 1,
                });
            }
            Role::Assistant => {
                let Some(turn) = turns.last_mut() else {
                    continue;
                };
                if turn.run.is_none() {
                    turn.run = message.run_id.as_deref().map(str::to_string);
                }
                let more = text_of(message);
                if !more.trim().is_empty() {
                    if !turn.answer.is_empty() {
                        turn.answer.push_str("\n\n");
                    }
                    turn.answer.push_str(&more);
                }
            }
            Role::System => {}
        }
    }
    if let Some(last) = turns.last_mut() {
        last.messages.end = messages.len();
    }
    turns
}

fn text_of(message: &Message) -> String {
    message
        .parts
        .iter()
        .filter_map(|part| match part {
            Part::Text { content } => Some(content.as_ref()),
            _ => None,
        })
        .collect::<Vec<&str>>()
        .join("\n")
}

#[cfg(test)]
mod tests;
