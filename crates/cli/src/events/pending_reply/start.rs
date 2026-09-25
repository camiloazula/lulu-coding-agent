//! Start reply-bearing engine operations without blocking the event loop.

use engine::EngineOp;
use tokio::sync::mpsc;

use crate::app::{App, PendingEngineReplyKind};
use crate::events::{engine_reply, session_user_prompts};
use crate::panels::CommandResultTone;
use crate::slash::command_output;

use super::{ConfigCommit, PendingReplyEvent, PendingReplyPayload, PendingReplySender};

fn busy(app: &mut App, kind: PendingEngineReplyKind) -> bool {
    if let Some(label) = app.pending_engine_reply_label() {
        command_output(
            app,
            kind.command_name(),
            None,
            CommandResultTone::Warning,
            format!(
                "Still waiting for {label}; cannot start {} yet. Press Esc to abandon the wait.",
                kind.label()
            ),
        );
        true
    } else {
        false
    }
}

fn begin(app: &mut App, kind: PendingEngineReplyKind) -> Option<u64> {
    if busy(app, kind) {
        None
    } else {
        app.begin_engine_reply(kind)
    }
}

pub(super) fn send_failed(app: &mut App, generation: u64, kind: PendingEngineReplyKind) {
    let _ = app.finish_engine_reply(generation, kind);
    command_output(
        app,
        kind.command_name(),
        None,
        CommandResultTone::Error,
        format!("{} could not be sent to the engine.", kind.label()),
    );
}

pub(crate) async fn start_model_change(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    pending_tx: &PendingReplySender,
    model: model::ModelRef,
) {
    let Some(generation) = begin(app, PendingEngineReplyKind::ModelChange) else {
        return;
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    let cfg = Some((*app.settings.config).clone());
    if op_tx
        .send(EngineOp::SetModel {
            model,
            cfg,
            session_id: app.conversation_id(),
            reply: tx,
        })
        .await
        .is_err()
    {
        send_failed(app, generation, PendingEngineReplyKind::ModelChange);
        return;
    }
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = engine_reply(rx).await;
        let _ = pending_tx.send(PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ModelChange { result },
        ));
    });
}

pub(crate) async fn start_config_reload(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    pending_tx: &PendingReplySender,
    cfg: config::Config,
    success_message: Option<String>,
    commit: Option<ConfigCommit>,
) -> bool {
    let Some(generation) = begin(app, PendingEngineReplyKind::ConfigReload) else {
        return false;
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    if op_tx
        .send(EngineOp::ReloadConfig {
            cfg,
            session_id: app.conversation_id(),
            reply: tx,
        })
        .await
        .is_err()
    {
        send_failed(app, generation, PendingEngineReplyKind::ConfigReload);
        return false;
    }
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = engine_reply(rx).await;
        let _ = pending_tx.send(PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ConfigReload {
                success_message,
                commit: commit.map(Box::new),
                result,
            },
        ));
    });
    true
}

/// Stage a profile change in an engine rebuild. The App/global config and live
/// profile are committed only after the engine acknowledges the candidate;
/// failed rebuilds therefore leave every TUI-side surface on the old profile.
pub(crate) async fn start_profile_change(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    pending_tx: &PendingReplySender,
    profile: capability_profile::Profile,
) -> bool {
    let Some(generation) = begin(app, PendingEngineReplyKind::ProfileChange) else {
        return false;
    };
    let mut cfg = (*app.settings.config).clone();
    capability_profile::set_config_profile(&mut cfg, profile);
    let profile = profile.as_str().to_string();
    let (tx, rx) = tokio::sync::oneshot::channel();
    if op_tx
        .send(EngineOp::ReloadConfig {
            cfg,
            session_id: app.conversation_id(),
            reply: tx,
        })
        .await
        .is_err()
    {
        send_failed(app, generation, PendingEngineReplyKind::ProfileChange);
        return false;
    }
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = engine_reply(rx).await;
        let _ = pending_tx.send(PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ProfileChange { profile, result },
        ));
    });
    true
}

/// Reserve the config mutation lane for the whole asynchronous MCP reload.
/// Discovery happens in the background; once it completes, the event-loop
/// handler snapshots the then-current App config and starts an acknowledged
/// engine rebuild under the same pending operation.
pub(crate) fn start_mcp_reload(app: &mut App, pending_tx: &PendingReplySender) -> bool {
    let Some(generation) = begin(app, PendingEngineReplyKind::McpReload) else {
        return false;
    };
    let cfg = (*app.settings.config).clone();
    let mcp = app.settings.capabilities.mcp.clone();
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = mcp.reload_global(cfg).await.map(|statuses| statuses.len());
        let _ = pending_tx.send(PendingReplyEvent::new(
            generation,
            PendingReplyPayload::McpDiscovery { result },
        ));
    });
    true
}

pub(crate) async fn start_session_load(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    pending_tx: &PendingReplySender,
    session_id: String,
) {
    let Some(generation) = begin(app, PendingEngineReplyKind::SessionLoad) else {
        return;
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    if op_tx
        .send(EngineOp::LoadSession {
            session_id: session_id.clone(),
            reply: tx,
        })
        .await
        .is_err()
    {
        send_failed(app, generation, PendingEngineReplyKind::SessionLoad);
        return;
    }
    let pending_tx = pending_tx.clone();
    let memory = app.settings.capabilities.memory.clone();
    tokio::spawn(async move {
        let prompts = memory
            .load_transcript(&session_id)
            .await
            .map(|msgs| session_user_prompts(&msgs))
            .unwrap_or_default();
        let result = engine_reply(rx).await;
        let _ = pending_tx.send(PendingReplyEvent::new(
            generation,
            PendingReplyPayload::SessionLoad {
                session_id,
                prompts,
                result,
            },
        ));
    });
}

pub(crate) async fn start_compact(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    pending_tx: &PendingReplySender,
) {
    let Some(generation) = begin(app, PendingEngineReplyKind::Compact) else {
        return;
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    if op_tx
        .send(EngineOp::Compact {
            session_id: app.conversation_id(),
            reply: tx,
        })
        .await
        .is_err()
    {
        send_failed(app, generation, PendingEngineReplyKind::Compact);
        return;
    }
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = rx.await.map_err(|_| "aborted");
        let _ = pending_tx.send(PendingReplyEvent::new(
            generation,
            PendingReplyPayload::Compact { result },
        ));
    });
}

pub(crate) async fn start_context_report(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    pending_tx: &PendingReplySender,
) {
    let Some(generation) = begin(app, PendingEngineReplyKind::ContextReport) else {
        return;
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    if op_tx
        .send(EngineOp::ContextReport {
            session_id: app.conversation_id(),
            reply: tx,
        })
        .await
        .is_err()
    {
        send_failed(app, generation, PendingEngineReplyKind::ContextReport);
        return;
    }
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = engine_reply(rx).await;
        let _ = pending_tx.send(PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ContextReport { result },
        ));
    });
}
