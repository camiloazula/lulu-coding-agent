//! Complete pending agent operations and commit acknowledged state.

use std::sync::Arc;

use agent::AgentOp;
use tokio::sync::mpsc;

use crate::app::{App, PendingAgentReplyKind, PendingReplyResolution};
use crate::events::agent_reply;
use crate::panels::{ActivePanel, CommandResultTone, ContextPanel};
use crate::slash::command_output;

use super::start::send_failed;
use super::{PendingReplyEvent, PendingReplyPayload, PendingReplySender, ReplyResult};

pub(crate) async fn handle_pending_reply(
    app: &mut App,
    event: PendingReplyEvent,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
) {
    let kind = event.kind();
    let generation = event.generation();
    let payload = match event.payload {
        PendingReplyPayload::McpDiscovery { result } => {
            handle_mcp_discovery(app, generation, result, op_tx, pending_tx).await;
            return;
        }
        payload => payload,
    };
    let resolution = app.finish_agent_reply(generation, kind);
    if matches!(resolution, PendingReplyResolution::Stale) {
        command_output(
            app,
            kind.command_name(),
            None,
            CommandResultTone::Info,
            format!("Ignored stale {} reply.", kind.label()),
        );
        return;
    }

    match payload {
        PendingReplyPayload::ModelChange { result } => {
            handle_command_result(
                app,
                resolution,
                "model",
                None,
                "Model change",
                result,
                |app, resolved| {
                    // The agent echoes back what it actually adopted; a rebuild
                    // that resolved no model leaves the selection alone.
                    if let Some(resolved) = &resolved {
                        app.settings.model = Some(resolved.clone());
                        app.persist_model(resolved);
                    }
                    format!("Model: {}", app.model_label())
                },
            );
        }
        PendingReplyPayload::ConfigReload {
            success_message,
            commit,
            result,
        } => {
            let failed = !matches!(&result, Ok(Ok(_)));
            handle_command_result(
                app,
                resolution,
                "config",
                None,
                "Config reload",
                result,
                |app, resolved| {
                    if let Some(commit) = commit {
                        app.settings.config = Arc::new(commit.runtime);
                        app.settings.global_config = Arc::new(commit.global);
                        app.resync_from_config();
                    }
                    if resolved.is_some() && resolved != app.settings.model {
                        app.settings.model = resolved;
                    }
                    success_message.unwrap_or_default()
                },
            );
            if failed {
                // Bundle construction may have touched process-live capability
                // knobs before returning an error. Restore them from the App's
                // still-authoritative config snapshot.
                app.resync_from_config();
            }
        }
        PendingReplyPayload::ProfileChange { profile, result } => {
            let failed = !matches!(&result, Ok(Ok(_)));
            handle_command_result(
                app,
                resolution,
                "profile",
                Some(profile.as_str()),
                "Profile change",
                result,
                |app, resolved| {
                    if resolved.is_some() && resolved != app.settings.model {
                        app.settings.model = resolved;
                    }
                    app.apply_profile(&profile)
                },
            );
            if failed {
                app.resync_from_config();
            }
        }
        PendingReplyPayload::McpApplied {
            server_count,
            result,
        } => {
            let failed = !matches!(&result, Ok(Ok(_)));
            handle_command_result(
                app,
                resolution,
                "mcp",
                Some("reload"),
                "MCP reload",
                result,
                |app, resolved| {
                    if resolved.is_some() && resolved != app.settings.model {
                        app.settings.model = resolved;
                    }
                    format!("MCP reloaded: {server_count} server(s).")
                },
            );
            if failed {
                app.resync_from_config();
            }
        }
        PendingReplyPayload::SessionLoad {
            session_id,
            prompts,
            result,
        } => {
            handle_command_result(
                app,
                resolution,
                "session",
                Some(session_id.as_str()),
                "Session load",
                result,
                |app, ()| {
                    app.session_id = Some(session_id.clone());
                    // A loaded session starts at the configured default.
                    app.reset_session_settings();
                    app.seed_input_history(prompts);
                    format!("Session loaded: {session_id}")
                },
            );
        }
        PendingReplyPayload::Compact { result } => {
            handle_command_result(
                app,
                resolution,
                "compact",
                None,
                "Compact",
                result,
                |_app, (before, after)| format!("Compacted: {before} -> {after} messages."),
            );
        }
        PendingReplyPayload::ContextReport { result } => match result {
            Ok(breakdown) => {
                if matches!(resolution, PendingReplyResolution::Active) {
                    app.panel =
                        ActivePanel::Context(ContextPanel::new(app.model_label(), &breakdown));
                } else {
                    command_output(
                        app,
                        "context",
                        None,
                        CommandResultTone::Info,
                        "Context report arrived after the wait was abandoned.",
                    );
                }
            }
            Err(reason) => command_output(
                app,
                "context",
                None,
                CommandResultTone::Error,
                format!("Context report {reason}."),
            ),
        },
        PendingReplyPayload::McpDiscovery { .. } => {}
    }
}

async fn handle_mcp_discovery(
    app: &mut App,
    generation: u64,
    result: Result<usize, String>,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
) {
    let is_current = generation == app.pending_reply.generation
        && app.pending_reply.pending.is_some_and(|pending| {
            pending.generation == generation && pending.kind == PendingAgentReplyKind::McpReload
        });
    if !is_current {
        let _ = app.finish_agent_reply(generation, PendingAgentReplyKind::McpReload);
        command_output(
            app,
            "mcp",
            Some("reload"),
            CommandResultTone::Info,
            "Ignored stale MCP reload result.",
        );
        return;
    }

    let server_count = match result {
        Ok(server_count) => server_count,
        Err(error) => {
            let _ = app.finish_agent_reply(generation, PendingAgentReplyKind::McpReload);
            command_output(
                app,
                "mcp",
                Some("reload"),
                CommandResultTone::Error,
                format!("MCP reload failed: {error}"),
            );
            return;
        }
    };

    // Snapshot only after async discovery has completed. The pending MCP
    // operation holds the config-mutation barrier, so this is both the newest
    // App config and the exact state that may safely be rebuilt.
    let cfg = (*app.settings.config).clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    if op_tx
        .send(AgentOp::ReloadConfig {
            cfg,
            session_id: app.conversation_id(),
            reply: tx,
        })
        .await
        .is_err()
    {
        send_failed(app, generation, PendingAgentReplyKind::McpReload);
        return;
    }
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = agent_reply(rx).await;
        let _ = pending_tx.send(PendingReplyEvent::new(
            generation,
            PendingReplyPayload::McpApplied {
                server_count,
                result,
            },
        ));
    });
}

/// Report a settled agent operation as the command row of the command that
/// started it (`✓ title (value)` + message). Success, failure, and the
/// abandoned-wait cases all use that one shape, so a `/model x`, a pick in the
/// model panel, and a late reply read the same in the transcript.
fn handle_command_result<T, E: std::fmt::Display>(
    app: &mut App,
    resolution: PendingReplyResolution,
    title: &str,
    value: Option<&str>,
    label: &str,
    result: ReplyResult<Result<T, E>>,
    on_ok: impl FnOnce(&mut App, T) -> String,
) {
    let abandoned = matches!(resolution, PendingReplyResolution::Abandoned);
    match result {
        Ok(Ok(resolved)) => {
            let message = on_ok(app, resolved);
            if abandoned {
                command_output(
                    app,
                    title,
                    value,
                    CommandResultTone::Info,
                    format!("{label} completed after the wait was abandoned."),
                );
            } else if !message.is_empty() {
                command_output(app, title, value, CommandResultTone::Success, message);
            }
        }
        Ok(Err(error)) => command_output(
            app,
            title,
            value,
            CommandResultTone::Error,
            format!("{label} failed: {error}"),
        ),
        Err(reason) => command_output(
            app,
            title,
            value,
            CommandResultTone::Error,
            format!("{label} {reason}."),
        ),
    }
}
