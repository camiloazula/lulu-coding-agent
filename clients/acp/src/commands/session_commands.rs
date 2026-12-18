//! The commands about the saved sessions and the thread's place among them:
//! `/resume` (the list, a load, a delete the editor confirms) and
//! `/archive`, and what a delete leaves behind (a worktree).

use agent::commands::plan;
use agent::present::{self};

use super::super::{
    markdown_table, AcpState, Content, ContentBlock, PermissionOption, PermissionOptionKind,
    RequestPermissionOutcome, RequestPermissionRequest, Result, SessionUpdate, TextContent,
    ToolCallContent, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields, ToolKind,
};
use super::builtins::command_failure;
use super::{Answering, CommandReply, FollowUp};

/// `/resume`: the table, a load, or a delete the editor confirms first
/// (§9.11). A thread that moved runs in a conversation at the configured
/// default now: a loaded one, or a fresh one after a delete; its commands
/// follow the configured profile.
pub(super) async fn resume_reply(answering: &Answering<'_>, arg: &str) -> Result<CommandReply> {
    let state = answering.state;
    let (text, reset) = match resume_command(state, arg).await {
        Resume::Done(text, reset) => (text, reset),
        // Every destructive action asks (§9.11).
        Resume::ConfirmDelete(id) => {
            if confirm_delete(answering, &id).await? {
                // Where it ran, read before it is gone.
                let ran_in = state
                    .memory
                    .session_meta(&id)
                    .await
                    .map(|meta| std::path::PathBuf::from(meta.cwd));
                let (mut text, reset, deleted) = delete_session(state, &id).await;
                if let (true, Some(ran_in)) = (deleted, ran_in) {
                    if let Some(said) = leave_worktree(answering, &id, &ran_in).await {
                        text = format!("{text}\n\n{said}");
                    }
                }
                (text, reset)
            } else {
                (String::new(), false)
            }
        }
    };
    let reply = CommandReply {
        text: (!text.is_empty()).then_some(text),
        then: Vec::new(),
    };
    Ok(if reset {
        reply.followed_by(MOVED)
    } else {
        reply
    })
}

/// What follows a command that moved the thread to another conversation:
/// the new one's mode, then its commands.
pub(super) const MOVED: &[FollowUp] = &[FollowUp::Moved, FollowUp::Mode, FollowUp::Commands];

/// `/resume` (aliases `/session`, `/sessions`): `list` (or nothing),
/// `load <id>` (or the id alone, as the TUI's `/resume <id>`), or
/// `delete <id>`, which asks first: the caller confirms, then
/// [`Self::delete_session`]. A finished command's text says whether the
/// active thread now runs in a conversation reset to the configured
/// defaults (a load), so the caller can tell the editor its mode.
pub(crate) async fn resume_command(state: &AcpState, arg: &str) -> Resume {
    // What `/resume` takes is read once for every frontend; the table is
    // ACP's own, so the picker's limit is not used.
    match plan::resume(arg) {
        // Archived sessions are left out; `--archived` lists those alone.
        plan::Resume::Pick { .. } => session_list(state, false).await,
        plan::Resume::PickArchived { .. } => session_list(state, true).await,
        plan::Resume::Load(id) => load_session(state, &id).await,
        plan::Resume::Delete(id) => Resume::ConfirmDelete(id),
        plan::Resume::Usage(words) => Resume::Done(command_failure(words), false),
    }
}

/// The table `/resume list` answers with: the saved sessions, the pinned
/// ones first and marked `pinned`, or with `archived` the archived ones
/// alone, each marked `archived`. The `State` column appears when a row
/// has a mark.
async fn session_list(state: &AcpState, archived: bool) -> Resume {
    let sessions = if archived {
        agent::sessions::listed(state.memory.as_ref(), 20, true).await
    } else {
        agent::sessions::pinned_first(state.memory.as_ref(), 20).await
    };
    if sessions.is_empty() {
        let none = if archived {
            "No archived sessions found."
        } else {
            "No saved sessions found."
        };
        return Resume::Done(none.to_string(), false);
    }
    let marked = archived || sessions.iter().any(|session| session.pinned.is_some());
    let rows = sessions
        .into_iter()
        .map(|session| {
            let state = if session.archived {
                "archived"
            } else if session.pinned.is_some() {
                "pinned"
            } else {
                ""
            };
            vec![
                session.id,
                session.turns.to_string(),
                session.timestamp,
                session.model,
                state.to_string(),
            ]
        })
        .collect::<Vec<_>>();
    let (headers, rows): (&[&str], _) = if marked {
        (&["Session", "Turns", "Saved", "Model", "State"], rows)
    } else {
        (
            &["Session", "Turns", "Saved", "Model"],
            rows.into_iter().map(|row| row[..4].to_vec()).collect(),
        )
    };
    Resume::Done(markdown_table(headers, &rows), false)
}

/// `/archive`: put the thread's conversation away and continue the thread
/// in a new one (the thread keeps its id, as after `/clear`; the archived
/// conversation is kept, so the next prompt does not write over it).
/// A thread that moved is followed by its new conversation's mode and
/// commands.
pub(crate) async fn archive_command(state: &AcpState, conversation: &str) -> CommandReply {
    // `/archive` is itself a prompt and holds the lock every turn takes,
    // so no turn runs in the conversation.
    let archived =
        agent::sessions::archive_current(state.memory.as_ref(), Some(conversation), false).await;
    match archived {
        agent::sessions::SessionChange::Archived(said) => {
            let (text, moved) = move_thread_on(state, conversation, &said).await;
            let reply = CommandReply::said(text);
            if moved {
                reply.followed_by(MOVED)
            } else {
                reply
            }
        }
        agent::sessions::SessionChange::Failed(said) => CommandReply::said(command_failure(said)),
        other => CommandReply::said(other.words().to_string()),
    }
}

/// Point the active thread at the saved session `id`; an archived one is
/// restored by it.
async fn load_session(state: &AcpState, id: &str) -> Resume {
    match state.load_agent_session(id).await {
        Ok(restored) => {
            // The load resets the conversation it opens, not the one the
            // thread leaves: its state would
            // stay for the agent's life, so its boundary runs now. No
            // turn runs in it: `/session` is itself a prompt and holds the
            // lock every turn takes.
            if let Some(left) = state.switch_conversation(id) {
                if let Err(error) = state.reset_agent_session(&left).await {
                    tracing::warn!(%error, session = %left, "could not end the conversation left");
                }
            }
            let mut loaded = format!("Session loaded: `{id}`. {}", present::SAVED_KEEPS);
            if let Some(restored) = restored {
                loaded.push_str("\n\n");
                loaded.push_str(&restored);
            }
            Resume::Done(loaded, true)
        }
        Err(error) => Resume::Done(
            command_failure(format!("Session load failed: {error}")),
            false,
        ),
    }
}

/// Ask the editor before deleting session `id`, as the TUI's
/// confirmation does (§9.11, `⊘ Delete session 3fa2c1?`): a permission
/// request with `Delete` and `Keep`. Only `Delete` deletes; `Keep`, a
/// cancel or any other answer keeps it.
async fn confirm_delete(answering: &Answering<'_>, id: &str) -> Result<bool> {
    ask_to_delete(
        answering,
        format!("{}?", present::delete_session(id)),
        None,
        "Delete",
    )
    .await
}

/// Ask the editor `question` before something is deleted: a permission
/// request with `yes` and `Keep`, and `detail` (what would be lost) as the
/// question's content when there is some. Only `yes` goes ahead; `Keep`, a
/// cancel or any other answer keeps it.
pub(super) async fn ask_to_delete(
    answering: &Answering<'_>,
    question: String,
    detail: Option<String>,
    yes: &str,
) -> Result<bool> {
    let (state, cx, session_id) = (answering.state, answering.cx, answering.session_id);
    let call_id = state.next_tool_call_id("delete");
    let mut fields = ToolCallUpdateFields::new()
        .title(question)
        .kind(ToolKind::Delete)
        .status(ToolCallStatus::Pending);
    if let Some(detail) = detail {
        fields = fields.content(vec![ToolCallContent::Content(Content::new(
            ContentBlock::Text(TextContent::new(detail)),
        ))]);
    }
    let question = ToolCallUpdate::new(call_id.clone(), fields);
    let options = vec![
        PermissionOption::new(DELETE, yes.to_string(), PermissionOptionKind::AllowOnce),
        PermissionOption::new(KEEP, "Keep", PermissionOptionKind::RejectOnce),
    ];
    let answer = cx
        .send_request(RequestPermissionRequest::new(
            session_id.clone(),
            question,
            options,
        ))
        .block_task()
        .await;
    let answer = match answer {
        Ok(answer) => answer,
        Err(error) => {
            // The editor failed the question: its entry must not stay
            // pending either. Best effort; the error is what is returned.
            let _ = state.chunk(
                cx,
                session_id,
                SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                    call_id,
                    ToolCallUpdateFields::new().status(ToolCallStatus::Failed),
                )),
            );
            return Err(error);
        }
    };
    let delete = matches!(
        answer.outcome,
        RequestPermissionOutcome::Selected(choice) if choice.option_id.0.as_ref() == DELETE
    );
    // Settle the question's call, so the editor's entry does not stay
    // pending: done on `Delete`, failed on `Keep` or a cancel, as a
    // denied call is.
    let status = if delete {
        ToolCallStatus::Completed
    } else {
        ToolCallStatus::Failed
    };
    state.chunk(
        cx,
        session_id,
        SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            call_id,
            ToolCallUpdateFields::new().status(status),
        )),
    )?;
    Ok(delete)
}

/// Delete session `id`, confirmed. Returns the text, whether the
/// active thread moved to a fresh conversation (it was the one
/// deleted), and whether the session was deleted at all.
pub(crate) async fn delete_session(state: &AcpState, id: &str) -> (String, bool, bool) {
    match state.memory.delete_session(id).await {
        Ok(true) if id == state.active_conversation() => {
            let (text, moved) = replace_active_conversation(state, id).await;
            (text, moved, true)
        }
        Ok(true) => (format!("Session deleted: `{id}`."), false, true),
        Ok(false) => (
            command_failure(format!("Session not found: `{id}`.")),
            false,
            false,
        ),
        // Another lulu process writes it: left alone, and said so.
        Err(agent::capabilities_core::MemoryError::Busy(_)) => (
            command_failure(present::session_open_elsewhere().to_string()),
            false,
            false,
        ),
        Err(error) => (
            command_failure(format!("Session delete failed: {error}")),
            false,
            false,
        ),
    }
}

/// A deleted session `id` ran in `ran_in`: when that is a worktree of its
/// own, leave it by the rule every frontend shares (`agent::worktree`).
/// Returns what is to be said, when something is. A clean worktree is
/// removed without a word; one with files not committed asks the editor
/// (the files are the question's content); one this server or another saved
/// session works in stays and says so.
///
/// This server works in a worktree when a folder it holds is in it: the
/// agent's workspace folders and the folder of each thread an editor
/// opened, the active thread's among them (a deleted active session leaves
/// it continuing in a fresh conversation in the same folder).
///
/// The session is deleted already, so a question the editor fails to
/// answer is a `Keep`: the worktree stays and the command goes on.
async fn leave_worktree(
    answering: &Answering<'_>,
    id: &str,
    ran_in: &std::path::Path,
) -> Option<String> {
    let state = answering.state;
    use agent::worktree::{
        discard, leaving, Discard, LeaveOutcome, Leaving, Plan, WorktreeRefusal,
    };
    let Leaving {
        workspace,
        name,
        plan,
    } = leaving(state.memory.as_ref(), ran_in, &state.working_folders()).await?;
    let outcome = match plan {
        Plan::Remove | Plan::Gone => {
            tokio::task::spawn_blocking(move || discard(&workspace, &name, Discard::Clean)).await
        }
        Plan::Ask(changes) => {
            let asked = ask_to_delete(
                answering,
                present::worktree_delete_question(id),
                Some(present::worktree_uncommitted(&changes)),
                "Remove",
            )
            .await;
            match asked {
                Ok(true) => {}
                Ok(false) => return None,
                Err(error) => {
                    tracing::warn!(%error, "the worktree question failed; the worktree is kept");
                    return None;
                }
            }
            tokio::task::spawn_blocking(move || discard(&workspace, &name, Discard::Asked)).await
        }
        Plan::InUse => Ok(LeaveOutcome::InUse),
        Plan::Failed(refusal) => Ok(LeaveOutcome::Failed(refusal)),
    };
    let done = outcome
        .unwrap_or_else(|failed| LeaveOutcome::Failed(WorktreeRefusal::Failed(failed.to_string())));
    match done {
        LeaveOutcome::Failed(_) => done.words().map(command_failure),
        _ => done.words(),
    }
}

/// After the active thread's conversation `deleted` is gone, point the
/// thread at a fresh one: every turn saves under the id it names, so the
/// next prompt would otherwise recreate the deleted session. The agent's
/// session boundary for `deleted` drops the capability state kept under
/// it; other threads keep theirs. Returns the text and whether the
/// thread moved.
///
/// No turn can be running in the deleted conversation here. `/session`
/// is itself a prompt, so it holds the `prompt` lock that serializes
/// every turn, and the agent saves a turn before the terminal event that
/// releases that lock.
async fn replace_active_conversation(state: &AcpState, deleted: &str) -> (String, bool) {
    move_thread_on(state, deleted, &format!("Session deleted: `{deleted}`")).await
}

/// End the active thread's conversation `left` (its session boundary
/// drops the capability state kept under it; other threads keep theirs)
/// and continue the thread in a fresh one, saying `said` and where it
/// went. Returns the text and whether the thread moved. Shared by the
/// delete and the archive, which both leave `left` for good: the next
/// prompt saves under the new id, not over it.
async fn move_thread_on(state: &AcpState, left: &str, said: &str) -> (String, bool) {
    if let Err(error) = state.reset_agent_session(left).await {
        return (
            command_failure(format!("{said}, but the agent is unavailable: {error}")),
            false,
        );
    }
    let cwd = state.active_cwd().unwrap_or_default();
    let fresh = state.mint_conversation_id(&cwd).await;
    let _ = state.switch_conversation(&fresh);
    (
        format!("{said}. This thread continues in a new session: `{fresh}`."),
        true,
    )
}

/// What `/resume` came to: done, with its text and whether the thread
/// moved, or a delete to confirm first.
pub(crate) enum Resume {
    Done(String, bool),
    ConfirmDelete(String),
}

/// The delete confirmation's option ids (`docs/design/acp.md` §10).
const DELETE: &str = "delete";
const KEEP: &str = "keep";
