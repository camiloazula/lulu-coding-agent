//! Keyboard-action dispatch for the run loop, extracted from `mod.rs`.
//! `run_loop` decodes a key into a [`KeyAction`] (via `keys::press_key`)
//! and hands it here; the only control-flow signal back is
//! [`ControlFlow::Break`] on quit.

use std::io;
use std::ops::ControlFlow;

use agent::shell::Ended;
use agent::typed::QUEUE_CAP;
use agent::AgentOp;
use anyhow::Result;
use ratatui::backend::CrosstermBackend;
use tokio::sync::mpsc;

use crate::app::{App, PendingAgentReplyKind, PendingMsg};
use crate::panels::PanelAction;
use crate::runtime::terminal::InlineTerminal;
use crate::slash::{error_msg, outcome, sys_msg, SlashAction};

use super::key_events::KeyAction;
use super::pending_reply::{self, PendingReplySender};
use super::submit::{is_local_submission, submit_input};

/// Dispatch one decoded keyboard action. Returns [`ControlFlow::Break`] to
/// tell the run loop to exit (quit); [`ControlFlow::Continue`] otherwise.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
pub(crate) async fn dispatch_key_action(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    local_tx: &mpsc::UnboundedSender<Ended>,
    notice_tx: &mpsc::UnboundedSender<OperationNotice>,
    pending_tx: &PendingReplySender,
    terminal: &mut InlineTerminal<CrosstermBackend<io::Stdout>>,
    action: KeyAction,
) -> Result<ControlFlow<()>> {
    match action {
        KeyAction::Quit => {
            // Main owns the out-of-band AgentTask shutdown lane. This hint is
            // deliberately non-blocking so a saturated op queue cannot prevent
            // the run loop from returning to that owner.
            op_tx.try_send(AgentOp::Shutdown).ok();
            return Ok(ControlFlow::Break(()));
        }
        KeyAction::Cancel => {
            if let Some(kind) = app.abandon_agent_reply_wait() {
                // Messages queued for a load still follow it when it lands.
                let queued = if app.pending_reply.loading.is_some()
                    && !app.turn.pending_user_msgs.is_empty()
                {
                    " Queued messages are sent once it lands."
                } else {
                    ""
                };
                sys_msg(
                    app,
                    format!(
                        "Stopped waiting for {}; the operation is still running.{queued}",
                        kind.label()
                    ),
                );
            } else {
                op_tx.send(AgentOp::Cancel).await.ok();
            }
        }
        KeyAction::CyclePermissions => {
            // Applied at once, even mid-turn, and saved as the default.
            if let Some(notice) = app.cycle_permission_mode(op_tx).await {
                sys_msg(app, notice);
            }
        }
        KeyAction::Submit(text) => {
            // TUI-native slash actions and attachment-free `!cmd` escapes run
            // immediately. Agent-backed slash commands queue with model turns
            // so this event loop never blocks awaiting an operation deferred
            // behind the turn it still needs to render and cancel.
            // Drain the composer's image attachments whose `[Image #N]` chips
            // survive in `text` (the user kept them) into real content parts.
            let images = app.take_attachments_for(&text);
            let is_local = is_local_submission(app, &text, !images.is_empty());
            match submit_route(app, is_local) {
                // The dim row above the input confirms it; it dispatches
                // when the turn (and earlier queued messages) finish, or
                // once the load lands, under the session it loaded.
                // Queueing is sending: a shell card up is saved, and its runs
                // go with this message when it is sent (§9.18).
                SubmitRoute::Queue => {
                    app.save_shell_runs();
                    app.turn
                        .pending_user_msgs
                        .push_back(PendingMsg { text, images });
                }
                SubmitRoute::QueueFull => sys_msg(
                    app,
                    format!("Queue full ({QUEUE_CAP} messages pending) — message not queued."),
                ),
                SubmitRoute::Refuse(kind) => sys_msg(
                    app,
                    format!(
                        "Still waiting for {}; cannot start a new turn yet.",
                        kind.label()
                    ),
                ),
                SubmitRoute::Run => {
                    match submit_input(app, op_tx, local_tx, pending_tx, text, images).await {
                        SlashAction::Continue => {}
                        SlashAction::ClearScreen => {
                            terminal.clear_and_anchor_top()?;
                        }
                        SlashAction::Quit => {
                            op_tx.try_send(AgentOp::Shutdown).ok();
                            return Ok(ControlFlow::Break(()));
                        }
                    }
                }
            }
        }
        KeyAction::Notice { text, failed } => outcome(app, !failed, text),
        KeyAction::Panel(panel_action) => {
            dispatch_panel_action(app, op_tx, notice_tx, pending_tx, panel_action).await;
        }
        KeyAction::ClearScreen => {
            // Full screen wipe + viewport reset to (0,0). Done
            // here (not inside press_key) because keys.rs has
            // no terminal handle. resize_viewport at the bottom
            // of the loop will re-grow the chrome from the
            // freshly-anchored top.
            terminal.clear_and_anchor_top()?;
        }
        KeyAction::OpenPalette => {
            crate::slash::session_commands::open_palette(app).await;
        }
        KeyAction::CopyStep(text) => {
            // Scrubbed as `/copy` scrubs: the view drew no control
            // character, and the clipboard gets none.
            let text = crate::sanitize::sanitize_text(&text).into_owned();
            let notice = match crate::slash::session_commands::copy_to_clipboard(&text) {
                Ok(()) => (format!("Copied {} characters", text.chars().count()), false),
                Err(error) => (format!("Copy failed: {error}"), true),
            };
            if let Some(view) = app.detail.as_mut() {
                view.notice = Some(notice);
            }
        }
        KeyAction::RespondApproval {
            approval_id,
            answer,
        } => {
            for op in approval_ops(approval_id, answer) {
                op_tx.send(op).await.ok();
            }
        }
        KeyAction::Confirm(crate::app::question::Confirmed::DeleteSession(session_id)) => {
            crate::slash::session_commands::delete_session(app, op_tx, &session_id).await;
        }
        KeyAction::Confirm(crate::app::question::Confirmed::RemoveWorktree { workspace, name }) => {
            crate::slash::session_commands::remove_worktree(app, workspace, name).await;
        }
        KeyAction::Confirm(crate::app::question::Confirmed::RemoveSkill(removal)) => {
            crate::slash::skills_command::remove(app, op_tx, pending_tx, &removal).await;
        }
        KeyAction::Confirm(crate::app::question::Confirmed::RemovePlugin(removal)) => {
            crate::slash::plugins_command::remove(app, op_tx, pending_tx, &removal).await;
        }
        KeyAction::None => {}
    }
    Ok(ControlFlow::Continue(()))
}

/// Where a message submitted now goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubmitRoute {
    /// Sent (or, a local command, run) at once.
    Run,
    /// Queued behind the running turn or a pending `/resume` load.
    Queue,
    /// Not queued: the queue holds [`QUEUE_CAP`] already.
    QueueFull,
    /// Not sent: another agent operation must answer first.
    Refuse(PendingAgentReplyKind),
}

/// Where a message submitted now goes. A local command always runs. While a
/// turn runs it is queued; so it is while a `/resume` load is pending, to be
/// sent once the load lands, under the session it loaded, never under the
/// one the screen still names (`tui.md` §10, `/resume`).
pub(crate) fn submit_route(app: &App, is_local: bool) -> SubmitRoute {
    if is_local {
        return SubmitRoute::Run;
    }
    let loading = app.pending_reply.loading.is_some();
    if app.turn.is_streaming || loading {
        if app.turn.pending_user_msgs.len() >= QUEUE_CAP {
            SubmitRoute::QueueFull
        } else {
            SubmitRoute::Queue
        }
    } else if let Some(pending) = app.pending_reply.pending {
        SubmitRoute::Refuse(pending.kind)
    } else {
        SubmitRoute::Run
    }
}

/// What an approval's answer sends the agent: the answer, and after a deny
/// a stop (`Deny, and tell Lulu why`, §9.11): the input is the user's, and
/// their next message resumes the turn. ACP sends the same
/// (`AgentOp::answer_approval`).
fn approval_ops(approval_id: u64, answer: agent::ApprovalAnswer) -> Vec<AgentOp> {
    AgentOp::answer_approval(approval_id, answer)
}

/// Carry out a panel-driven op. `route_panel_key` already handled the panel
/// state machine (`Close`) and the post-save baseline re-seed;
/// the variants forwarded here all need run-loop work (an agent round-trip, an
/// MCP await, or a live config apply). Single source of truth for
/// what each [`PanelAction`] *does*.
///
/// Every outcome is a notice or an error (§9.9), as the typed command's: a
/// panel selection and the typed `/name value` form are the same command
/// and read the same in the transcript.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(super) async fn dispatch_panel_action(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    notice_tx: &mpsc::UnboundedSender<OperationNotice>,
    pending_tx: &PendingReplySender,
    action: PanelAction,
) {
    match action {
        // Handled in `route_panel_key` before forwarding — never reach here.
        PanelAction::None
        | PanelAction::Close
        | PanelAction::Message(_)
        | PanelAction::RunSlashCommand(_)
        | PanelAction::OpenSettings { .. }
        | PanelAction::CompleteInput(_) => {}
        PanelAction::DeleteSession(session_id) => {
            crate::slash::session_commands::delete_session(app, op_tx, &session_id).await;
        }
        PanelAction::LoadSession(session_id) => {
            // Close the panel, then dispatch the load as a pending reply. The
            // event loop remains live while the agent reads the session.
            app.panel = crate::panels::ActivePanel::None;
            pending_reply::start_session_load(app, op_tx, pending_tx, session_id).await;
        }
        PanelAction::SwapModel(model) => {
            // Activate (persist + hot-swap) but keep the model panel open — the
            // user stays on the list and the active marker moves to the new row.
            pending_reply::start_model_change(app, op_tx, pending_tx, model).await;
        }
        PanelAction::SetEffort { level } => {
            // Picking a level in the panel IS `/effort <level>`:
            // one code path, so the guards and the transcript row are
            // identical.
            app.panel = crate::panels::ActivePanel::None;
            crate::slash::permissions::set_effort(app, op_tx, &level).await;
        }
        PanelAction::SetThinking { state } => {
            // Picking a state in the panel IS `/thinking <state>`.
            app.panel = crate::panels::ActivePanel::None;
            crate::slash::permissions::set_thinking(app, op_tx, &state).await;
        }
        PanelAction::SetPermissionMode { mode } => {
            // Picking a mode in the panel IS `/permissions <mode>`.
            app.panel = crate::panels::ActivePanel::None;
            crate::slash::permissions::set_permission_mode(app, op_tx, mode).await;
        }
        PanelAction::SetProfile { profile } => {
            // Picking a profile in the panel IS `/profile <profile>`.
            app.panel = crate::panels::ActivePanel::None;
            crate::slash::profile_command::set_profile(app, op_tx, profile).await;
        }
        PanelAction::ReloadConfig => {
            // The panel just persisted a config change (api_key,
            // base_url, capability slot, …). Ship the fresh
            // `app.settings.config` to the agent so it rebuilds its
            // agent bundle — otherwise the running agent keeps
            // the stale provider client (and 401s on the next
            // turn when the user only just set the key).
            let cfg = (*app.settings.config).clone();
            let _ = pending_reply::start_config_reload(
                app,
                op_tx,
                pending_tx,
                cfg,
                None,
                None,
                Vec::new(),
            )
            .await;
        }
        PanelAction::ReloadConfigWithMessage(message) => {
            let cfg = (*app.settings.config).clone();
            let _ = pending_reply::start_config_reload(
                app,
                op_tx,
                pending_tx,
                cfg,
                Some(message),
                None,
                Vec::new(),
            )
            .await;
        }
        PanelAction::ProviderRenamed { from, to, message } => {
            let cfg = (*app.settings.config).clone();
            let _ = pending_reply::start_config_reload(
                app,
                op_tx,
                pending_tx,
                cfg,
                Some(message),
                None,
                vec![(from, to)],
            )
            .await;
        }
        PanelAction::WriteKey(job) => pending_reply::start_key_write(app, pending_tx, *job),
        PanelAction::ServerKey(done) => pending_reply::start_server_key(pending_tx, done),
        PanelAction::SkillsRefresh => {
            let cfg = (*app.settings.config).clone();
            let _ = pending_reply::start_config_reload(
                app,
                op_tx,
                pending_tx,
                cfg,
                Some(capability_skills::sheet::REFRESHED.to_string()),
                None,
                Vec::new(),
            )
            .await;
        }
        PanelAction::SkillsRefreshWith(message) | PanelAction::PluginsRefresh(message) => {
            let cfg = (*app.settings.config).clone();
            let _ = pending_reply::start_config_reload(
                app,
                op_tx,
                pending_tx,
                cfg,
                Some(message),
                None,
                Vec::new(),
            )
            .await;
        }
        PanelAction::McpReload => {
            start_mcp_reload_or_warn(app, pending_tx);
        }
        PanelAction::McpReloadWithMessage(message) => {
            sys_msg(app, message);
            start_mcp_reload_or_warn(app, pending_tx);
        }
        PanelAction::McpDisconnect => {
            if app.turn.is_streaming {
                sys_msg(
                    app,
                    agent::present::finish_turn_first("disconnecting MCP servers"),
                );
                return;
            }
            let notice_tx = notice_tx.clone();
            let mcp = app.settings.capabilities.mcp.clone();
            tokio::spawn(async move {
                let notice = match mcp.disconnect_all().await {
                    Ok(()) => OperationNotice::Done(agent::mcp_config::DISCONNECTED.to_string()),
                    Err(error) => OperationNotice::Failed(agent::mcp_config::disconnect_failed(
                        &error.to_string(),
                    )),
                };
                let _ = notice_tx.send(notice);
            });
            sys_msg(app, "MCP disconnect requested.");
        }
    }
}

fn start_mcp_reload_or_warn(app: &mut App, pending_tx: &PendingReplySender) {
    if app.turn.is_streaming {
        sys_msg(
            app,
            agent::present::finish_turn_first("reloading MCP servers"),
        );
    } else {
        let _ = pending_reply::start_mcp_reload(app, pending_tx);
    }
}

/// How a panel-started background operation settled, in the words of the
/// row that says so: its notice, like the "requested" one, or the words of
/// its failure. It reaches the run loop over its own channel, no `!cmd`
/// run's (§9.18).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OperationNotice {
    /// It did what it was asked: a notice row.
    Done(String),
    /// It failed: an error row.
    Failed(String),
}

/// Print how a panel-started background operation settled, as the notice or
/// error it is (§9.9): a row, with no shell card and nothing to save.
pub(crate) fn settle_operation(app: &mut App, notice: OperationNotice) {
    match notice {
        OperationNotice::Done(text) => sys_msg(app, text),
        OperationNotice::Failed(text) => error_msg(app, text),
    }
}

#[cfg(test)]
mod tests;
