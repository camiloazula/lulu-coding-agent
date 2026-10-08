//! `/resume`, `/clear`, `/copy`, `/retry`.

use agent::AgentOp;
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::pending_reply::{self, PendingReplySender};
use crate::panels::{self, ActivePanel};
use crate::sanitize::sanitize_text;

use super::command_parts;
use super::feedback::{error_msg, outcome, sys_msg};

pub(crate) async fn clear(app: &mut App, op_tx: &mpsc::Sender<AgentOp>) {
    let reset_sent = start_new_session(app, op_tx).await;
    outcome(
        app,
        reset_sent,
        if reset_sent {
            "Conversation cleared."
        } else {
            "The local view was cleared, but the agent is unavailable."
        },
    );
}

/// `/retry`: ask the agent to run the conversation's last question again
/// from scratch. The agent answers with a turn like any other (or an error
/// when there is nothing to retry), so the stream starts here, as it does
/// for a message.
pub(crate) async fn retry(app: &mut App, op_tx: &mpsc::Sender<AgentOp>) {
    sys_msg(app, "Running the last question again from scratch.");
    app.start_stream();
    // Nothing to retry before the first turn: no id is reserved for it.
    let session_id = app.conversation_id();
    if op_tx.send(AgentOp::Retry { session_id }).await.is_err() {
        app.finish_stream();
        error_msg(
            app,
            "Retry could not start a turn because the agent is unavailable.",
        );
    }
}

/// Drop the TUI's conversation and session id and reset the agent, as
/// `/clear` does; the next message reserves a new id. Returns whether the
/// agent took the reset.
async fn start_new_session(app: &mut App, op_tx: &mpsc::Sender<AgentOp>) -> bool {
    // A reset invalidates conversation-scoped replies, but model/config
    // rebuilds are authoritative process settings and may already be queued in
    // the agent. Keep those receivers live so their eventual result updates
    // the TUI instead of silently diverging after `/clear`.
    if app.pending_reply.pending.is_some() && app.config_change_blocker().is_none() {
        app.invalidate_pending_agent_reply();
    }
    if app.turn.is_streaming {
        app.turn.suppress_agent_events_until_session_cleared = true;
    }
    // NewSession is an agent-level reset barrier: while busy it cancels the
    // active work and purges deferred chats before clearing history. One op
    // keeps `/clear` atomic and avoids a Cancel/NewSession ordering race.
    let reset_sent = op_tx.send(AgentOp::NewSession).await.is_ok();
    let had_profile = app.settings.session_profile.is_some();
    app.clear_conversation_view();
    app.session_id = None;
    if reset_sent {
        super::profile::after_boundary(app, op_tx, had_profile).await;
    } else {
        app.turn.suppress_agent_events_until_session_cleared = false;
        app.finish_stream();
    }
    reset_sent
}

/// The last response as `/copy` hands it to the clipboard: model text with
/// terminal controls, bidi overrides and zero-width characters stripped, so
/// a paste into a shell cannot carry an escape sequence the TUI never showed.
pub(crate) fn clipboard_text(app: &App) -> String {
    sanitize_text(&app.conversation.last_response).into_owned()
}

pub(crate) fn copy(app: &mut App) {
    if app.conversation.last_response.is_empty() {
        sys_msg(app, "Nothing to copy yet.");
    } else {
        let text = clipboard_text(app);
        let chars = text.chars().count();
        match copy_to_clipboard(&text) {
            Ok(()) => sys_msg(
                app,
                format!("Copied last response to clipboard ({chars} chars)."),
            ),
            Err(e) => error_msg(app, format!("Copy failed: {e}")),
        }
    }
}

/// `/resume` (§10; `/session` and `/sessions` are its aliases): the
/// sessions sheet; `/resume <id>` loads that session. The old sub-commands
/// (`list`, `load <id>`, `delete <id>`) still work.
pub(crate) async fn resume(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    arg: &str,
) {
    let (sub, sub_arg) = command_parts(arg);
    let subcommand = sub.to_ascii_lowercase();

    match subcommand.as_str() {
        "" => {
            // Open interactive session picker. Loading the list is
            // fast (file metadata only) so we block the slash command
            // briefly rather than splitting load + render.
            let list = app.settings.capabilities.memory.list_sessions(50).await;
            app.panel = ActivePanel::Session(panels::SessionsSheet::new(list));
        }
        "list" => {
            let sessions_list = app.settings.capabilities.memory.list_sessions(20).await;
            app.panel = ActivePanel::Session(panels::SessionsSheet::new(sessions_list));
        }
        "load" => {
            if sub_arg.is_empty() {
                error_msg(app, "Usage: /resume <id>");
            } else {
                pending_reply::start_session_load(app, op_tx, pending_tx, sub_arg.to_string())
                    .await;
            }
        }
        "delete" => {
            if sub_arg.is_empty() {
                error_msg(app, "Usage: /resume delete <id>");
            } else {
                ask_to_delete(app, sub_arg).await;
            }
        }
        // One word: a session's id.
        _ if sub_arg.is_empty() => {
            pending_reply::start_session_load(app, op_tx, pending_tx, sub.to_string()).await;
        }
        _ => error_msg(
            app,
            format!("Unknown resume argument: {arg}. Use /resume [id] or /resume delete <id>."),
        ),
    }
}

/// `/resume delete <id>`: a destructive action always asks first (§9.11).
/// The question card names the session and its title; `enter` deletes it
/// (`delete_session`), `esc` keeps it.
async fn ask_to_delete(app: &mut App, session_id: &str) {
    let title = app
        .settings
        .capabilities
        .memory
        .list_sessions(usize::MAX)
        .await
        .into_iter()
        .find(|session| session.id == session_id)
        .and_then(|session| session.title)
        .map(|title| title.trim().to_string())
        .unwrap_or_default();
    app.confirmation = Some(crate::app::Confirmation {
        question: agent::present::delete_session(session_id),
        detail: title,
        action: crate::app::question::Confirmed::DeleteSession(session_id.to_string()),
    });
}

/// Delete a saved session through the bundle's session memory — its
/// transcript and its workspace directory — and report the outcome. Shared by
/// `/session delete <id>` and the picker's `d` key; an open picker drops the
/// row only once the session is gone.
///
/// The agent loads and saves a session by id on every turn. The active
/// session is therefore refused while a turn or a session-scoped reply is in
/// flight (its save would bring it back), and deleting it when idle starts a
/// new session exactly as `/clear` does (the next message would recreate it).
/// The session a `/resume` is loading is refused the same way: the load would
/// find it gone, or the next turn would bring it back.
pub(crate) async fn delete_session(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, session_id: &str) {
    let active = app.session_id.as_deref() == Some(session_id);
    if app.session_being_loaded(session_id) {
        sys_msg(
            app,
            format!("Session {session_id} is being loaded; delete it once it has loaded."),
        );
        return;
    }
    if active && app.session_in_use() {
        sys_msg(
            app,
            format!("Session {session_id} is in use; finish or cancel the turn first."),
        );
        return;
    }
    let result = app
        .settings
        .capabilities
        .memory
        .delete_session(session_id)
        .await;
    if result.is_ok() {
        if let ActivePanel::Session(panel) = &mut app.panel {
            panel.remove_session(session_id);
        }
    }
    match result {
        Ok(true) if active => {
            let (ok, message) = if start_new_session(app, op_tx).await {
                (
                    true,
                    format!("Session deleted: {session_id}. Started a new conversation."),
                )
            } else {
                (
                    false,
                    format!(
                        "Session deleted: {session_id}. The local view was cleared, but the agent is unavailable."
                    ),
                )
            };
            outcome(app, ok, message);
        }
        Ok(true) => sys_msg(app, format!("Session deleted: {session_id}")),
        Ok(false) => sys_msg(app, format!("Session not found: {session_id}")),
        Err(e) => error_msg(app, format!("Delete failed: {e}")),
    }
}

pub(crate) fn copy_to_clipboard(text: &str) -> Result<(), String> {
    // Verify the clipboard is reachable on the calling thread so /copy
    // can report an error synchronously, then hand off ownership to a
    // detached thread. On X11, dropping the Clipboard releases the
    // selection — `SetExtLinux::wait()` keeps the holder alive until
    // another app (or the clipboard manager) takes the selection.
    arboard::Clipboard::new().map_err(|e| e.to_string())?;

    let text = text.to_owned();
    std::thread::spawn(move || {
        let Ok(mut cb) = arboard::Clipboard::new() else {
            return;
        };

        #[cfg(target_os = "linux")]
        {
            use arboard::SetExtLinux;
            let _ = cb.set().wait().text(text);
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = cb.set_text(text);
        }
    });
    Ok(())
}
