//! Submit handler — slash dispatch, !shell-bang, normal chat kick-off.

use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;

use agent::shell::Ended;
use agent::AgentOp;
use agent::Part;
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::pending_reply::PendingReplySender;
use crate::slash;
use crate::slash::SlashAction;
#[cfg(test)]
use crate::turn::{local_tool_block, ToolStatus, TurnBlock};

/// Hard cap on a `!cmd` shell escape so a runaway command (`!sleep 999`,
/// `!cat /dev/zero`) can't tie up the spawned task forever.
const LOCAL_SHELL_TIMEOUT: Duration = agent::shell::TIMEOUT;

/// Spawn a `!cmd` shell escape off the run loop. How it ends is delivered
/// back over `local_tx`, which the run loop drains and pushes into
/// scrollback. Running it on a task (rather than awaiting inline) keeps the UI
/// responsive while the command runs.
pub(crate) fn spawn_local_shell(
    run: impl Future<Output = Option<Ended>> + Send + 'static,
    local_tx: &mpsc::UnboundedSender<Ended>,
) {
    tokio::spawn(run_local_shell(run, local_tx.clone()));
}

/// The run itself is `agent::shell::Runs::start`, the same in every frontend,
/// which `esc` stops through `Runs::stop`; what is the terminal's is that the
/// run goes with the UI: `local_rx` belongs to the run loop, so its closure
/// means quit, signal, or run-loop failure, and the shell escape is cancelled
/// with it (the child is killed on drop).
async fn run_local_shell(
    run: impl Future<Output = Option<Ended>>,
    local_tx: mpsc::UnboundedSender<Ended>,
) {
    let ended = tokio::select! {
        biased;
        () = local_tx.closed() => return,
        ended = run => ended,
    };
    // Receiver gone only if the loop is shutting down — nothing to do. A run
    // that ends as nothing was dropped with its conversation.
    if let Some(ended) = ended {
        let _ = local_tx.send(ended);
    }
}

pub(crate) async fn handle_submit(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    local_tx: &mpsc::UnboundedSender<Ended>,
    pending_tx: &PendingReplySender,
    text: String,
    images: Vec<Part>,
) -> SlashAction {
    let trimmed = text.trim();
    // What the model and a `!cmd` get: each paste chip swapped for its text
    // (§9.1); a slash command gets its arguments back in `handle_slash`. What
    // kind of message it is, and what the transcript shows, stay with the
    // chips, so a pasted `/etc/hosts` is never taken for a command.
    let expanded = app.expand_pastes(&text);
    // A leading '/' is a slash command when its verb is one lulu dispatches
    // (`slash::is_known_verb`, the same set as `handle_slash`), or when it is a
    // bare `/word` that cannot be a path: that is a command attempt, and
    // `handle_slash` reports it as an unknown command, an error row.
    // A dropped/absolute file path (`/Users/me/shot.png`) still falls through
    // to normal chat, where `expand_at_refs` inlines it as an image. We do NOT
    // mutate the paste or auto-`@`-prefix anything (that would silently read
    // files; see git history).
    if images.is_empty()
        && (is_known_slash_submission(app, trimmed) || is_unknown_command_attempt(app, trimmed))
    {
        // Slash commands are local UI actions. They open panels, update config,
        // or dispatch agent ops; they should not create a visible conversation
        // turn in the TUI. A prompt with an image is always a model turn, which
        // matches ACP and prevents an attachment from being discarded silently.
        return slash::handle_slash(app, op_tx, pending_tx, trimmed).await;
    }
    // Anything else starting with '/' is a path, or prose that happens to
    // start with a slash: fall through to chat.

    // Attachment-free !cmd: run the shell command locally. Its output asks
    // to be saved into the conversation or skipped (`app::shell`, §9.18);
    // with an attachment, the full submission falls through
    // to chat so content is never discarded silently. We do NOT round-trip
    // an attachment-free command through the model. The user typed the command
    // themselves, so it is authorized by definition — no approval gate (a
    // `!cmd` is the user's own action, not a tool call the model proposed).
    // We still spawn it off the run loop so a slow command can't freeze the
    // UI.
    if images.is_empty() && text.trim().starts_with('!') {
        let cmd = expanded
            .trim()
            .strip_prefix('!')
            .unwrap_or_default()
            .to_string();
        // The session's folder, where its `bash` starts: the bundle's first
        // workspace root, which is the process's folder here. The process's
        // folder is only the fallback for a bundle with no root.
        let folder = app
            .settings
            .workspace_dirs
            .first()
            .cloned()
            .unwrap_or_else(|| PathBuf::from("."));
        let run = app.shell.start(cmd, folder, LOCAL_SHELL_TIMEOUT);
        spawn_local_shell(run, local_tx);
        return SlashAction::Continue;
    }

    // Saved `!cmd` runs go with this message, after its words: a card still
    // up counts as saved (sending is saving). Taken before the message is
    // echoed, so a run still unprinted lands above it.
    let mut images = images;
    images.extend(app.take_shell_parts());
    // Normal chat: echo the user input as its own block (lands in scrollback
    // immediately), then kick the agent. The model's response blocks will
    // stream into the viewport's active region from here on.
    let verb_len = crate::tui::typed::known_verb_len(app, &text);
    // Reserved before the turn starts: the agent answers only when idle.
    let session_id = app.session_for_turn(op_tx).await;
    app.start_turn(text.clone(), verb_len);
    if op_tx
        .send(AgentOp::Chat {
            session_id,
            text: expanded,
            images,
        })
        .await
        .is_err()
    {
        app.finish_stream();
        slash::error_msg(
            app,
            "Message could not be sent because the agent is unavailable.",
        );
    }
    SlashAction::Continue
}

/// Whether text is a slash command this frontend can dispatch. Shared with the
/// streaming queue classifier so unknown `/...` prompts and absolute paths are
/// never mistaken for commands.
pub(crate) fn is_known_slash_submission(app: &App, text: &str) -> bool {
    let trimmed = text.trim();
    let Some(rest) = trimmed.strip_prefix('/') else {
        return false;
    };
    let verb = rest.split_whitespace().next().unwrap_or("");
    slash::is_known_verb(app, verb)
}

/// Whether text is a `/verb` that is not a known command and cannot be a
/// path: no second `/` in the first token and nothing on disk by that name.
/// `/ls` is one (the user meant a command); `/Users/me/shot.png` and `/tmp`
/// are not (they are paths and belong to chat).
pub(crate) fn is_unknown_command_attempt(app: &App, text: &str) -> bool {
    let trimmed = text.trim();
    let Some(rest) = trimmed.strip_prefix('/') else {
        return false;
    };
    let verb = rest.split_whitespace().next().unwrap_or("");
    if verb.is_empty() || verb.contains('/') || slash::is_known_verb(app, verb) {
        return false;
    }
    !std::path::Path::new(trimmed.split_whitespace().next().unwrap_or(trimmed)).exists()
}

pub(crate) fn is_local_submission(app: &App, text: &str, has_images: bool) -> bool {
    let trimmed = text.trim_start();
    if trimmed.starts_with('!') {
        // Attachments are never silently discarded. As with slash-looking
        // text, an attached image makes the whole submission a model turn.
        return !has_images;
    }
    if has_images
        || !(is_known_slash_submission(app, trimmed) || is_unknown_command_attempt(app, trimmed))
    {
        return false;
    }
    let verb = trimmed
        .strip_prefix('/')
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap_or("");
    // Native UI commands stay responsive during a turn. Agent commands and
    // connection-lifecycle panels wait in the FIFO because their work may be
    // deferred until idle or mutate resources used by the active turn.
    !slash::requires_idle(app, verb)
}

#[cfg(test)]
mod tests;
