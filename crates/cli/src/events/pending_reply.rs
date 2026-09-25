use engine::ContextBreakdown;
use tokio::sync::mpsc;

use crate::app::PendingEngineReplyKind;

mod complete;
mod start;

pub(crate) use complete::handle_pending_reply;
pub(crate) use start::{
    start_compact, start_config_reload, start_context_report, start_mcp_reload, start_model_change,
    start_profile_change, start_session_load,
};

pub(crate) type PendingReplySender = mpsc::UnboundedSender<PendingReplyEvent>;

#[derive(Debug)]
pub(crate) struct PendingReplyEvent {
    generation: u64,
    payload: PendingReplyPayload,
}

#[derive(Debug)]
pub(super) enum PendingReplyPayload {
    ModelChange {
        result: ReplyResult<Result<Option<model::ModelRef>, String>>,
    },
    ConfigReload {
        success_message: Option<String>,
        commit: Option<Box<ConfigCommit>>,
        result: ReplyResult<Result<Option<model::ModelRef>, String>>,
    },
    ProfileChange {
        profile: String,
        result: ReplyResult<Result<Option<model::ModelRef>, String>>,
    },
    McpDiscovery {
        result: Result<usize, String>,
    },
    McpApplied {
        server_count: usize,
        result: ReplyResult<Result<Option<model::ModelRef>, String>>,
    },
    SessionLoad {
        session_id: String,
        prompts: Vec<String>,
        result: ReplyResult<Result<(), String>>,
    },
    Compact {
        result: ReplyResult<Result<(usize, usize), String>>,
    },
    ContextReport {
        result: ReplyResult<ContextBreakdown>,
    },
}

type ReplyResult<T> = Result<T, &'static str>;

#[derive(Debug)]
pub(crate) struct ConfigCommit {
    runtime: config::Config,
    global: config::Config,
}

impl ConfigCommit {
    pub(crate) fn new(runtime: config::Config, global: config::Config) -> Self {
        Self { runtime, global }
    }
}

impl PendingReplyEvent {
    fn new(generation: u64, payload: PendingReplyPayload) -> Self {
        Self {
            generation,
            payload,
        }
    }

    fn generation(&self) -> u64 {
        self.generation
    }

    fn kind(&self) -> PendingEngineReplyKind {
        match &self.payload {
            PendingReplyPayload::ModelChange { .. } => PendingEngineReplyKind::ModelChange,
            PendingReplyPayload::ConfigReload { .. } => PendingEngineReplyKind::ConfigReload,
            PendingReplyPayload::ProfileChange { .. } => PendingEngineReplyKind::ProfileChange,
            PendingReplyPayload::McpDiscovery { .. } | PendingReplyPayload::McpApplied { .. } => {
                PendingEngineReplyKind::McpReload
            }
            PendingReplyPayload::SessionLoad { .. } => PendingEngineReplyKind::SessionLoad,
            PendingReplyPayload::Compact { .. } => PendingEngineReplyKind::Compact,
            PendingReplyPayload::ContextReport { .. } => PendingEngineReplyKind::ContextReport,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use engine::EngineOp;
    use std::sync::Arc;

    fn test_app() -> App {
        App::new(
            Some("openai:old".parse().unwrap()),
            Arc::new(config::Config::default()),
            Arc::new(config::Config::default()),
            None,
            Vec::new(),
        )
    }

    async fn deliver(app: &mut App, event: PendingReplyEvent) {
        let (op_tx, _op_rx) = mpsc::channel(8);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        handle_pending_reply(app, event, &op_tx, &pending_tx).await;
    }

    #[tokio::test]
    async fn active_reply_applies_continuation() {
        let mut app = test_app();
        let generation = app
            .begin_engine_reply(PendingEngineReplyKind::ModelChange)
            .unwrap();

        deliver(
            &mut app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::ModelChange {
                    result: Ok(Ok(Some("openai:new".parse().unwrap()))),
                },
            ),
        )
        .await;

        assert_eq!(app.settings.model, Some("openai:new".parse().unwrap()));
        assert!(app.pending_reply.pending.is_none());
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

    #[tokio::test]
    async fn abandoned_late_reply_still_applies_authoritative_state() {
        let mut app = test_app();
        let generation = app
            .begin_engine_reply(PendingEngineReplyKind::ModelChange)
            .unwrap();
        app.abandon_engine_reply_wait();

        deliver(
            &mut app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::ModelChange {
                    result: Ok(Ok(Some("openai:late".parse().unwrap()))),
                },
            ),
        )
        .await;

        assert_eq!(app.settings.model, Some("openai:late".parse().unwrap()));
        assert!(app.pending_reply.pending.is_none());
    }

    #[tokio::test]
    async fn stale_reply_cannot_clobber_newer_state() {
        let mut app = test_app();
        let generation = app
            .begin_engine_reply(PendingEngineReplyKind::ModelChange)
            .unwrap();
        app.settings.model = Some("openai:user-choice".parse().unwrap());
        app.invalidate_pending_engine_reply();

        deliver(
            &mut app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::ModelChange {
                    result: Ok(Ok(Some("openai:stale".parse().unwrap()))),
                },
            ),
        )
        .await;

        assert_eq!(
            app.settings.model,
            Some("openai:user-choice".parse().unwrap())
        );
        assert!(app.pending_reply.pending.is_none());
    }

    #[tokio::test]
    async fn model_change_failure_keeps_error_semantics() {
        let mut app = test_app();
        let generation = app
            .begin_engine_reply(PendingEngineReplyKind::ModelChange)
            .unwrap();

        deliver(
            &mut app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::ModelChange {
                    result: Ok(Err("invalid model".to_string())),
                },
            ),
        )
        .await;

        assert!(matches!(
            app.conversation.pending_blocks.last(),
            Some(crate::turn::TurnBlock::ToolCall {
                name,
                status: crate::turn::ToolStatus::Error,
                result: Some(result),
                ..
            }) if name == "model" && result.contains("Model change failed: invalid model")
        ));
    }

    #[tokio::test]
    async fn external_config_commit_waits_for_successful_engine_reply() {
        let mut app = test_app();
        let generation = app
            .begin_engine_reply(PendingEngineReplyKind::ConfigReload)
            .unwrap();
        let runtime = config::Config {
            profile: Some("claude".to_string()),
            ..config::Config::default()
        };
        let global = runtime.clone();

        deliver(
            &mut app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::ConfigReload {
                    success_message: None,
                    commit: Some(Box::new(ConfigCommit::new(runtime, global))),
                    result: Ok(Err("bad provider".to_string())),
                },
            ),
        )
        .await;

        assert!(app.settings.config.profile.is_none());
        assert!(app.settings.global_config.profile.is_none());

        let generation = app
            .begin_engine_reply(PendingEngineReplyKind::ConfigReload)
            .unwrap();
        let runtime = config::Config {
            profile: Some("claude".to_string()),
            ..config::Config::default()
        };
        let global = runtime.clone();
        deliver(
            &mut app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::ConfigReload {
                    success_message: None,
                    commit: Some(Box::new(ConfigCommit::new(runtime, global))),
                    result: Ok(Ok(Some("openai:old".parse().unwrap()))),
                },
            ),
        )
        .await;

        assert_eq!(app.settings.config.profile.as_deref(), Some("claude"));
        assert_eq!(
            app.settings.global_config.profile.as_deref(),
            Some("claude")
        );
    }

    #[tokio::test]
    async fn failed_profile_rebuild_does_not_commit_tui_state() {
        let mut app = test_app();
        let (op_tx, mut op_rx) = mpsc::channel(2);
        let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();

        assert!(
            start_profile_change(
                &mut app,
                &op_tx,
                &pending_tx,
                capability_profile::Profile::Claude,
            )
            .await
        );
        assert!(app.settings.config.profile.is_none());
        let EngineOp::ReloadConfig { cfg, reply, .. } = op_rx.recv().await.unwrap() else {
            panic!("expected profile ReloadConfig");
        };
        assert_eq!(cfg.profile.as_deref(), Some("claude"));
        reply.send(Err("rebuild failed".to_string())).unwrap();
        let event = pending_rx.recv().await.unwrap();
        handle_pending_reply(&mut app, event, &op_tx, &pending_tx).await;

        assert!(app.settings.config.profile.is_none());
        assert!(app.settings.global_config.profile.is_none());
        assert!(app.pending_reply.pending.is_none());
    }

    #[tokio::test]
    async fn mcp_completion_rebuilds_from_latest_app_config() {
        let mut app = test_app();
        let generation = app
            .begin_engine_reply(PendingEngineReplyKind::McpReload)
            .unwrap();
        let mut latest = (*app.settings.config).clone();
        latest.profile = Some("claude".to_string());
        app.settings.config = Arc::new(latest);
        let (op_tx, mut op_rx) = mpsc::channel(2);
        let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();

        handle_pending_reply(
            &mut app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::McpDiscovery { result: Ok(3) },
            ),
            &op_tx,
            &pending_tx,
        )
        .await;

        let EngineOp::ReloadConfig { cfg, reply, .. } = op_rx.recv().await.unwrap() else {
            panic!("expected MCP ReloadConfig");
        };
        assert_eq!(cfg.profile.as_deref(), Some("claude"));
        reply.send(Ok(Some("openai:old".parse().unwrap()))).unwrap();
        let event = pending_rx.recv().await.unwrap();
        handle_pending_reply(&mut app, event, &op_tx, &pending_tx).await;
        assert!(app.pending_reply.pending.is_none());
        assert!(matches!(
            app.conversation.pending_blocks.last(),
            Some(crate::turn::TurnBlock::ToolCall {
                name,
                args,
                status: crate::turn::ToolStatus::Done,
                result: Some(result),
                ..
            }) if name == "mcp"
                && args["value"] == "reload"
                && result.contains("MCP reloaded: 3 server(s).")
        ));
    }
}
