//! Start reply-bearing agent operations without blocking the event loop.

use std::sync::Arc;

use agent::AgentOp;
use tokio::sync::mpsc;

use crate::app::{App, PendingAgentReplyKind};
use crate::events::{agent_reply, session_user_prompts};
use crate::slash::{error_msg, sys_msg};

use super::{ConfigCommit, PendingReplyEvent, PendingReplyPayload, PendingReplySender};

fn busy(app: &mut App, kind: PendingAgentReplyKind) -> bool {
    if let Some(label) = app.pending_agent_reply_label() {
        sys_msg(
            app,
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

fn begin(app: &mut App, kind: PendingAgentReplyKind) -> Option<u64> {
    if busy(app, kind) {
        None
    } else {
        app.begin_agent_reply(kind)
    }
}

pub(super) fn send_failed(app: &mut App, generation: u64, kind: PendingAgentReplyKind) {
    let _ = app.finish_agent_reply(generation, kind);
    error_msg(
        app,
        format!("{} could not be sent to the agent.", kind.label()),
    );
}

pub(crate) async fn start_model_change(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    model: agent::ModelRef,
) {
    let Some(generation) = begin(app, PendingAgentReplyKind::ModelChange) else {
        return;
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    let cfg = Some((*app.settings.config).clone());
    if op_tx
        .send(AgentOp::SetModel {
            model,
            cfg,
            session_id: app.conversation_id(),
            reply: tx,
        })
        .await
        .is_err()
    {
        send_failed(app, generation, PendingAgentReplyKind::ModelChange);
        return;
    }
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = agent_reply(rx).await;
        let _ = pending_tx.send(PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ModelChange { result },
        ));
    });
}

/// Ask the agent to rebuild from `cfg`. `renames` are the providers `cfg`
/// renames, `(from, to)`: the agent moves each session's effort with the name
/// once it has rebuilt, and the reply moves the TUI's own copy
/// (`App::rename_session_efforts`). A reload `begin` refuses (another reply is
/// pending) sends nothing and moves nothing, so the two sides stay as they
/// were.
pub(crate) async fn start_config_reload(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    cfg: agent::Config,
    success_message: Option<String>,
    commit: Option<ConfigCommit>,
    renames: Vec<(agent::ProviderName, agent::ProviderName)>,
) -> bool {
    let Some(generation) = begin(app, PendingAgentReplyKind::ConfigReload) else {
        return false;
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    if op_tx
        .send(AgentOp::ReloadConfig {
            cfg,
            renames: renames.clone(),
            session_id: app.conversation_id(),
            reply: tx,
        })
        .await
        .is_err()
    {
        send_failed(app, generation, PendingAgentReplyKind::ConfigReload);
        return false;
    }
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = agent_reply(rx).await;
        let _ = pending_tx.send(PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ConfigReload {
                success_message,
                commit: commit.map(Box::new),
                renames,
                result,
            },
        ));
    });
    true
}

/// Reserve the config mutation lane for the whole asynchronous MCP reload.
/// Discovery happens in the background; once it completes, the event-loop
/// handler snapshots the then-current App config and starts an acknowledged
/// agent rebuild under the same pending operation.
pub(crate) fn start_mcp_reload(app: &mut App, pending_tx: &PendingReplySender) -> bool {
    let Some(generation) = begin(app, PendingAgentReplyKind::McpReload) else {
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
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    session_id: String,
) {
    let Some(generation) = begin(app, PendingAgentReplyKind::SessionLoad) else {
        return;
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    if op_tx
        .send(AgentOp::LoadSession {
            session_id: session_id.clone(),
            reply: tx,
        })
        .await
        .is_err()
    {
        send_failed(app, generation, PendingAgentReplyKind::SessionLoad);
        return;
    }
    app.pending_reply.loading = Some(crate::app::LoadingSession {
        id: session_id.clone(),
        settings: Vec::new(),
    });
    let pending_tx = pending_tx.clone();
    let memory = app.settings.capabilities.memory.clone();
    tokio::spawn(async move {
        let prompts = memory
            .load_transcript(&session_id)
            .await
            .map(|msgs| session_user_prompts(&msgs))
            .unwrap_or_default();
        let result = agent_reply(rx).await;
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
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
) {
    let Some(generation) = begin(app, PendingAgentReplyKind::Compact) else {
        return;
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    if op_tx
        .send(AgentOp::Compact {
            session_id: app.conversation_id(),
            reply: tx,
        })
        .await
        .is_err()
    {
        send_failed(app, generation, PendingAgentReplyKind::Compact);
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
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
) {
    let Some(generation) = begin(app, PendingAgentReplyKind::ContextReport) else {
        return;
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    if op_tx
        .send(AgentOp::ContextReport {
            session_id: app.conversation_id(),
            reply: tx,
        })
        .await
        .is_err()
    {
        send_failed(app, generation, PendingAgentReplyKind::ContextReport);
        return;
    }
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = agent_reply(rx).await;
        let _ = pending_tx.send(PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ContextReport { result },
        ));
    });
}

/// Ask a side question (§9.17). The card opens at once; a side agent
/// (`crate::aside`) answers on its own task, and the answer comes back as a
/// [`PendingReplyPayload::Aside`] carrying the card's id. It takes no pending
/// slot and sends the session's agent nothing: it changes nothing, so it
/// waits for no other operation and none waits for it.
pub(crate) fn start_aside(app: &mut App, pending_tx: &PendingReplySender, question: &str) {
    let id = app.open_aside(question);
    let cfg = Arc::clone(&app.settings.config);
    let model = app.settings.model.clone();
    let memory = Arc::clone(&app.settings.capabilities.memory);
    let session_id = app.conversation_id();
    let question = question.to_string();
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = crate::aside::ask(cfg, model, memory, session_id, question).await;
        let _ = pending_tx.send(PendingReplyEvent::new(
            id,
            PendingReplyPayload::Aside { result },
        ));
    });
}
