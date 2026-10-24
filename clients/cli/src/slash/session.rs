//! `/resume`, `/clear`, `/archive`, `/copy`, `/retry`, `/title`.

use agent::commands::plan;
use agent::AgentOp;
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::pending_reply::{self, PendingReplySender};
use crate::panels::{self, ActivePanel};
use crate::sanitize::sanitize_text;

use super::feedback::{error_msg, outcome, sys_msg};

pub(crate) async fn clear(app: &mut App, op_tx: &mpsc::Sender<AgentOp>) {
    let reset_sent = start_new_session(app, op_tx).await;
    outcome(
        app,
        reset_sent,
        if reset_sent {
            agent::present::CONVERSATION_CLEARED
        } else {
            agent::present::CLEARED_AGENT_GONE
        },
    );
}

/// `ctrl+k`: the palette, with the recent sessions that are not archived.
pub(crate) async fn open_palette(app: &mut App) {
    let memory = std::sync::Arc::clone(&app.settings.capabilities.memory);
    let sessions =
        agent::sessions::listed(memory.as_ref(), panels::palette::RECENT_SESSIONS, false).await;
    app.open_palette(&sessions);
}

/// `/archive`: put this session away and start a new one, as `/clear` does
/// (the archived conversation is kept: `/resume --archived` finds it). The
/// words and the refusals are the SDK's (`agent::sessions`). Returns whether
/// a new conversation was started, so the screen is cleared.
pub(crate) async fn archive(app: &mut App, op_tx: &mpsc::Sender<AgentOp>) -> bool {
    let memory = std::sync::Arc::clone(&app.settings.capabilities.memory);
    let session_id = app.session_id.clone();
    let in_use = app.session_in_use();
    let archived =
        agent::sessions::archive_current(memory.as_ref(), session_id.as_deref(), in_use).await;
    match archived {
        agent::sessions::Outcome::Archived(said) => {
            let started = start_new_session(app, op_tx).await;
            let (ok, message) = if started {
                (true, format!("{said}. Started a new conversation."))
            } else {
                (
                    false,
                    format!("{said}. The local view was cleared, but the agent is unavailable."),
                )
            };
            outcome(app, ok, message);
            true
        }
        agent::sessions::Outcome::Failed(said) => {
            error_msg(app, said);
            false
        }
        other => {
            sys_msg(app, other.words());
            false
        }
    }
}

/// `/title <words>`: name this session; the list `/resume` opens shows the
/// name from then on. The words and the outcome are the SDK's
/// (`agent::title`).
pub(crate) async fn title(app: &mut App, arg: &str) {
    let memory = std::sync::Arc::clone(&app.settings.capabilities.memory);
    let session_id = app.session_id.clone();
    match agent::title::set(memory.as_ref(), session_id.as_deref(), arg).await {
        Ok(said) => sys_msg(app, said),
        Err(why) => error_msg(app, why),
    }
}

/// `/retry`: ask the agent to run the conversation's last question again
/// from scratch. The agent answers with a turn like any other (or an error
/// when there is nothing to retry), so the stream starts here, as it does
/// for a message.
pub(crate) async fn retry(app: &mut App, op_tx: &mpsc::Sender<AgentOp>) {
    sys_msg(app, agent::present::RETRYING);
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
    sanitize_text(&app.conversation.transcript.last_response).into_owned()
}

pub(crate) fn copy(app: &mut App) {
    if app.conversation.transcript.last_response.is_empty() {
        sys_msg(app, agent::present::NOTHING_TO_COPY);
    } else {
        let text = clipboard_text(app);
        let chars = text.chars().count();
        match copy_to_clipboard(&text) {
            Ok(()) => sys_msg(app, agent::present::copied_last_response(chars)),
            Err(e) => error_msg(app, agent::present::copy_failed(&e)),
        }
    }
}

/// `/resume` (§10; `/session` and `/sessions` are its aliases): the
/// sessions sheet, the pinned ones first and archived sessions left out;
/// `/resume --archived` lists those alone, and loading one restores it.
/// `/resume <id>` loads that session. The old sub-commands (`list`,
/// `load <id>`, `delete <id>`) still work.
pub(crate) async fn resume(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    arg: &str,
) {
    match plan::resume(arg) {
        plan::Resume::Pick { limit } => {
            // Open interactive session picker. Loading the list is
            // fast (file metadata only) so we block the slash command
            // briefly rather than splitting load + render.
            let memory = std::sync::Arc::clone(&app.settings.capabilities.memory);
            let list = agent::sessions::pinned_first(memory.as_ref(), limit).await;
            app.panel = ActivePanel::Session(panels::SessionsSheet::new(list));
        }
        plan::Resume::PickArchived { limit } => {
            let memory = std::sync::Arc::clone(&app.settings.capabilities.memory);
            let list = agent::sessions::listed(memory.as_ref(), limit, true).await;
            app.panel = ActivePanel::Session(panels::SessionsSheet::archived(list));
        }
        plan::Resume::Load(id) => {
            pending_reply::start_session_load(app, op_tx, pending_tx, id).await;
        }
        plan::Resume::Delete(id) => ask_to_delete(app, &id).await,
        plan::Resume::Usage(words) => error_msg(app, words),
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
    let memory = std::sync::Arc::clone(&app.settings.capabilities.memory);
    let in_use = active && app.session_in_use();
    // Where it ran, for its worktree if it had one (read before it is gone).
    let folder = memory
        .session_meta(session_id)
        .await
        .map(|meta| std::path::PathBuf::from(meta.cwd));
    let deleted = agent::sessions::delete(memory.as_ref(), session_id, in_use).await;
    let was_deleted = matches!(deleted, agent::sessions::Outcome::Deleted(_));
    if was_deleted {
        if let ActivePanel::Session(panel) = &mut app.panel {
            panel.remove_session(session_id);
        }
    }
    match deleted {
        agent::sessions::Outcome::Deleted(_) if active => {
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
        agent::sessions::Outcome::Failed(said) => error_msg(app, said),
        other => sys_msg(app, other.words()),
    }
    if let (true, Some(folder)) = (was_deleted, folder) {
        leave_worktree(app, session_id, &folder).await;
    }
}

/// A session that ran in a worktree of its own is deleted: the worktree goes
/// with it by the rule every frontend shares (`agent::worktree`). A clean one
/// is removed without a word, the branch kept; one this terminal is in, or
/// another saved session works in, stays and says so; one with files not
/// committed asks, in the card's words (`enter` deletes it, `esc` keeps it).
async fn leave_worktree(app: &mut App, session_id: &str, folder: &std::path::Path) {
    use agent::worktree::{discard, of_cwd, plan, used_elsewhere, Outcome, Plan};
    let Some((workspace, name)) = of_cwd(folder) else {
        return;
    };
    let memory = std::sync::Arc::clone(&app.settings.capabilities.memory);
    // This terminal works in it when its own folder is in it.
    let here = std::env::current_dir()
        .ok()
        .and_then(|cwd| of_cwd(&cwd))
        .is_some_and(|(owner, found)| found == name && owner == workspace);
    let in_use = here || used_elsewhere(memory.as_ref(), &workspace, &name, &[]).await;
    let (planned_in, planned_name) = (workspace.clone(), name.clone());
    let planned =
        tokio::task::spawn_blocking(move || plan(&planned_in, &planned_name, in_use)).await;
    match planned {
        Ok(Plan::Remove | Plan::Gone) => {
            let done =
                tokio::task::spawn_blocking(move || discard(&workspace, &name, false, false)).await;
            if let Ok(done) = done {
                say_worktree(app, &done);
            }
        }
        Ok(Plan::Ask(changes)) => {
            app.confirmation = Some(crate::app::Confirmation {
                question: agent::present::worktree_delete_question(session_id),
                detail: agent::present::worktree_uncommitted(&changes),
                action: crate::app::question::Confirmed::RemoveWorktree { workspace, name },
            });
        }
        Ok(Plan::InUse) => say_worktree(app, &Outcome::InUse),
        Ok(Plan::Failed(refusal)) => say_worktree(app, &Outcome::Failed(refusal)),
        Err(failed) => error_msg(app, failed.to_string()),
    }
}

/// The answer was `enter`: the worktree goes with its uncommitted files, the
/// branch stays.
pub(crate) async fn remove_worktree(app: &mut App, workspace: std::path::PathBuf, name: String) {
    let done = tokio::task::spawn_blocking(move || {
        agent::worktree::discard(&workspace, &name, true, true)
    })
    .await;
    if let Ok(done) = done {
        say_worktree(app, &done);
    }
}

fn say_worktree(app: &mut App, outcome: &agent::worktree::Outcome) {
    match (outcome, outcome.words()) {
        (agent::worktree::Outcome::Failed(_), Some(words)) => error_msg(app, words),
        (_, Some(words)) => sys_msg(app, words),
        (_, None) => {}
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
