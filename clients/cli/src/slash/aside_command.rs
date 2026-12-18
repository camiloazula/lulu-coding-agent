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

/// The question as the card shows it and as the side agent is asked it
/// (`agent::aside::question_pair`), the chips swapped for their text.
fn question_pair(app: &App, question: &str) -> Option<(String, String)> {
    agent::aside::question_pair(question, |shown| app.expand_pastes(shown))
}

pub(crate) mod side_agent;

#[cfg(test)]
mod tests;
