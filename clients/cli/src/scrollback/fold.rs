//! Folding reads and searches (design spec §9.6): three or more in a row are
//! one row, `✓ Read    3 files  ▸`. The rule is the transcript's
//! (`agent::turn`); this draws the run it holds back.

use crate::app::App;
use crate::turn::TurnBlock;

/// The held run as the live area draws it: folded once it is long enough.
pub(crate) fn held(app: &App) -> Vec<TurnBlock> {
    app.conversation.transcript.held_view()
}

#[cfg(test)]
mod tests;
