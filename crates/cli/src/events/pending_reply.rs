use engine::{ContextBreakdown, EngineOp};
use tokio::sync::mpsc;

use crate::app::{App, PendingEngineReplyKind, PendingReplyResolution};
use crate::panels::{ActivePanel, ContextPanel};
use crate::slash::sys_msg;

use super::{engine_reply, session_user_prompts};

pub(crate) type PendingReplySender = mpsc::UnboundedSender<PendingReplyEvent>;

#[derive(Debug)]
pub(crate) enum PendingReplyEvent {
    ModelChange {
        generation: u64,
        result: ReplyResult<Result<String, String>>,
    },
    ConfigReload {
        generation: u64,
        announce: bool,
        result: ReplyResult<Result<String, String>>,
    },
    SessionLoad {
        generation: u64,
        session_id: String,
        prompts: Vec<String>,
        result: ReplyResult<Result<(), String>>,
    },
    Compact {
        generation: u64,
        result: ReplyResult<Result<(usize, usize), String>>,
    },
    ContextReport {
        generation: u64,
        result: ReplyResult<ContextBreakdown>,
    },
}

type ReplyResult<T> = Result<T, &'static str>;

impl PendingReplyEvent {
    fn generation(&self) -> u64 {
        match self {
            Self::ModelChange { generation, .. }
            | Self::ConfigReload { generation, .. }
            | Self::SessionLoad { generation, .. }
            | Self::Compact { generation, .. }
            | Self::ContextReport { generation, .. } => *generation,
        }
    }

    fn kind(&self) -> PendingEngineReplyKind {
        match self {
            Self::ModelChange { .. } => PendingEngineReplyKind::ModelChange,
            Self::ConfigReload { .. } => PendingEngineReplyKind::ConfigReload,
            Self::SessionLoad { .. } => PendingEngineReplyKind::SessionLoad,
            Self::Compact { .. } => PendingEngineReplyKind::Compact,
            Self::ContextReport { .. } => PendingEngineReplyKind::ContextReport,
        }
    }
}

fn busy(app: &mut App, kind: PendingEngineReplyKind) -> bool {
    if let Some(label) = app.pending_engine_reply_label() {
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

fn begin(app: &mut App, kind: PendingEngineReplyKind) -> Option<u64> {
    if busy(app, kind) {
        None
    } else {
        app.begin_engine_reply(kind)
    }
}

fn send_failed(app: &mut App, generation: u64, kind: PendingEngineReplyKind) {
    let _ = app.finish_engine_reply(generation, kind);
    sys_msg(
        app,
        format!("{} could not be sent to the engine.", kind.label()),
    );
}

pub(crate) async fn start_model_change(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    pending_tx: &PendingReplySender,
    model: String,
) {
    let Some(generation) = begin(app, PendingEngineReplyKind::ModelChange) else {
        return;
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    let cfg = Some((*app.config).clone());
    if op_tx
        .send(EngineOp::SetModel {
            model,
            cfg,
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
        let _ = pending_tx.send(PendingReplyEvent::ModelChange { generation, result });
    });
}

pub(crate) async fn start_config_reload(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    pending_tx: &PendingReplySender,
    cfg: config::Config,
    announce: bool,
) {
    let Some(generation) = begin(app, PendingEngineReplyKind::ConfigReload) else {
        return;
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    if op_tx
        .send(EngineOp::ReloadConfig { cfg, reply: tx })
        .await
        .is_err()
    {
        send_failed(app, generation, PendingEngineReplyKind::ConfigReload);
        return;
    }
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = engine_reply(rx).await;
        let _ = pending_tx.send(PendingReplyEvent::ConfigReload {
            generation,
            announce,
            result,
        });
    });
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
    tokio::spawn(async move {
        let prompts = sessions::load_session(&session_id)
            .await
            .map(|msgs| session_user_prompts(&msgs))
            .unwrap_or_default();
        let result = engine_reply(rx).await;
        let _ = pending_tx.send(PendingReplyEvent::SessionLoad {
            generation,
            session_id,
            prompts,
            result,
        });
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
    if op_tx.send(EngineOp::Compact { reply: tx }).await.is_err() {
        send_failed(app, generation, PendingEngineReplyKind::Compact);
        return;
    }
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = rx.await.map_err(|_| "aborted");
        let _ = pending_tx.send(PendingReplyEvent::Compact { generation, result });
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
        .send(EngineOp::ContextReport { reply: tx })
        .await
        .is_err()
    {
        send_failed(app, generation, PendingEngineReplyKind::ContextReport);
        return;
    }
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = engine_reply(rx).await;
        let _ = pending_tx.send(PendingReplyEvent::ContextReport { generation, result });
    });
}

pub(crate) fn handle_pending_reply(app: &mut App, event: PendingReplyEvent) {
    let kind = event.kind();
    let resolution = app.finish_engine_reply(event.generation(), kind);
    if matches!(resolution, PendingReplyResolution::Stale) {
        sys_msg(app, format!("Ignored stale {} reply.", kind.label()));
        return;
    }

    match event {
        PendingReplyEvent::ModelChange { result, .. } => {
            handle_result(app, resolution, "Model change", result, |app, resolved| {
                app.model_name.clone_from(&resolved);
                app.persist_model(&resolved);
                format!("Model: {resolved}")
            });
        }
        PendingReplyEvent::ConfigReload {
            announce, result, ..
        } => {
            handle_result(app, resolution, "Config reload", result, |app, resolved| {
                if !resolved.is_empty() && resolved != app.model_name {
                    app.model_name.clone_from(&resolved);
                }
                if announce {
                    "Config reloaded from disk.".to_string()
                } else {
                    String::new()
                }
            });
        }
        PendingReplyEvent::SessionLoad {
            session_id,
            prompts,
            result,
            ..
        } => {
            handle_result(app, resolution, "Session load", result, |app, ()| {
                app.session_id = Some(session_id.clone());
                app.seed_input_history(prompts);
                format!("Session loaded: {session_id}")
            });
        }
        PendingReplyEvent::Compact { result, .. } => {
            handle_result(
                app,
                resolution,
                "Compact",
                result,
                |_app, (before, after)| format!("Compacted: {before} -> {after} messages."),
            );
        }
        PendingReplyEvent::ContextReport { result, .. } => match result {
            Ok(breakdown) => {
                if matches!(resolution, PendingReplyResolution::Active) {
                    app.panel =
                        ActivePanel::Context(ContextPanel::new(app.model_name.clone(), &breakdown));
                } else {
                    sys_msg(app, "Context report arrived after the wait was abandoned.");
                }
            }
            Err(reason) => sys_msg(app, format!("Context report {reason}.")),
        },
    }
}

fn handle_result<T, E: std::fmt::Display>(
    app: &mut App,
    resolution: PendingReplyResolution,
    label: &str,
    result: ReplyResult<Result<T, E>>,
    on_ok: impl FnOnce(&mut App, T) -> String,
) {
    match result {
        Ok(Ok(value)) => {
            let message = on_ok(app, value);
            if matches!(resolution, PendingReplyResolution::Abandoned) {
                sys_msg(
                    app,
                    format!("{label} completed after the wait was abandoned."),
                );
            } else if !message.is_empty() {
                sys_msg(app, message);
            }
        }
        Ok(Err(error)) => sys_msg(app, format!("{label} failed: {error}")),
        Err(reason) => sys_msg(app, format!("{label} {reason}.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn test_app() -> App {
        App::new(
            "openai:old".to_string(),
            Arc::new(config::Config::default()),
            Arc::new(config::Config::default()),
            None,
            Vec::new(),
        )
    }

    #[test]
    fn active_reply_applies_continuation() {
        let mut app = test_app();
        let generation = app
            .begin_engine_reply(PendingEngineReplyKind::ModelChange)
            .unwrap();

        handle_pending_reply(
            &mut app,
            PendingReplyEvent::ModelChange {
                generation,
                result: Ok(Ok("openai:new".to_string())),
            },
        );

        assert_eq!(app.model_name, "openai:new");
        assert!(app.pending_engine_reply.is_none());
    }

    #[test]
    fn second_pending_reply_is_refused_while_first_is_in_flight() {
        let mut app = test_app();
        assert!(app
            .begin_engine_reply(PendingEngineReplyKind::ModelChange)
            .is_some());
        assert!(app
            .begin_engine_reply(PendingEngineReplyKind::Compact)
            .is_none());
    }

    #[test]
    fn abandoned_late_reply_still_applies_authoritative_state() {
        let mut app = test_app();
        let generation = app
            .begin_engine_reply(PendingEngineReplyKind::ModelChange)
            .unwrap();
        app.abandon_engine_reply_wait();

        handle_pending_reply(
            &mut app,
            PendingReplyEvent::ModelChange {
                generation,
                result: Ok(Ok("openai:late".to_string())),
            },
        );

        assert_eq!(app.model_name, "openai:late");
        assert!(app.pending_engine_reply.is_none());
    }

    #[test]
    fn stale_reply_cannot_clobber_newer_state() {
        let mut app = test_app();
        let generation = app
            .begin_engine_reply(PendingEngineReplyKind::ModelChange)
            .unwrap();
        app.model_name = "openai:user-choice".to_string();
        app.invalidate_pending_engine_reply();

        handle_pending_reply(
            &mut app,
            PendingReplyEvent::ModelChange {
                generation,
                result: Ok(Ok("openai:stale".to_string())),
            },
        );

        assert_eq!(app.model_name, "openai:user-choice");
        assert!(app.pending_engine_reply.is_none());
    }
}
