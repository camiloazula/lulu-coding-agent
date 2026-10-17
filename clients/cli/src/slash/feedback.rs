//! What a slash command or a sheet says in the transcript: a notice from
//! Lulu (§9.9, `→`), or an error (`✗`). Never a tool row: a command is not a
//! step the model took.

use crate::app::App;
use crate::turn::TurnBlock;

/// A notice (§9.9): a setting changed, something was saved or started, or
/// why nothing changed.
pub(crate) fn sys_msg(app: &mut App, text: impl Into<String>) {
    app.conversation
        .transcript
        .pending_blocks
        .push(TurnBlock::System { text: text.into() });
}

/// A command that failed.
pub(crate) fn error_msg(app: &mut App, text: impl Into<String>) {
    app.conversation
        .transcript
        .pending_blocks
        .push(TurnBlock::Error { text: text.into() });
}

/// A notice when `ok`, else an error: a result that can go either way.
pub(crate) fn outcome(app: &mut App, ok: bool, text: impl Into<String>) {
    if ok {
        sys_msg(app, text);
    } else {
        error_msg(app, text);
    }
}
