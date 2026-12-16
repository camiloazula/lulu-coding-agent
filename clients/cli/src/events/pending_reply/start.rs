//! Start reply-bearing agent operations without blocking the event loop.

use std::sync::Arc;

use agent::AgentOp;
use tokio::sync::mpsc;

use crate::app::{App, PendingAgentReplyKind, QueuedReload};
use crate::events::{agent_reply, session_user_prompts};
use crate::slash::{error_msg, sys_msg};

use super::{ConfigCommit, PendingReplyEvent, PendingReplyPayload, PendingReplySender};

fn busy(app: &mut App, kind: PendingAgentReplyKind) -> bool {
    if let Some(label) = app.pending_agent_reply_label() {
        let words = if kind == PendingAgentReplyKind::ConfigReload {
            // It is not lost: it goes out with the next reload that starts.
            format!("Still waiting for {label}; the config reload follows it.")
        } else {
            format!(
                "Still waiting for {label}; cannot start {} yet. Press Esc to abandon the wait.",
                kind.label()
            )
        };
        sys_msg(app, words);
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
    app.pending_reply.sent_providers =
        Some(app.settings.config.providers.keys().cloned().collect());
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
        let result = agent_reply(rx)
            .await
            .map(|answer| answer.map_err(|error| error.to_string()));
        let _ = pending_tx.send(PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ModelChange { result },
        ));
    });
}

/// Ask the agent to rebuild from `cfg`. `renames` are the providers `cfg`
/// renames, `(from, to)`: the agent moves each session's effort with the name
/// once it has rebuilt, and the reply moves the TUI's own copy
/// (`App::agent_adopted`). A reload `begin` refuses (another reply is pending)
/// sends nothing now and moves nothing, so the two sides stay as they were; one
/// the TUI made itself is kept, and goes out with the next reload that starts
/// (its renames and its message joining that one's), so the agent hears of
/// renames in the order they happened.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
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
        // A reload read from disk is read again; one the TUI made itself (its
        // config is ahead of the agent's) waits for the slot and is sent then.
        match commit {
            Some(_) => app.settings.config_reload_wanted = true,
            None => queue_reload(app, success_message, renames),
        }
        return false;
    };
    let owed = app.pending_reply.queued_reload.take().unwrap_or_default();
    app.pending_reply.owed_message.clone_from(&owed.message);
    let folded = owed.then(QueuedReload {
        message: success_message,
        renames,
    });
    let (success_message, renames) = (folded.message, folded.renames);
    app.pending_reply.sent_providers = Some(cfg.providers.keys().cloned().collect());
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
        let result = agent_reply(rx)
            .await
            .map(|answer| answer.map_err(|error| error.to_string()));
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

/// Remember a reload `begin` refused, to send when the slot is free
/// ([`start_queued_reload`]): the config it carries is the TUI's own, which the
/// agent has not seen. It joins one already waiting.
fn queue_reload(
    app: &mut App,
    message: Option<String>,
    renames: Vec<(agent::ProviderName, agent::ProviderName)>,
) {
    let later = QueuedReload { message, renames };
    app.pending_reply.queued_reload = Some(match app.pending_reply.queued_reload.take() {
        Some(waiting) => waiting.then(later),
        None => later,
    });
}

/// Send the reload that was skipped for a pending reply, once nothing is
/// pending: the config is the TUI's as it is now (a deletion or a setting made
/// meanwhile is in it), its renames and its message those of the skipped ones.
pub(super) async fn start_queued_reload(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
) {
    if app.pending_reply.pending.is_some() {
        return;
    }
    let Some(queued) = app.pending_reply.queued_reload.take() else {
        return;
    };
    let cfg = (*app.settings.config).clone();
    let _ = start_config_reload(
        app,
        op_tx,
        pending_tx,
        cfg,
        queued.message,
        None,
        queued.renames,
    )
    .await;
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
        let result = mcp
            .reload_global(cfg)
            .await
            .map(|statuses| statuses.len())
            .map_err(|error| error.to_string());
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
    // A saved session runs in the folder it was saved in, and this agent works
    // in the folder lulu started in: one saved elsewhere is opened there
    // (`lulu --session <id>`), never here. One that recorded no folder runs
    // here, and is said.
    if let Some(here) = app.settings.workspace_dirs.first().cloned() {
        let memory = Arc::clone(&app.settings.capabilities.memory);
        if let Some(meta) = memory.session_meta(&session_id).await {
            match agent::session_folder::load_here(&session_id, &meta.cwd, &here) {
                Ok(notice) => {
                    if let Some(notice) = notice {
                        sys_msg(app, notice);
                    }
                }
                Err(refusal) => {
                    let _ = app.finish_agent_reply(generation, PendingAgentReplyKind::SessionLoad);
                    error_msg(app, refusal.to_string());
                    return;
                }
            }
        }
    }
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
        let saved = crate::scrollback::resume::Saved::read(memory.as_ref(), &session_id).await;
        let prompts = session_user_prompts(&saved.messages);
        let result = agent_reply(rx)
            .await
            .map(|answer| answer.map_err(|error| error.to_string()));
        let _ = pending_tx.send(PendingReplyEvent::new(
            generation,
            PendingReplyPayload::SessionLoad {
                session_id,
                prompts,
                saved,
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
        let result = rx
            .await
            .map_err(|_| "aborted")
            .map(|answer| answer.map_err(|error| error.to_string()));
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
/// Open the card for `shown` and ask the side agent `asked`: the same words,
/// unless a chip in `shown` stands for a pasted text (§9.17).
pub(crate) fn start_aside(
    app: &mut App,
    pending_tx: &PendingReplySender,
    shown: &str,
    asked: String,
) {
    let id = app.open_aside(shown);
    let cfg = Arc::clone(&app.settings.config);
    let model = app.settings.model.clone();
    let memory = Arc::clone(&app.settings.capabilities.memory);
    let session_id = app.conversation_id();
    let question = asked;
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = crate::aside::ask(cfg, model, memory, session_id, question).await;
        let _ = pending_tx.send(PendingReplyEvent::new(
            id,
            PendingReplyPayload::Aside { result },
        ));
    });
}

/// A key an MCP server is owed was edited (`agent::server_keys`): the
/// keyring is being written on a thread of its own. When it answers, say what
/// it did. No pending slot is held: nothing else waits on a key.
pub(crate) fn start_server_key(pending_tx: &PendingReplySender, done: agent::server_keys::Done) {
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let said = done.await;
        let _ = pending_tx.send(PendingReplyEvent::server_keys(Some(said)));
    });
}
