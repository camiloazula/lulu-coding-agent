//! Keyboard-action dispatch for the run loop, extracted from `mod.rs`.
//! `run_loop` decodes a key into a [`KeyAction`] (via `keys::handle_key`)
//! and hands it here; the only control-flow signal back is
//! [`ControlFlow::Break`] on quit.

use std::io;
use std::ops::ControlFlow;

use agent::AgentOp;
use anyhow::Result;
use ratatui::backend::CrosstermBackend;
use tokio::sync::mpsc;

use crate::app::{App, PendingMsg};
use crate::panels::{CommandResultTone, PanelAction};
use crate::runtime::terminal::Terminal;
use crate::slash::{command_output, sys_msg, SlashAction};
use crate::turn::{local_tool_block, ToolStatus, TurnBlock};

use super::keys::KeyAction;
use super::pending_reply::{self, PendingReplySender};
use super::submit::{handle_submit, is_local_submission};

/// Cap on parked user messages while a turn is streaming. Without a bound a
/// user (or a paste loop / held Enter) can enqueue unboundedly, growing memory
/// and rendering a runaway dim stack above the input. Beyond this we drop the
/// newest submission and tell the user, rather than queue without limit (M15).
const MAX_PENDING_USER_MSGS: usize = 100;

/// Dispatch one decoded keyboard action. Returns [`ControlFlow::Break`] to
/// tell the run loop to exit (quit); [`ControlFlow::Continue`] otherwise.
pub(crate) async fn dispatch_key_action(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    local_tx: &mpsc::UnboundedSender<TurnBlock>,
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
                command_output(
                    app,
                    kind.command_name(),
                    None,
                    CommandResultTone::Info,
                    format!(
                        "Stopped waiting for {}; the operation is still running.",
                        kind.label()
                    ),
                );
            } else {
                op_tx.send(AgentOp::Cancel).await.ok();
            }
        }
        KeyAction::CyclePermissions => {
            // Session-only and applied at once, even mid-turn: nothing to
            // wait for. The status bar shows the mode once the agent
            // confirms it, as it did before; no transcript row per press.
            let next = app.permission_mode().next();
            app.request_permission_mode(op_tx, next).await;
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
            if app.turn.is_streaming && !is_local {
                // Turn in flight — park the message (with its images) in the
                // FIFO queue. It will dispatch when the
                // current turn (and any earlier queued
                // messages) finish. The dim row above the
                // input gives the user visual confirmation.
                if app.turn.pending_user_msgs.len() >= MAX_PENDING_USER_MSGS {
                    sys_msg(
                        app,
                        format!(
                            "Queue full ({MAX_PENDING_USER_MSGS} messages pending) — message not queued."
                        ),
                    );
                } else {
                    app.turn
                        .pending_user_msgs
                        .push_back(PendingMsg { text, images });
                }
            } else if app.pending_reply.pending.is_some() && !is_local {
                if let Some(kind) = app.pending_reply.pending.map(|pending| pending.kind) {
                    command_output(
                        app,
                        kind.command_name(),
                        None,
                        CommandResultTone::Warning,
                        format!(
                            "Still waiting for {}; cannot start a new turn yet.",
                            kind.label()
                        ),
                    );
                }
            } else {
                match handle_submit(app, op_tx, local_tx, pending_tx, text, images).await {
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
        KeyAction::CommandNotice {
            command,
            tone,
            text,
        } => {
            command_output(app, command, None, tone, text);
        }
        KeyAction::Panel(panel_action) => {
            dispatch_panel_action(app, op_tx, local_tx, pending_tx, panel_action).await;
        }
        KeyAction::ClearScreen => {
            // Full screen wipe + viewport reset to (0,0). Done
            // here (not inside handle_key) because keys.rs has
            // no terminal handle. resize_viewport at the bottom
            // of the loop will re-grow the chrome from the
            // freshly-anchored top.
            terminal.clear_and_anchor_top()?;
        }
        KeyAction::ToggleThinking => {
            // Expand/collapse EVERY settled Thinking block and rejected draft
            // in the most recent turn as one unit (see
            // `App::toggle_current_turn_thinking`). Only reflow when
            // something actually changed.
            if app.toggle_current_turn_thinking() {
                // Force `reflow_now` on the next loop tick by arming the
                // scheduler with a 0-delay deadline.
                app.conversation.reflow.schedule(None);
            }
        }
        KeyAction::RespondApproval { approval_id, allow } => {
            op_tx
                .send(AgentOp::ApprovalResponse { approval_id, allow })
                .await
                .ok();
        }
        KeyAction::None => {}
    }
    Ok(ControlFlow::Continue(()))
}

/// Carry out a panel-driven op. `route_panel_key` already handled the panel
/// state machine (`Close`) and the post-save mtime re-seed;
/// the variants forwarded here all need run-loop work (an agent round-trip, a
/// browser-control await, or a live config apply). Single source of truth for
/// what each [`PanelAction`] *does*.
///
/// Every outcome is reported as a command row (`✓ name (value)` + message),
/// never as a bare system line: a panel selection and the typed `/name value`
/// form are the same command and must read the same in the transcript.
async fn dispatch_panel_action(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    local_tx: &mpsc::UnboundedSender<TurnBlock>,
    pending_tx: &PendingReplySender,
    action: PanelAction,
) {
    match action {
        // Handled in `route_panel_key` before forwarding — never reach here.
        PanelAction::None
        | PanelAction::Close
        | PanelAction::Message(_)
        | PanelAction::RunSlashCommand(_) => {}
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
        PanelAction::SetThinking { level, save } => {
            // Picking a level in the panel IS `/thinking <level> [--save]`:
            // one code path, so the guards and the transcript row are
            // identical.
            app.panel = crate::panels::ActivePanel::None;
            crate::slash::permissions::set_thinking(app, op_tx, &level, save).await;
        }
        PanelAction::SetPermissionMode { mode, save } => {
            // Picking a mode in the panel IS `/permissions <mode> [--save]`.
            app.panel = crate::panels::ActivePanel::None;
            crate::slash::permissions::set_permission_mode(app, op_tx, mode, save).await;
        }
        PanelAction::SetProfile(profile) => {
            app.panel = crate::panels::ActivePanel::None;
            if let Some(parsed) = capability_profile::Profile::parse(&profile) {
                let _ = pending_reply::start_profile_change(app, op_tx, pending_tx, parsed).await;
            } else {
                command_output(
                    app,
                    "profile",
                    Some(&profile),
                    CommandResultTone::Error,
                    format!("Unknown profile: {profile}"),
                );
            }
        }
        PanelAction::BrowserRestart => {
            if app.turn.is_streaming {
                command_output(
                    app,
                    "browser",
                    Some("restart"),
                    CommandResultTone::Warning,
                    "Finish or cancel the current turn before restarting the browser.",
                );
                return;
            }
            // Spawn browser control so a wedged Chrome launch does not freeze
            // the TUI event loop.
            let local_tx = local_tx.clone();
            let browser = app.settings.capabilities.browser.clone();
            tokio::spawn(async move {
                let result = browser
                    .restart()
                    .await
                    .map(|()| "Browser restarted.".to_string())
                    .map_err(|error| format!("Browser restart failed: {error}"));
                let _ = local_tx.send(operation_result_block("browser", "restart", result));
            });
            command_output(
                app,
                "browser",
                Some("restart"),
                CommandResultTone::Info,
                "Browser restart requested.",
            );
        }
        PanelAction::BrowserStop => {
            if app.turn.is_streaming {
                command_output(
                    app,
                    "browser",
                    Some("stop"),
                    CommandResultTone::Warning,
                    "Finish or cancel the current turn before stopping the browser.",
                );
                return;
            }
            let local_tx = local_tx.clone();
            let browser = app.settings.capabilities.browser.clone();
            tokio::spawn(async move {
                browser.stop().await;
                let _ = local_tx.send(operation_result_block(
                    "browser",
                    "stop",
                    Ok("Browser stopped.".to_string()),
                ));
            });
            command_output(
                app,
                "browser",
                Some("stop"),
                CommandResultTone::Info,
                "Browser stop requested.",
            );
        }
        PanelAction::ReloadConfig => {
            // The panel just persisted a config change (api_key,
            // base_url, capability slot, …). Ship the fresh
            // `app.settings.config` to the agent so it rebuilds its
            // agent bundle — otherwise the running agent keeps
            // the stale provider client (and 401s on the next
            // turn when the user only just set the key).
            let cfg = (*app.settings.config).clone();
            let _ =
                pending_reply::start_config_reload(app, op_tx, pending_tx, cfg, None, None).await;
        }
        PanelAction::SkillsRefresh => {
            let cfg = (*app.settings.config).clone();
            let _ = pending_reply::start_config_reload(
                app,
                op_tx,
                pending_tx,
                cfg,
                Some("Skills refreshed.".to_string()),
                None,
            )
            .await;
        }
        PanelAction::McpReload => {
            start_mcp_reload_or_warn(app, pending_tx);
        }
        PanelAction::McpReloadWithMessage(message) => {
            command_output(app, "mcp", None, CommandResultTone::Success, message);
            start_mcp_reload_or_warn(app, pending_tx);
        }
        PanelAction::McpDisconnect => {
            if app.turn.is_streaming {
                command_output(
                    app,
                    "mcp",
                    Some("disconnect"),
                    CommandResultTone::Warning,
                    "Finish or cancel the current turn before disconnecting MCP servers.",
                );
                return;
            }
            let local_tx = local_tx.clone();
            let mcp = app.settings.capabilities.mcp.clone();
            tokio::spawn(async move {
                let result = mcp
                    .disconnect_all()
                    .await
                    .map(|()| "MCP sessions disconnected.".to_string())
                    .map_err(|error| format!("MCP disconnect failed: {error}"));
                let _ = local_tx.send(operation_result_block("mcp", "disconnect", result));
            });
            command_output(
                app,
                "mcp",
                Some("disconnect"),
                CommandResultTone::Info,
                "MCP disconnect requested.",
            );
        }
    }
}

fn start_mcp_reload_or_warn(app: &mut App, pending_tx: &PendingReplySender) {
    if app.turn.is_streaming {
        command_output(
            app,
            "mcp",
            Some("reload"),
            CommandResultTone::Warning,
            "Finish or cancel the current turn before reloading MCP servers.",
        );
    } else {
        let _ = pending_reply::start_mcp_reload(app, pending_tx);
    }
}

/// The settled outcome of a panel-started background operation, as the same
/// `name (value)` command row its "requested" notice used.
fn operation_result_block(
    name: &str,
    value: &str,
    result: std::result::Result<String, String>,
) -> TurnBlock {
    let args = serde_json::json!({ "value": value });
    match result {
        Ok(text) => local_tool_block(name, args, ToolStatus::Done, text, None),
        Err(text) => local_tool_block(name, args, ToolStatus::Error, text, None),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::panels::{ActivePanel, PermissionsPanel, ThinkingPanel};
    use capability_permission::PermissionConfigExt;

    fn app() -> App {
        App::new(
            Some("openai:test".parse().unwrap()),
            Arc::new(config::Config::default()),
            Arc::new(config::Config::default()),
            None,
            vec![],
        )
    }

    #[test]
    fn async_operation_results_render_as_command_rows() {
        assert!(matches!(
            operation_result_block("mcp", "disconnect", Ok("MCP sessions disconnected.".to_string())),
            TurnBlock::ToolCall { name, args, status: ToolStatus::Done, result: Some(result), .. }
                if name == "mcp" && args["value"] == "disconnect" && result.contains("MCP sessions disconnected.")
        ));
        assert!(matches!(
            operation_result_block("browser", "restart", Err("Browser restart failed: offline".to_string())),
            TurnBlock::ToolCall { name, args, status: ToolStatus::Error, result: Some(result), .. }
                if name == "browser" && args["value"] == "restart" && result.contains("offline")
        ));
    }

    #[tokio::test]
    async fn selecting_a_permission_mode_renders_like_the_typed_command() {
        let mut app = app();
        app.session_id = Some("s-1".to_string());
        app.panel = ActivePanel::Permissions(PermissionsPanel::new("default"));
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
                save: false,
            },
        )
        .await;

        assert!(!app.panel.is_open());
        // The session's mode goes to the agent; the config is untouched.
        assert!(matches!(
            op_rx.try_recv(),
            Ok(AgentOp::SetSessionSetting { session_id, name, value, .. })
                if session_id == "s-1" && name == "mode" && value == "auto"
        ));
        assert!(op_rx.try_recv().is_err(), "no config reload");
        assert!(app.settings.config.permission_mode().is_none());
        assert!(matches!(
            app.conversation.pending_blocks.as_slice(),
            [TurnBlock::ToolCall {
                name,
                args,
                status: ToolStatus::Done,
                result: Some(result),
                ..
            }] if name == "permissions"
                && args["value"].is_string()
                && result.contains("Permission mode: ")
        ));
    }

    /// `s` in the picker is the explicit save: the session switches, the
    /// config gets the new default, and the agent is handed that config.
    #[tokio::test]
    async fn saving_a_permission_mode_from_the_picker_writes_the_default() {
        let mut app = app();
        app.session_id = Some("s-1".to_string());
        let mut panel = PermissionsPanel::new("default");
        let mut cfg = app.settings.config.clone();
        let down = crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Down);
        let save = crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Char('s'));
        let _ = panel.handle_key(down, &mut cfg);
        let action = panel.handle_key(save, &mut cfg);
        assert!(matches!(
            action,
            PanelAction::SetPermissionMode {
                mode: capability_permission::Mode::Auto,
                save: true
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
    async fn selecting_a_thinking_level_renders_like_the_typed_command() {
        let mut app = app();
        app.session_id = Some("s-1".to_string());
        app.panel = ActivePanel::Thinking(ThinkingPanel::new(vec!["low", "high"], "low"));
        let (op_tx, mut op_rx) = mpsc::channel(4);
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

        dispatch_panel_action(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
            PanelAction::SetThinking {
                level: "high".to_string(),
                save: false,
            },
        )
        .await;

        assert!(!app.panel.is_open());
        // The session's effort goes to the agent; the config is untouched.
        assert!(matches!(
            op_rx.try_recv(),
            Ok(AgentOp::SetSessionSetting { session_id, name, value, .. })
                if session_id == "s-1" && name == "effort" && value == "high"
        ));
        assert!(op_rx.try_recv().is_err(), "no config reload");
        assert_eq!(
            app.settings.global_config.effort(model::Provider::OpenAi),
            config::DEFAULT_EFFORT
        );
        assert!(matches!(
            app.conversation.pending_blocks.as_slice(),
            [TurnBlock::ToolCall {
                name,
                args,
                status: ToolStatus::Done,
                result: Some(result),
                ..
            }] if name == "thinking" && args["value"] == "high"
                && result.contains("Thinking: high for this session")
        ));
    }

    /// `s` in the thinking picker is the explicit save: the session
    /// switches, the provider's default is written, and the agent is handed
    /// that config.
    #[tokio::test]
    async fn saving_a_thinking_level_from_the_picker_writes_the_default() {
        let mut app = app();
        app.session_id = Some("s-1".to_string());
        let mut panel = ThinkingPanel::new(vec!["low", "high"], "low");
        let mut cfg = app.settings.config.clone();
        let down = crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Down);
        let save = crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Char('s'));
        let _ = panel.handle_key(down, &mut cfg);
        let action = panel.handle_key(save, &mut cfg);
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
                if cfg.effort(model::Provider::OpenAi) == "high"
        ));
        assert_eq!(
            app.settings.global_config.effort(model::Provider::OpenAi),
            "high"
        );
    }

    #[tokio::test]
    async fn panel_guards_render_as_warning_command_rows() {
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
            app.conversation.pending_blocks.as_slice(),
            [TurnBlock::ToolCall { name, args, status: ToolStatus::Warning, result: Some(result), .. }]
                if name == "mcp" && args["value"] == "reload" && result.contains("current turn")
        ));
    }
}
