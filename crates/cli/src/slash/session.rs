//! `/session`, `/clear`, `/copy`.

use engine::EngineOp;
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::pending_reply::{self, PendingReplySender};
use crate::panels::{self, ActivePanel};

use super::sys_msg;

pub(crate) async fn clear(app: &mut App, op_tx: &mpsc::Sender<EngineOp>) {
    if app.pending_engine_reply.is_some() {
        app.invalidate_pending_engine_reply();
    }
    if app.is_streaming {
        app.suppress_engine_events_until_session_cleared = true;
        op_tx.send(EngineOp::Cancel).await.ok();
    }
    op_tx.send(EngineOp::NewSession).await.ok();
    app.clear_conversation_view();
    app.session_id = None;
    sys_msg(app, "Conversation cleared.");
}

pub(crate) fn copy(app: &mut App) {
    if app.last_response.is_empty() {
        sys_msg(app, "Nothing to copy yet.");
    } else {
        let chars = app.last_response.chars().count();
        match copy_to_clipboard(&app.last_response) {
            Ok(()) => sys_msg(
                app,
                format!("Copied last response to clipboard ({chars} chars)."),
            ),
            Err(e) => sys_msg(app, format!("Copy failed: {e}")),
        }
    }
}

pub(crate) async fn session(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    pending_tx: &PendingReplySender,
    arg: &str,
) {
    let mut sub_iter = arg.splitn(2, ' ');
    let sub = sub_iter.next().unwrap_or("");
    let sub_arg = sub_iter.next().unwrap_or("").trim();

    match sub {
        "" => {
            // Open interactive session picker. Loading the list is
            // fast (file metadata only) so we block the slash command
            // briefly rather than splitting load + render.
            let list = sessions::list_sessions(50).await;
            app.panel = ActivePanel::Session(panels::SessionPanel::new(list));
        }
        "list" => {
            let sessions_list = sessions::list_sessions(20).await;
            if sessions_list.is_empty() {
                sys_msg(
                    app,
                    format!(
                        "No saved sessions yet.\nCurrent: {}",
                        app.session_id.as_deref().unwrap_or("(none)")
                    ),
                );
            } else {
                use std::fmt::Write as _;
                let mut out = String::from("Recent sessions:\n");
                for s in &sessions_list {
                    let marker = if Some(&s.id) == app.session_id.as_ref() {
                        "•"
                    } else {
                        " "
                    };
                    let _ = writeln!(
                        out,
                        "{marker} {}  ({} turns, {})\n     model: {}\n     cwd:   {}",
                        s.id,
                        s.turns,
                        &s.timestamp[..s.timestamp.len().min(19)],
                        s.model,
                        s.cwd
                    );
                }
                out.push_str("\nUse '/session load <id>' or '/session delete <id>'.");
                sys_msg(app, out);
            }
        }
        "load" => {
            if sub_arg.is_empty() {
                sys_msg(app, "Usage: /session load <id>");
            } else {
                pending_reply::start_session_load(app, op_tx, pending_tx, sub_arg.to_string())
                    .await;
            }
        }
        "delete" => {
            if sub_arg.is_empty() {
                sys_msg(app, "Usage: /session delete <id>");
            } else {
                match sessions::delete_session(sub_arg).await {
                    Ok(true) => sys_msg(app, format!("Session deleted: {sub_arg}")),
                    Ok(false) => sys_msg(app, format!("Session not found: {sub_arg}")),
                    Err(e) => sys_msg(app, format!("Delete failed: {e}")),
                }
            }
        }
        _ => sys_msg(
            app,
            format!("Unknown session sub-command: {sub}. Use list | load <id> | delete <id>."),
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
