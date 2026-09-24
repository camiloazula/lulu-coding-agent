//! `/session`, `/clear`, `/copy`.

use engine::EngineOp;
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::pending_reply::{self, PendingReplySender};
use crate::panels::{self, ActivePanel, CommandResultTone};
use crate::sanitize::sanitize_text;

use super::{command_output, command_parts};

pub(crate) async fn clear(app: &mut App, op_tx: &mpsc::Sender<EngineOp>) {
    // A reset invalidates conversation-scoped replies, but model/config
    // rebuilds are authoritative process settings and may already be queued in
    // the engine. Keep those receivers live so their eventual result updates
    // the TUI instead of silently diverging after `/clear`.
    if app.pending_reply.pending.is_some() && app.config_change_blocker().is_none() {
        app.invalidate_pending_engine_reply();
    }
    if app.turn.is_streaming {
        app.turn.suppress_engine_events_until_session_cleared = true;
    }
    // NewSession is an engine-level reset barrier: while busy it cancels the
    // active work and purges deferred chats before clearing history. One op
    // keeps `/clear` atomic and avoids a Cancel/NewSession ordering race.
    let reset_sent = op_tx.send(EngineOp::NewSession).await.is_ok();
    app.clear_conversation_view();
    app.session_id = None;
    if !reset_sent {
        app.turn.suppress_engine_events_until_session_cleared = false;
        app.finish_stream();
    }
    command_output(
        app,
        "clear",
        None,
        if reset_sent {
            CommandResultTone::Success
        } else {
            CommandResultTone::Error
        },
        if reset_sent {
            "Conversation cleared."
        } else {
            "The local view was cleared, but the engine is unavailable."
        },
    );
}

/// The last response as `/copy` hands it to the clipboard: model text with
/// terminal controls, bidi overrides and zero-width characters stripped, so
/// a paste into a shell cannot carry an escape sequence the TUI never showed.
pub(crate) fn clipboard_text(app: &App) -> String {
    sanitize_text(&app.conversation.last_response).into_owned()
}

pub(crate) fn copy(app: &mut App) {
    if app.conversation.last_response.is_empty() {
        command_output(
            app,
            "copy",
            None,
            CommandResultTone::Warning,
            "Nothing to copy yet.",
        );
    } else {
        let text = clipboard_text(app);
        let chars = text.chars().count();
        match copy_to_clipboard(&text) {
            Ok(()) => command_output(
                app,
                "copy",
                None,
                CommandResultTone::Success,
                format!("Copied last response to clipboard ({chars} chars)."),
            ),
            Err(e) => command_output(
                app,
                "copy",
                None,
                CommandResultTone::Error,
                format!("Copy failed: {e}"),
            ),
        }
    }
}

pub(crate) async fn session(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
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
            app.panel = ActivePanel::Session(panels::SessionPanel::new(list));
        }
        "list" => {
            let sessions_list = app.settings.capabilities.memory.list_sessions(20).await;
            app.panel = ActivePanel::Session(panels::SessionPanel::new(sessions_list));
        }
        "load" => {
            if sub_arg.is_empty() {
                command_output(
                    app,
                    "session",
                    Some("load"),
                    CommandResultTone::Error,
                    "Usage: /session load <id>",
                );
            } else {
                pending_reply::start_session_load(app, op_tx, pending_tx, sub_arg.to_string())
                    .await;
            }
        }
        "delete" => {
            if sub_arg.is_empty() {
                command_output(
                    app,
                    "session",
                    Some("delete"),
                    CommandResultTone::Error,
                    "Usage: /session delete <id>",
                );
            } else {
                delete_session(app, sub_arg).await;
            }
        }
        _ => command_output(
            app,
            "session",
            Some(sub),
            CommandResultTone::Error,
            format!("Unknown session sub-command: {sub}. Use list | load <id> | delete <id>."),
        ),
    }
}

/// Delete a saved session through the bundle's session memory — its
/// transcript and its workspace directory — and report the outcome. Shared by
/// `/session delete <id>` and the picker's `d` key.
pub(crate) async fn delete_session(app: &mut App, session_id: &str) {
    let result = app
        .settings
        .capabilities
        .memory
        .delete_session(session_id)
        .await;
    match result {
        Ok(true) => command_output(
            app,
            "session",
            Some(session_id),
            CommandResultTone::Success,
            format!("Session deleted: {session_id}"),
        ),
        Ok(false) => command_output(
            app,
            "session",
            Some(session_id),
            CommandResultTone::Warning,
            format!("Session not found: {session_id}"),
        ),
        Err(e) => command_output(
            app,
            "session",
            Some(session_id),
            CommandResultTone::Error,
            format!("Delete failed: {e}"),
        ),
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
