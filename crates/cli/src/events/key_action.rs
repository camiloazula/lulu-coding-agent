//! Keyboard-action dispatch for the run loop, extracted from `mod.rs`.
//! `run_loop` decodes a key into a [`KeyAction`] (via `keys::handle_key`)
//! and hands it here; the only control-flow signal back is
//! [`ControlFlow::Break`] on quit.

use std::io;
use std::ops::ControlFlow;

use anyhow::Result;
use engine::EngineOp;
use ratatui::backend::CrosstermBackend;
use tokio::sync::mpsc;

use crate::app::{App, PendingMsg};
use crate::panels::PanelAction;
use crate::runtime::terminal::Terminal;
use crate::slash::{sys_msg, SlashAction};

use super::keys::KeyAction;
use super::pending_reply::{self, PendingReplySender};
use super::submit::handle_submit;

/// Cap on parked user messages while a turn is streaming. Without a bound a
/// user (or a paste loop / held Enter) can enqueue unboundedly, growing memory
/// and rendering a runaway dim stack above the input. Beyond this we drop the
/// newest submission and tell the user, rather than queue without limit (M15).
const MAX_PENDING_USER_MSGS: usize = 100;

/// Dispatch one decoded keyboard action. Returns [`ControlFlow::Break`] to
/// tell the run loop to exit (quit); [`ControlFlow::Continue`] otherwise.
pub(crate) async fn dispatch_key_action(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    local_tx: &mpsc::UnboundedSender<crate::turn::TurnBlock>,
    pending_tx: &PendingReplySender,
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    action: KeyAction,
) -> Result<ControlFlow<()>> {
    match action {
        KeyAction::Quit => {
            op_tx.send(EngineOp::Shutdown).await.ok();
            return Ok(ControlFlow::Break(()));
        }
        KeyAction::Cancel => {
            if let Some(kind) = app.abandon_engine_reply_wait() {
                sys_msg(
                    app,
                    format!(
                        "Stopped waiting for {}; the operation is still running.",
                        kind.label()
                    ),
                );
            } else {
                op_tx.send(EngineOp::Cancel).await.ok();
            }
        }
        KeyAction::CyclePermissions => {
            app.cycle_permission_mode();
        }
        KeyAction::Submit(text) => {
            // Local-only escapes (slash commands open panels
            // and dispatch synchronously; `!cmd` runs a shell
            // command) never queue behind a model turn — the
            // user wants their UI workflow to start now. The
            // queue exists for messages going to the model.
            let trimmed = text.trim_start();
            let is_local = trimmed.starts_with('/') || trimmed.starts_with('!');
            // Drain the composer's image attachments whose `[Image #N]` chips
            // survive in `text` (the user kept them) into real content parts.
            let images = app.take_attachments_for(&text);
            if app.is_streaming && !is_local {
                // Turn in flight — park the message (with its images) in the
                // FIFO queue. It will dispatch when the
                // current turn (and any earlier queued
                // messages) finish. The dim row above the
                // input gives the user visual confirmation.
                if app.pending_user_msgs.len() >= MAX_PENDING_USER_MSGS {
                    sys_msg(
                        app,
                        format!(
                            "Queue full ({MAX_PENDING_USER_MSGS} messages pending) — message not queued."
                        ),
                    );
                } else {
                    app.pending_user_msgs.push_back(PendingMsg { text, images });
                }
            } else if app.pending_engine_reply.is_some() && !is_local {
                if let Some(label) = app.pending_engine_reply_label() {
                    sys_msg(
                        app,
                        format!("Still waiting for {label}; cannot start a new turn yet."),
                    );
                }
            } else {
                match handle_submit(app, op_tx, local_tx, pending_tx, text, images).await {
                    SlashAction::Continue => {}
                    SlashAction::ClearScreen => {
                        terminal.clear_and_anchor_top()?;
                    }
                    SlashAction::Quit => {
                        op_tx.send(EngineOp::Shutdown).await.ok();
                        return Ok(ControlFlow::Break(()));
                    }
                }
            }
        }
        KeyAction::SystemMessage(msg) => {
            sys_msg(app, msg);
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
            // Flip the `expanded` flag on the most recent
            // settled `TurnBlock::Thinking` and schedule an
            // immediate reflow. We don't tweak `app.config`
            // — this is per-block view state, not the
            // persistent default.
            let toggled = app
                .transcript_cells
                .iter_mut()
                .rev()
                .find_map(|cell| {
                    let flipped = match &mut cell.block {
                        crate::turn::TurnBlock::Thinking { expanded, .. } => {
                            *expanded = !*expanded;
                            true
                        }
                        _ => false,
                    };
                    // Mutating the block in place invalidates its cached render.
                    flipped.then(|| cell.invalidate())
                })
                .is_some();
            if toggled {
                // Force `reflow_now` on the next loop tick by
                // arming the scheduler with a 0-delay deadline.
                app.reflow.schedule(None);
            }
        }
        KeyAction::RespondApproval { approval_id, allow } => {
            op_tx
                .send(EngineOp::ApprovalResponse { approval_id, allow })
                .await
                .ok();
        }
        KeyAction::None => {}
    }
    Ok(ControlFlow::Continue(()))
}

/// Carry out a panel-driven op. `route_panel_key` already handled the panel
/// state machine (Close / `CloseWithMessage`) and the post-save mtime re-seed;
/// the variants forwarded here all need run-loop work (an engine round-trip, a
/// browser-control await, or a live config apply). Single source of truth for
/// what each [`PanelAction`] *does*.
async fn dispatch_panel_action(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    local_tx: &mpsc::UnboundedSender<crate::turn::TurnBlock>,
    pending_tx: &PendingReplySender,
    action: PanelAction,
) {
    match action {
        // Handled in `route_panel_key` before forwarding — never reach here.
        PanelAction::None
        | PanelAction::Close
        | PanelAction::CloseWithMessage(_)
        | PanelAction::Message(_) => {}
        PanelAction::LoadSession(session_id) => {
            // Close the panel, then dispatch the load as a pending reply. The
            // event loop remains live while the engine reads the session.
            app.panel = crate::panels::ActivePanel::None;
            pending_reply::start_session_load(app, op_tx, pending_tx, session_id).await;
        }
        PanelAction::SwapModel(model) => {
            // Activate (persist + hot-swap) but keep the model panel open — the
            // user stays on the list and the active marker moves to the new row.
            pending_reply::start_model_change(app, op_tx, pending_tx, model).await;
        }
        PanelAction::SetThinking(level) => {
            // Thinking is a capability: apply live (set global + persist
            // + mirror) with no engine round-trip; the next request
            // picks it up via the capability's before_request hook.
            app.panel = crate::panels::ActivePanel::None;
            // Not mid-turn: an in-flight turn re-sends signed thinking
            // blocks each iteration, so dropping thinking under them
            // would 400 the request.
            if app.is_streaming {
                sys_msg(
                    app,
                    "Finish or cancel the current turn before changing thinking.".to_string(),
                );
            } else {
                let msg = app.apply_thinking_level(&level);
                sys_msg(app, msg);
            }
        }
        PanelAction::SetPermissionMode(mode) => {
            // Runtime gateway + config update through the one authoritative
            // path; the status bar derives from the live gateway state.
            app.panel = crate::panels::ActivePanel::None;
            app.apply_permission_mode(&mode);
            sys_msg(app, format!("Permission mode: {mode}"));
        }
        PanelAction::BrowserRestart => {
            // Spawn browser control so a wedged Chrome launch does not freeze
            // the TUI event loop.
            let local_tx = local_tx.clone();
            tokio::spawn(async move {
                let text = match capability_browser::restart().await {
                    Ok(()) => "Browser restarted.".to_string(),
                    Err(e) => format!("Browser restart failed: {e}"),
                };
                let _ = local_tx.send(crate::turn::TurnBlock::System { text });
            });
            sys_msg(app, "Browser restart requested.");
        }
        PanelAction::BrowserStop => {
            let local_tx = local_tx.clone();
            tokio::spawn(async move {
                capability_browser::stop().await;
                let _ = local_tx.send(crate::turn::TurnBlock::System {
                    text: "Browser stopped.".to_string(),
                });
            });
            sys_msg(app, "Browser stop requested.");
        }
        PanelAction::ReloadConfig => {
            // The panel just persisted a config change (api_key,
            // base_url, capability slot, …). Ship the fresh
            // `app.config` to the engine so it rebuilds its
            // agent bundle — otherwise the running engine keeps
            // the stale provider client (and 401s on the next
            // turn when the user only just set the key).
            let cfg = (*app.config).clone();
            pending_reply::start_config_reload(app, op_tx, pending_tx, cfg, false).await;
        }
        PanelAction::RefreshConfig => {
            // A capability was toggled. Ship the persisted config
            // to the engine fire-and-forget: if a turn is in
            // flight the engine defers the rebuild to the next
            // idle boundary, so the new tool set applies to the
            // upcoming turn and never mid-run. No reply to await.
            let cfg = (*app.config).clone();
            op_tx.send(EngineOp::RefreshConfig { cfg }).await.ok();
        }
        PanelAction::SkillsRefresh => {
            let cfg = (*app.config).clone();
            op_tx.send(EngineOp::RefreshConfig { cfg }).await.ok();
            sys_msg(app, "Skills refreshed.");
        }
        PanelAction::McpReload => {
            spawn_mcp_reload((*app.config).clone(), local_tx.clone(), op_tx.clone());
            sys_msg(app, "MCP reload requested.");
        }
        PanelAction::McpReloadWithMessage(message) => {
            sys_msg(app, message);
            spawn_mcp_reload((*app.config).clone(), local_tx.clone(), op_tx.clone());
        }
        PanelAction::McpDisconnect => {
            let local_tx = local_tx.clone();
            tokio::spawn(async move {
                let text = match capability_mcp::disconnect_all().await {
                    Ok(()) => "MCP sessions disconnected.".to_string(),
                    Err(e) => format!("MCP disconnect failed: {e}"),
                };
                let _ = local_tx.send(crate::turn::TurnBlock::System { text });
            });
            sys_msg(app, "MCP disconnect requested.");
        }
    }
}

/// Spawn the shared `/mcp` reload task: re-read the global MCP config, reconcile
/// persistent sessions, refresh discovery, then push a `RefreshConfig` so the
/// agent bundle rebuilds. Both `McpReload` and `McpReloadWithMessage` funnel
/// through here so the reload logic lives in exactly one place.
fn spawn_mcp_reload(
    cfg: config::Config,
    local_tx: mpsc::UnboundedSender<crate::turn::TurnBlock>,
    op_tx: mpsc::Sender<EngineOp>,
) {
    tokio::spawn(async move {
        let text = match capability_mcp::reload_global(cfg.clone()).await {
            Ok(statuses) => {
                op_tx.send(EngineOp::RefreshConfig { cfg }).await.ok();
                format!("MCP reloaded: {} server(s).", statuses.len())
            }
            Err(e) => format!("MCP reload failed: {e}"),
        };
        let _ = local_tx.send(crate::turn::TurnBlock::System { text });
    });
}
