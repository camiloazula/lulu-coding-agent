//! Keyboard-action dispatch for the run loop, extracted from `mod.rs`.
//! `run_loop` decodes a key into a [`KeyAction`] (via `keys::handle_key`)
//! and hands it here; the only control-flow signal back is
//! [`ControlFlow::Break`] on quit.

use std::io;
use std::ops::ControlFlow;

use agent::shell::Ended;
use agent::AgentOp;
use anyhow::Result;
use ratatui::backend::CrosstermBackend;
use tokio::sync::mpsc;

use crate::app::{App, PendingAgentReplyKind, PendingMsg};
use crate::panels::PanelAction;
use crate::runtime::terminal::Terminal;
use crate::slash::{error_msg, outcome, sys_msg, SlashAction};

use super::keys::KeyAction;
use super::pending_reply::{self, PendingReplySender};
use super::submit::{handle_submit, is_local_submission};

/// Cap on parked user messages, behind a turn or a `/resume` load. Without a
/// bound a user (or a paste loop / held Enter) can enqueue unboundedly, growing
/// memory and rendering a runaway dim stack above the input. Beyond this we
/// drop the newest submission and tell the user, rather than queue without
/// limit (M15).
const MAX_PENDING_USER_MSGS: usize = 100;

/// Dispatch one decoded keyboard action. Returns [`ControlFlow::Break`] to
/// tell the run loop to exit (quit); [`ControlFlow::Continue`] otherwise.
pub(crate) async fn dispatch_key_action(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    local_tx: &mpsc::UnboundedSender<Ended>,
    notice_tx: &mpsc::UnboundedSender<OperationResult>,
    pending_tx: &PendingReplySender,
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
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
                    format!(
                        "Queue full ({MAX_PENDING_USER_MSGS} messages pending) — message not queued."
                    ),
                ),
                SubmitRoute::Refuse(kind) => sys_msg(
                    app,
                    format!(
                        "Still waiting for {}; cannot start a new turn yet.",
                        kind.label()
                    ),
                ),
                SubmitRoute::Run => match handle_submit(app, op_tx, local_tx, pending_tx, text, images).await {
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
        KeyAction::Notice { text, failed } => outcome(app, !failed, text),
        KeyAction::Panel(panel_action) => {
            dispatch_panel_action(app, op_tx, notice_tx, pending_tx, panel_action).await;
        }
        KeyAction::ClearScreen => {
            // Full screen wipe + viewport reset to (0,0). Done
            // here (not inside handle_key) because keys.rs has
            // no terminal handle. resize_viewport at the bottom
            // of the loop will re-grow the chrome from the
            // freshly-anchored top.
            terminal.clear_and_anchor_top()?;
        }
        KeyAction::OpenPalette => {
            crate::slash::session::open_palette(app).await;
        }
        KeyAction::CopyStep(text) => {
            // Scrubbed as `/copy` scrubs: the view drew no control
            // character, and the clipboard gets none.
            let text = crate::sanitize::sanitize_text(&text).into_owned();
            let notice = match crate::slash::session::copy_to_clipboard(&text) {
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
            crate::slash::session::delete_session(app, op_tx, &session_id).await;
        }
        KeyAction::Confirm(crate::app::question::Confirmed::RemoveWorktree { workspace, name }) => {
            crate::slash::session::remove_worktree(app, workspace, name).await;
        }
        KeyAction::Confirm(crate::app::question::Confirmed::RemoveSkill(removal)) => {
            crate::slash::skills::remove(app, op_tx, pending_tx, &removal).await;
        }
        KeyAction::Confirm(crate::app::question::Confirmed::RemovePlugin(removal)) => {
            crate::slash::plugins::remove(app, op_tx, pending_tx, &removal).await;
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
    /// Not queued: the queue holds [`MAX_PENDING_USER_MSGS`] already.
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
        if app.turn.pending_user_msgs.len() >= MAX_PENDING_USER_MSGS {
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
/// the variants forwarded here all need run-loop work (an agent round-trip, a
/// browser-control await, or a live config apply). Single source of truth for
/// what each [`PanelAction`] *does*.
///
/// Every outcome is a notice or an error (§9.9), as the typed command's: a
/// panel selection and the typed `/name value` form are the same command
/// and read the same in the transcript.
pub(super) async fn dispatch_panel_action(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    notice_tx: &mpsc::UnboundedSender<OperationResult>,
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
            crate::slash::session::delete_session(app, op_tx, &session_id).await;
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
            crate::slash::profile::set_profile(app, op_tx, profile).await;
        }
        PanelAction::BrowserRestart => {
            if app.turn.is_streaming {
                sys_msg(
                    app,
                    agent::present::finish_turn_first("restarting the browser"),
                );
                return;
            }
            // Spawn browser control so a wedged Chrome launch does not freeze
            // the TUI event loop.
            let notice_tx = notice_tx.clone();
            let browser = app.settings.capabilities.browser.clone();
            tokio::spawn(async move {
                let result = browser
                    .restart()
                    .await
                    .map(|()| agent::settings_fields::browser::RESTARTED.to_string())
                    .map_err(|error| agent::settings_fields::browser::restart_failed(&error));
                let _ = notice_tx.send(result);
            });
            sys_msg(app, "Browser restart requested.");
        }
        PanelAction::BrowserStop => {
            if app.turn.is_streaming {
                sys_msg(
                    app,
                    agent::present::finish_turn_first("stopping the browser"),
                );
                return;
            }
            let notice_tx = notice_tx.clone();
            let browser = app.settings.capabilities.browser.clone();
            tokio::spawn(async move {
                browser.stop().await;
                let _ = notice_tx.send(Ok(agent::settings_fields::browser::STOPPED.to_string()));
            });
            sys_msg(app, "Browser stop requested.");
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
                let result = mcp
                    .disconnect_all()
                    .await
                    .map(|()| agent::mcp_config::DISCONNECTED.to_string())
                    .map_err(|error| agent::mcp_config::disconnect_failed(&error));
                let _ = notice_tx.send(result);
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

/// How a panel-started background operation settled: its notice, like the
/// "requested" one, or its error. It reaches the run loop over its own
/// channel, no `!cmd` run's (§9.18).
pub(crate) type OperationResult = std::result::Result<String, String>;

/// Print how a panel-started background operation settled, as the notice or
/// error it is (§9.9): a row, with no shell card and nothing to save.
pub(crate) fn settle_operation(app: &mut App, result: OperationResult) {
    match result {
        Ok(text) => sys_msg(app, text),
        Err(text) => error_msg(app, text),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;
    use crate::panels::{ActivePanel, EffortSheet, PermissionsSheet};
    use crate::tui::status::status_reasoning_label;
    use crate::turn::TurnBlock;
    use capability_permission::PermissionConfigExt;

    /// An allow is only the answer; `Deny, and tell Lulu why` also stops the
    /// turn, so the input is the user's to say why.
    #[test]
    fn a_deny_stops_the_turn_and_an_allow_does_not() {
        use agent::ApprovalAnswer::{AllowForSession, AllowOnce, Deny};
        for answer in [AllowOnce, AllowForSession] {
            let ops = approval_ops(4, answer);
            assert_eq!(ops.len(), 1, "{answer:?}");
            assert!(matches!(
                ops[0],
                AgentOp::ApprovalResponse { approval_id: 4, answer: sent } if sent == answer
            ));
        }
        let ops = approval_ops(4, Deny);
        assert!(matches!(
            ops.as_slice(),
            [
                AgentOp::ApprovalResponse {
                    approval_id: 4,
                    answer: Deny
                },
                AgentOp::Cancel
            ]
        ));
    }

    fn app() -> App {
        App::new(
            Some("openai:test".parse().unwrap()),
            Arc::new(crate::app::test_config()),
            Arc::new(crate::app::test_config()),
            None,
            vec![],
        )
    }

    /// `↓` then `enter` in the open sheet `panel`: what the sheet asks for.
    fn choose_from(app: &mut App, panel: &mut ActivePanel) -> PanelAction {
        use crossterm::event::{KeyCode, KeyEvent};
        let mut press = |key| {
            panel.handle_key(
                key,
                &mut app.settings.config,
                &mut app.settings.global_config,
                &app.settings.config_writer,
            )
        };
        let _ = press(KeyEvent::from(KeyCode::Down));
        press(KeyEvent::from(KeyCode::Enter))
    }

    /// A `!cmd` run going, so a test can tell whether a notice touched the
    /// runs.
    fn with_a_run_going(app: &mut App) {
        drop(app.shell.start(
            "true".to_string(),
            std::path::PathBuf::from("."),
            Duration::from_secs(1),
        ));
        assert!(app.shell.is_running());
    }

    /// What a settled operation leaves in `app`: rows of text, and no `!cmd`
    /// run's trace: no shell card, nothing to save, the runs as they were.
    fn assert_only_rows(app: &App) {
        assert!(!app.shell.is_asking(), "no shell card");
        assert!(app.shell.saved().is_empty(), "nothing to save");
        assert!(app.shell.is_running(), "the runs untouched");
        assert!(
            app.conversation
                .transcript
                .pending_blocks
                .iter()
                .all(|block| matches!(block, TurnBlock::System { .. } | TurnBlock::Error { .. })),
            "rows of text only: {:?}",
            app.conversation.transcript.pending_blocks
        );
    }

    /// A background operation settles as a notice, or an error: a row, and no
    /// `!cmd` run's end.
    #[test]
    fn a_settled_operation_is_a_row_and_no_run_ends() {
        let mut app = app();
        with_a_run_going(&mut app);
        settle_operation(&mut app, Ok(agent::mcp_config::DISCONNECTED.to_string()));
        settle_operation(&mut app, Err("Browser restart failed: offline".to_string()));
        assert!(matches!(
            app.conversation.transcript.pending_blocks.as_slice(),
            [TurnBlock::System { text }, TurnBlock::Error { text: error }]
                if text == agent::mcp_config::DISCONNECTED && error.contains("offline")
        ));
        assert_only_rows(&app);
    }

    /// The panel operations that settle in the background (a browser stop, an
    /// MCP disconnect) send their notice over the operations' channel, which
    /// the run loop prints as a row.
    #[tokio::test]
    async fn a_panel_operation_settles_as_a_notice_row() {
        for (action, notice) in [
            (
                PanelAction::BrowserStop,
                agent::settings_fields::browser::STOPPED,
            ),
            (PanelAction::McpDisconnect, agent::mcp_config::DISCONNECTED),
        ] {
            let mut app = app();
            with_a_run_going(&mut app);
            let (op_tx, _op_rx) = mpsc::channel(4);
            let (notice_tx, mut notice_rx) = mpsc::unbounded_channel();
            let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
            dispatch_panel_action(&mut app, &op_tx, &notice_tx, &pending_tx, action).await;

            let result = tokio::time::timeout(Duration::from_secs(30), notice_rx.recv())
                .await
                .expect("the operation settles")
                .expect("its result is sent");
            assert_eq!(result.as_deref(), Ok(notice));
            settle_operation(&mut app, result);
            assert!(matches!(
                app.conversation.transcript.pending_blocks.last(),
                Some(TurnBlock::System { text }) if text == notice
            ));
            assert_only_rows(&app);
        }
    }

    #[tokio::test]
    async fn selecting_a_permission_mode_saves_it_as_the_default() {
        let mut app = app();
        app.session_id = Some("s-1".to_string());
        app.panel =
            ActivePanel::settings(PermissionsSheet::new(capability_permission::Mode::Manual));
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

        dispatch_panel_action(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
            PanelAction::SetPermissionMode {
                mode: capability_permission::Mode::Auto,
            },
        )
        .await;

        assert!(!app.panel.is_open());
        // The session's mode goes to the agent, and the new default with the
        // config it is saved in, so a new session starts in it.
        assert!(matches!(
            op_rx.try_recv(),
            Ok(AgentOp::SetSessionSetting { session_id, name, value, .. })
                if session_id == "s-1" && name == "mode" && value == "auto"
        ));
        assert!(matches!(
            op_rx.try_recv(),
            Ok(AgentOp::RefreshConfig { cfg, .. })
                if cfg.permission_mode().as_deref() == Some("auto")
        ));
        assert_eq!(
            app.settings.global_config.permission_mode().as_deref(),
            Some("auto")
        );
        assert!(matches!(
            app.conversation.transcript.pending_blocks.as_slice(),
            [TurnBlock::System { text }] if text == "Saved as default: permission mode auto"
        ));
    }

    /// `shift+tab` saves the mode it moves to, so a new session starts in
    /// it, and says nothing; while a rebuild is in flight the session still
    /// switches at once, and the notice says the default is not saved.
    #[tokio::test]
    async fn cycling_the_permission_mode_saves_it_as_the_default() {
        use capability_permission::Mode;
        let mut app = app();
        app.session_id = Some("s-1".to_string());
        let (op_tx, mut op_rx) = mpsc::channel(4);

        assert_eq!(app.cycle_permission_mode(&op_tx).await, None);
        assert!(matches!(
            op_rx.try_recv(),
            Ok(AgentOp::SetSessionSetting { name, value, .. })
                if name == "mode" && value == Mode::Auto.next().as_str()
        ));
        assert!(matches!(
            op_rx.try_recv(),
            Ok(AgentOp::RefreshConfig { .. })
        ));
        assert_eq!(
            app.settings.global_config.permission_mode().as_deref(),
            Some(Mode::Auto.next().as_str()),
            "the configured default was auto, the next is saved"
        );
        assert!(app.conversation.transcript.pending_blocks.is_empty());

        app.begin_agent_reply(PendingAgentReplyKind::ModelChange);
        let notice = app.cycle_permission_mode(&op_tx).await;
        assert!(matches!(
            op_rx.try_recv(),
            Ok(AgentOp::SetSessionSetting { name, .. }) if name == "mode"
        ));
        assert!(op_rx.try_recv().is_err(), "nothing saved while waiting");
        assert_eq!(
            app.settings.global_config.permission_mode().as_deref(),
            Some(Mode::Auto.next().as_str())
        );
        assert!(notice
            .as_deref()
            .is_some_and(|notice| notice.ends_with("not saved while waiting for model change")));
    }

    /// `enter` in the sheet saves: the session switches, the config gets the
    /// new default, and the agent is handed that config.
    #[tokio::test]
    async fn choosing_a_permission_mode_in_the_picker_writes_the_default() {
        let mut app = app();
        app.session_id = Some("s-1".to_string());
        let mut panel =
            ActivePanel::settings(PermissionsSheet::new(capability_permission::Mode::Manual));
        let action = choose_from(&mut app, &mut panel);
        assert!(matches!(
            action,
            PanelAction::SetPermissionMode {
                mode: capability_permission::Mode::Auto
            }
        ));
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

        dispatch_panel_action(&mut app, &op_tx, &local_tx, &pending_tx, action).await;

        assert!(matches!(
            op_rx.try_recv(),
            Ok(AgentOp::SetSessionSetting { value, .. }) if value == "auto"
        ));
        assert!(matches!(
            op_rx.try_recv(),
            Ok(AgentOp::RefreshConfig { cfg, .. })
                if cfg.permission_mode().as_deref() == Some("auto")
        ));
        assert_eq!(
            app.settings.global_config.permission_mode().as_deref(),
            Some("auto")
        );
    }

    #[tokio::test]
    async fn selecting_a_thinking_level_saves_it_as_the_default() {
        let mut app = app();
        app.session_id = Some("s-1".to_string());
        app.panel = ActivePanel::settings(EffortSheet::new(&["low", "high"], "low"));
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

        dispatch_panel_action(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
            PanelAction::SetEffort {
                level: "high".to_string(),
            },
        )
        .await;

        assert!(!app.panel.is_open());
        // The session's effort goes to the agent, and the provider's new
        // default is saved.
        assert!(matches!(
            op_rx.try_recv(),
            Ok(AgentOp::SetSessionSetting { session_id, name, value, .. })
                if session_id == "s-1" && name == "effort" && value == "high"
        ));
        assert_eq!(
            app.settings
                .global_config
                .effort(&agent::ProviderName::openai()),
            "high"
        );
        assert!(matches!(
            app.conversation.transcript.pending_blocks.as_slice(),
            [TurnBlock::System { text }] if text == "Saved as default: effort high for openai"
        ));
    }

    /// `enter` in the effort sheet saves: the session switches, the
    /// provider's default is written, and the agent is handed that config.
    #[tokio::test]
    async fn choosing_a_thinking_level_in_the_picker_writes_the_default() {
        let mut app = app();
        app.session_id = Some("s-1".to_string());
        let mut panel = ActivePanel::settings(EffortSheet::new(&["low", "high"], "low"));
        let action = choose_from(&mut app, &mut panel);
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

        dispatch_panel_action(&mut app, &op_tx, &local_tx, &pending_tx, action).await;

        assert!(matches!(
            op_rx.try_recv(),
            Ok(AgentOp::SetSessionSetting { name, value, .. })
                if name == "effort" && value == "high"
        ));
        assert!(matches!(
            op_rx.try_recv(),
            Ok(AgentOp::RefreshConfig { cfg, .. })
                if cfg.effort(&agent::ProviderName::openai()) == "high"
        ));
        assert_eq!(
            app.settings
                .global_config
                .effort(&agent::ProviderName::openai()),
            "high"
        );
    }

    /// A level from an earlier model's list (`max` is Anthropic's, and the
    /// model in use is `OpenAI`'s) is refused: the session and the config
    /// keep their effort, as for `/effort max`.
    #[tokio::test]
    async fn saving_another_providers_effort_level_writes_nothing() {
        let names = agent::providers::effort_level_names;
        assert!(names(agent::BackendProtocol::Anthropic).contains(&"max"));
        assert!(!names(agent::BackendProtocol::OpenAi).contains(&"max"));
        let mut app = app();
        app.session_id = Some("s-1".to_string());
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

        dispatch_panel_action(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
            PanelAction::SetEffort {
                level: "max".to_string(),
            },
        )
        .await;

        assert!(op_rx.try_recv().is_err(), "nothing sent to the agent");
        assert_eq!(
            app.settings
                .global_config
                .effort(&agent::ProviderName::openai()),
            agent::config::DEFAULT_EFFORT
        );
        assert!(matches!(
            app.conversation.transcript.pending_blocks.as_slice(),
            [TurnBlock::Error { text }] if text.starts_with("Unknown effort 'max' for openai")
        ));
    }

    /// An app on the provider `Work` (model `Work:m`), whose session `s-1`
    /// chose effort `high`, and the config the providers form leaves behind
    /// when it renames `Work` to `Home`.
    fn app_that_chose_high_on_work() -> (App, agent::Config) {
        let work = agent::ProviderName::new("Work").unwrap();
        let mut cfg = agent::Config {
            model: Some("Work:m".parse().unwrap()),
            ..agent::Config::default()
        };
        cfg.providers.insert(
            work.clone(),
            agent::ProviderConfig {
                protocol: Some(agent::BackendProtocol::OpenAi),
                base_url: Some("http://127.0.0.1:9/v1".to_string()),
                effort_levels: Some(crate::app::test_effort_levels()),
                ..Default::default()
            },
        );
        let mut app = App::new(
            cfg.model.clone(),
            Arc::new(cfg.clone()),
            Arc::new(cfg.clone()),
            None,
            vec![],
        );
        app.session_id = Some("s-1".to_string());
        app.session_setting_changed("s-1", "effort", "high");
        assert_eq!(status_reasoning_label(&app), "Effort: high");
        let mut renamed = cfg;
        assert!(renamed.rename_provider(&work, &agent::ProviderName::new("Home").unwrap()));
        (app, renamed)
    }

    fn renamed_action() -> PanelAction {
        PanelAction::ProviderRenamed {
            from: agent::ProviderName::new("Work").unwrap(),
            to: agent::ProviderName::new("Home").unwrap(),
            message: "Renamed provider Work to Home.".to_string(),
        }
    }

    /// The providers form renamed the provider the session chose an effort
    /// for: the reload names the rename, and once the agent answers, the
    /// status bar still shows the level under the new name.
    #[tokio::test]
    async fn a_renamed_provider_keeps_the_sessions_effort_on_the_status_bar() {
        let (mut app, renamed) = app_that_chose_high_on_work();
        app.settings.config = Arc::new(renamed);
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();

        dispatch_panel_action(&mut app, &op_tx, &local_tx, &pending_tx, renamed_action()).await;

        let Ok(AgentOp::ReloadConfig {
            cfg,
            renames,
            reply,
            ..
        }) = op_rx.try_recv()
        else {
            panic!("the rename reloads the agent");
        };
        assert_eq!(
            renames,
            [(
                agent::ProviderName::new("Work").unwrap(),
                agent::ProviderName::new("Home").unwrap()
            )],
            "the op names the rename"
        );
        assert!(cfg
            .providers
            .contains_key(&agent::ProviderName::new("Home").unwrap()));
        reply.send(Ok(Some("Home:m".parse().unwrap()))).unwrap();
        let event = pending_rx.recv().await.unwrap();
        pending_reply::handle_pending_reply(&mut app, event, &op_tx, &pending_tx).await;

        assert_eq!(app.model_label(), "Home:m");
        assert_eq!(status_reasoning_label(&app), "Effort: high");
        assert!(
            !app.settings
                .session_effort
                .contains_key(&agent::ProviderName::new("Work").unwrap()),
            "it moved, it was not copied"
        );
        assert!(matches!(
            app.conversation.transcript.pending_blocks.as_slice(),
            [TurnBlock::System { text }] if text == "Renamed provider Work to Home."
        ));
    }

    /// A reload that fails moves nothing: the agent kept its bundle (and the
    /// level under the old name), so the TUI keeps its copy there too.
    #[tokio::test]
    async fn a_rename_whose_reload_fails_moves_nothing() {
        let (mut app, renamed) = app_that_chose_high_on_work();
        app.settings.config = Arc::new(renamed);
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();

        dispatch_panel_action(&mut app, &op_tx, &local_tx, &pending_tx, renamed_action()).await;
        let Ok(AgentOp::ReloadConfig { reply, .. }) = op_rx.try_recv() else {
            panic!("the rename reloads the agent");
        };
        reply.send(Err("boom".to_string())).unwrap();
        let event = pending_rx.recv().await.unwrap();
        pending_reply::handle_pending_reply(&mut app, event, &op_tx, &pending_tx).await;

        assert_eq!(
            app.settings.model,
            Some("Work:m".parse().unwrap()),
            "the agent kept its model"
        );
        assert_eq!(status_reasoning_label(&app), "Effort: high");
        assert!(app
            .settings
            .session_effort
            .contains_key(&agent::ProviderName::new("Work").unwrap()));
    }

    /// A model change in flight holds the slot: the agent's answer to it, which
    /// the caller sends and then delivers.
    async fn hold_the_slot(
        app: &mut App,
        op_tx: &mpsc::Sender<AgentOp>,
        op_rx: &mut mpsc::Receiver<AgentOp>,
        pending_tx: &PendingReplySender,
    ) -> tokio::sync::oneshot::Sender<Result<Option<agent::ModelRef>, String>> {
        pending_reply::start_model_change(app, op_tx, pending_tx, "Work:m".parse().unwrap()).await;
        let Ok(AgentOp::SetModel { reply, .. }) = op_rx.try_recv() else {
            panic!("the model change reaches the agent");
        };
        reply
    }

    /// A rename whose reload `begin` refuses (another reply is pending) sends
    /// nothing at once and moves nothing, so the agent and the TUI agree for the
    /// moment; the reload is not lost: it is sent, with the rename and the
    /// message, when the reply that held the slot lands, and both sides then
    /// move the level.
    #[tokio::test]
    async fn a_rename_skipped_for_a_pending_reply_is_sent_when_the_slot_frees() {
        let (mut app, renamed) = app_that_chose_high_on_work();
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();
        let held = hold_the_slot(&mut app, &op_tx, &mut op_rx, &pending_tx).await;
        app.settings.config = Arc::new(renamed);

        dispatch_panel_action(&mut app, &op_tx, &local_tx, &pending_tx, renamed_action()).await;

        assert!(op_rx.try_recv().is_err(), "nothing sent to the agent yet");
        assert_eq!(status_reasoning_label(&app), "Effort: high");
        assert!(app
            .settings
            .session_effort
            .contains_key(&agent::ProviderName::new("Work").unwrap()));
        assert!(matches!(
            app.conversation.transcript.pending_blocks.as_slice(),
            [TurnBlock::System { text }]
                if text.starts_with("Still waiting for") && text.ends_with("the config reload follows it.")
        ));

        // The held reply lands; the skipped reload goes out as it was meant.
        held.send(Ok(None)).unwrap();
        let event = pending_rx.recv().await.unwrap();
        pending_reply::handle_pending_reply(&mut app, event, &op_tx, &pending_tx).await;
        let Ok(AgentOp::ReloadConfig {
            cfg,
            renames,
            reply,
            ..
        }) = op_rx.try_recv()
        else {
            panic!("the skipped reload is sent");
        };
        assert_eq!(
            renames,
            [(
                agent::ProviderName::new("Work").unwrap(),
                agent::ProviderName::new("Home").unwrap()
            )]
        );
        assert!(cfg
            .providers
            .contains_key(&agent::ProviderName::new("Home").unwrap()));
        reply.send(Ok(Some("Home:m".parse().unwrap()))).unwrap();
        let event = pending_rx.recv().await.unwrap();
        pending_reply::handle_pending_reply(&mut app, event, &op_tx, &pending_tx).await;
        assert_eq!(status_reasoning_label(&app), "Effort: high");
        assert!(!app
            .settings
            .session_effort
            .contains_key(&agent::ProviderName::new("Work").unwrap()));
        assert!(matches!(
            app.conversation.transcript.pending_blocks.last(),
            Some(TurnBlock::System { text }) if text == "Renamed provider Work to Home."
        ));
        // Sent once: nothing is left owed.
        assert!(op_rx.try_recv().is_err());
        assert!(app.pending_reply.queued_reload.is_none());
    }

    /// Several reloads skipped while one reply is pending are one reload: their
    /// messages join, their renames follow in order, and the config sent is the
    /// TUI's as it is then.
    #[tokio::test]
    async fn skipped_reloads_are_one_reload_with_all_they_owed() {
        let (mut app, renamed) = app_that_chose_high_on_work();
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();
        let held = hold_the_slot(&mut app, &op_tx, &mut op_rx, &pending_tx).await;
        app.settings.config = Arc::new(renamed);

        dispatch_panel_action(&mut app, &op_tx, &local_tx, &pending_tx, renamed_action()).await;
        dispatch_panel_action(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
            PanelAction::ReloadConfigWithMessage("Skills refreshed.".to_string()),
        )
        .await;
        dispatch_panel_action(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
            PanelAction::ReloadConfig,
        )
        .await;
        assert!(op_rx.try_recv().is_err());

        held.send(Ok(None)).unwrap();
        let event = pending_rx.recv().await.unwrap();
        pending_reply::handle_pending_reply(&mut app, event, &op_tx, &pending_tx).await;
        let Ok(AgentOp::ReloadConfig { renames, reply, .. }) = op_rx.try_recv() else {
            panic!("one reload is sent");
        };
        assert_eq!(renames.len(), 1);
        assert!(op_rx.try_recv().is_err(), "one, not three");
        reply.send(Ok(Some("Home:m".parse().unwrap()))).unwrap();
        let event = pending_rx.recv().await.unwrap();
        pending_reply::handle_pending_reply(&mut app, event, &op_tx, &pending_tx).await;
        assert!(matches!(
            app.conversation.transcript.pending_blocks.last(),
            Some(TurnBlock::System { text })
                if text == "Renamed provider Work to Home. Skills refreshed."
        ));
    }

    /// `app` after the user deleted `Work` (its model went with it): the config
    /// without it, and the one with it for adding it back.
    fn delete_work(app: &mut App) -> agent::Config {
        let work = agent::ProviderName::new("Work").unwrap();
        let with_work = (*app.settings.config).clone();
        let mut without = with_work.clone();
        without.remove_provider(&work);
        without.model = None;
        app.settings.config = Arc::new(without);
        app.settings.model = None;
        with_work
    }

    /// A deleted provider takes the session's effort and thinking switch with it
    /// when the agent has rebuilt without it, not before: a rebuild that fails
    /// leaves the agent with its level (and the status bar with it), so a
    /// provider added again meanwhile shows what the agent would send. Once the
    /// agent has rebuilt, a provider added under that name starts at the default.
    #[tokio::test]
    async fn a_deleted_provider_leaves_its_effort_when_the_agent_has_rebuilt() {
        let (mut app, _renamed) = app_that_chose_high_on_work();
        let work = agent::ProviderName::new("Work").unwrap();
        app.settings
            .session_thinking
            .insert(work.clone(), "off".to_string());
        let with_work = delete_work(&mut app);
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();
        let reload = || PanelAction::ReloadConfigWithMessage("Deleted provider Work.".to_string());

        // The rebuild fails: the agent still has the level, and so does the TUI.
        dispatch_panel_action(&mut app, &op_tx, &local_tx, &pending_tx, reload()).await;
        let Ok(AgentOp::ReloadConfig { reply, .. }) = op_rx.try_recv() else {
            panic!("the deletion reloads the agent");
        };
        assert!(app.settings.session_effort.contains_key(&work), "not yet");
        reply.send(Err("boom".to_string())).unwrap();
        let event = pending_rx.recv().await.unwrap();
        pending_reply::handle_pending_reply(&mut app, event, &op_tx, &pending_tx).await;
        assert!(app.settings.session_effort.contains_key(&work));
        assert!(app.settings.session_thinking.contains_key(&work));

        // The next one succeeds: both sides forget it.
        dispatch_panel_action(&mut app, &op_tx, &local_tx, &pending_tx, reload()).await;
        let Ok(AgentOp::ReloadConfig { reply, .. }) = op_rx.try_recv() else {
            panic!("the deletion reloads the agent");
        };
        reply.send(Ok(None)).unwrap();
        let event = pending_rx.recv().await.unwrap();
        pending_reply::handle_pending_reply(&mut app, event, &op_tx, &pending_tx).await;
        assert!(!app.settings.session_effort.contains_key(&work));
        assert!(!app.settings.session_thinking.contains_key(&work));

        // A provider of that name is added again: it runs at the default.
        app.settings.config = Arc::new(with_work);
        app.settings.model = Some("Work:m".parse().unwrap());
        assert_eq!(status_reasoning_label(&app), "Effort: low");
    }

    /// The agent also forgets a provider when a model change or a saved setting
    /// hands it a config without it (a rename whose reload failed leaves the
    /// agent's `Work` unrenamed): the TUI follows on a model change's answer and
    /// when it sends the setting, so a provider named `Work` added later shows
    /// the default the agent will send.
    #[tokio::test]
    async fn a_config_sent_with_a_model_change_or_a_setting_forgets_the_providers_it_lost() {
        let work = agent::ProviderName::new("Work").unwrap();
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();

        // A saved setting sends the TUI's config, which has `Home` and not `Work`.
        let (mut app, renamed) = app_that_chose_high_on_work();
        app.settings.config = Arc::new(renamed);
        app.refresh_agent_config(&op_tx).await;
        assert!(matches!(
            op_rx.try_recv(),
            Ok(AgentOp::RefreshConfig { .. })
        ));
        assert!(!app.settings.session_effort.contains_key(&work));

        // A model change does the same when the agent answers.
        let (mut app, renamed) = app_that_chose_high_on_work();
        app.settings.config = Arc::new(renamed);
        let held = hold_the_slot(&mut app, &op_tx, &mut op_rx, &pending_tx).await;
        assert!(app.settings.session_effort.contains_key(&work), "not yet");
        held.send(Ok(None)).unwrap();
        let event = pending_rx.recv().await.unwrap();
        pending_reply::handle_pending_reply(&mut app, event, &op_tx, &pending_tx).await;
        assert!(!app.settings.session_effort.contains_key(&work));
    }

    /// Reloads skipped while a reply was pending are folded into the next reload
    /// that starts, a disk read included, so the agent hears of the renames in
    /// the order they happened (a reload that went first without them would make
    /// it forget the old name the rename then moves).
    #[tokio::test]
    async fn a_waiting_rename_goes_out_with_the_next_reload_that_starts() {
        let (mut app, renamed) = app_that_chose_high_on_work();
        app.settings.config = Arc::new(renamed.clone());
        app.pending_reply.queued_reload = Some(crate::app::QueuedReload {
            message: Some("Renamed provider Work to Home.".to_string()),
            renames: vec![(
                agent::ProviderName::new("Work").unwrap(),
                agent::ProviderName::new("Home").unwrap(),
            )],
        });
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();
        let commit = pending_reply::ConfigCommit::new(renamed.clone(), renamed.clone(), 0);

        assert!(
            pending_reply::start_config_reload(
                &mut app,
                &op_tx,
                &pending_tx,
                renamed,
                Some("Config reloaded from disk.".to_string()),
                Some(commit),
                Vec::new(),
            )
            .await
        );

        let Ok(AgentOp::ReloadConfig { renames, reply, .. }) = op_rx.try_recv() else {
            panic!("a reload is sent");
        };
        assert_eq!(renames.len(), 1, "the waiting rename rides along");
        assert!(app.pending_reply.queued_reload.is_none());
        reply.send(Ok(Some("Home:m".parse().unwrap()))).unwrap();
        let event = pending_rx.recv().await.unwrap();
        pending_reply::handle_pending_reply(&mut app, event, &op_tx, &pending_tx).await;
        assert_eq!(status_reasoning_label(&app), "Effort: high");
        assert!(matches!(
            app.conversation.transcript.pending_blocks.last(),
            Some(TurnBlock::System { text })
                if text == "Renamed provider Work to Home. Config reloaded from disk."
        ));
    }

    /// Renames that wait together compose: `a` to `b`, then `b` to `c` is `a` to
    /// `c`; `a` to `b` and back is nothing.
    #[test]
    fn waiting_renames_compose() {
        let name = |name: &str| agent::ProviderName::new(name).unwrap();
        let wait = |renames: &[(&str, &str)]| crate::app::QueuedReload {
            message: None,
            renames: renames.iter().map(|(a, b)| (name(a), name(b))).collect(),
        };
        let chained = wait(&[("a", "b"), ("x", "y")]).then(wait(&[("b", "c")]));
        assert_eq!(
            chained.renames,
            [(name("a"), name("c")), (name("x"), name("y"))]
        );
        assert!(wait(&[("a", "b")])
            .then(wait(&[("b", "a")]))
            .renames
            .is_empty());
    }

    #[tokio::test]
    async fn panel_guards_render_as_notices() {
        let mut app = app();
        app.start_stream();
        let (op_tx, _op_rx) = mpsc::channel(1);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

        dispatch_panel_action(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
            PanelAction::McpReload,
        )
        .await;

        assert!(matches!(
            app.conversation.transcript.pending_blocks.as_slice(),
            [TurnBlock::System { text }] if text.contains("current turn")
        ));
    }
}
