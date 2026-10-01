use agent::ContextBreakdown;
use tokio::sync::mpsc;

use crate::app::PendingAgentReplyKind;

mod complete;
mod start;

pub(crate) use complete::handle_pending_reply;
pub(crate) use start::{
    start_aside, start_compact, start_config_reload, start_context_report, start_mcp_reload,
    start_model_change, start_session_load,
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
        result: ReplyResult<Result<Option<agent::ModelRef>, String>>,
    },
    ConfigReload {
        success_message: Option<String>,
        commit: Option<Box<ConfigCommit>>,
        result: ReplyResult<Result<Option<agent::ModelRef>, String>>,
    },
    McpDiscovery {
        result: Result<usize, String>,
    },
    McpApplied {
        server_count: usize,
        result: ReplyResult<Result<Option<agent::ModelRef>, String>>,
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
    /// The answer to an aside (§9.17). It takes no pending slot, so the event
    /// carries the aside's id where the others carry a generation.
    Aside {
        result: Result<String, String>,
    },
}

type ReplyResult<T> = Result<T, &'static str>;

#[derive(Debug)]
pub(crate) struct ConfigCommit {
    runtime: agent::Config,
    global: agent::Config,
}

impl ConfigCommit {
    pub(crate) fn new(runtime: agent::Config, global: agent::Config) -> Self {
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

    /// The operation this answers, or `None` for an aside, which is not one.
    fn kind(&self) -> Option<PendingAgentReplyKind> {
        Some(match &self.payload {
            PendingReplyPayload::ModelChange { .. } => PendingAgentReplyKind::ModelChange,
            PendingReplyPayload::ConfigReload { .. } => PendingAgentReplyKind::ConfigReload,
            PendingReplyPayload::McpDiscovery { .. } | PendingReplyPayload::McpApplied { .. } => {
                PendingAgentReplyKind::McpReload
            }
            PendingReplyPayload::SessionLoad { .. } => PendingAgentReplyKind::SessionLoad,
            PendingReplyPayload::Compact { .. } => PendingAgentReplyKind::Compact,
            PendingReplyPayload::ContextReport { .. } => PendingAgentReplyKind::ContextReport,
            PendingReplyPayload::Aside { .. } => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use agent::AgentOp;
    use std::sync::Arc;

    fn test_app() -> App {
        App::new(
            Some("openai:old".parse().unwrap()),
            Arc::new(agent::Config::default()),
            Arc::new(agent::Config::default()),
            None,
            Vec::new(),
        )
    }

    async fn deliver(app: &mut App, event: PendingReplyEvent) {
        let (op_tx, _op_rx) = mpsc::channel(8);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        handle_pending_reply(app, event, &op_tx, &pending_tx).await;
    }

    /// An aside's answer lands on its card by id, with no pending slot
    /// involved: one held by a model change neither blocks it nor is
    /// touched by it, and the stale-reply check never sees it.
    #[tokio::test]
    async fn an_aside_answer_settles_its_card_beside_a_pending_operation() {
        use crate::app::aside::AsideStatus;

        let mut app = test_app();
        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::ModelChange)
            .unwrap();
        let id = app.open_aside("why?");
        // Both counters are at 1: the number alone cannot tell the two
        // apart, so the payload has to.
        assert_eq!(id, generation);

        deliver(
            &mut app,
            PendingReplyEvent::new(
                id,
                PendingReplyPayload::Aside {
                    result: Ok("Because.".to_string()),
                },
            ),
        )
        .await;

        assert_eq!(
            app.aside.as_ref().map(|aside| aside.status.clone()),
            Some(AsideStatus::Answered("Because.".to_string()))
        );
        assert_eq!(
            app.pending_reply.pending.map(|pending| pending.generation),
            Some(generation),
            "the model change is still pending"
        );
        assert!(
            !app.conversation.pending_blocks.iter().any(|block| matches!(
                block,
                crate::turn::TurnBlock::System { .. } | crate::turn::TurnBlock::Error { .. }
            )),
            "no stale-reply notice"
        );
    }

    /// A loaded session closes the aside card: it was about the conversation
    /// the TUI is leaving (§9.17).
    #[tokio::test]
    async fn a_loaded_session_closes_the_aside() {
        let mut app = test_app();
        app.open_aside("about the old one?");
        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::SessionLoad)
            .unwrap();

        deliver(
            &mut app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::SessionLoad {
                    session_id: "3fa2c1".to_string(),
                    prompts: Vec::new(),
                    result: Ok(Ok(())),
                },
            ),
        )
        .await;

        assert_eq!(app.session_id.as_deref(), Some("3fa2c1"));
        assert!(app.aside.is_none());
    }

    #[tokio::test]
    async fn active_reply_applies_continuation() {
        let mut app = test_app();
        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::ModelChange)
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

    /// Choosing a model keeps the settings sheet open, so the Effort tab
    /// opened after the swap lists the new provider's levels, not the ones
    /// the sheet opened with; with no model at first, it lists some at all.
    #[tokio::test]
    async fn a_model_swap_in_the_settings_sheet_changes_the_effort_tab() {
        use crate::events::keys::handle_key;
        use crate::panels::SettingsTab;
        use agent::providers::effort_level_names;
        use agent::Provider;
        use crossterm::event::{KeyCode, KeyEvent};

        for before in [Some("anthropic:claude-test"), None] {
            let mut app = test_app();
            app.settings.model = before.map(|model| model.parse().unwrap());
            crate::slash::info::open(&mut app, SettingsTab::Model, None);
            let generation = app
                .begin_agent_reply(PendingAgentReplyKind::ModelChange)
                .unwrap();
            deliver(
                &mut app,
                PendingReplyEvent::new(
                    generation,
                    PendingReplyPayload::ModelChange {
                        result: Ok(Ok(Some("openai:gpt-test".parse().unwrap()))),
                    },
                ),
            )
            .await;
            assert!(app.panel.is_open(), "{before:?}: the sheet stays open");

            handle_key(&mut app, KeyEvent::from(KeyCode::Right));
            handle_key(&mut app, KeyEvent::from(KeyCode::Right));

            assert_eq!(app.panel.settings_tab(), Some(SettingsTab::Effort));
            let rows: Vec<&str> = app
                .panel
                .sheet()
                .unwrap()
                .rows()
                .iter()
                .map(|row| row.id.as_str())
                .collect();
            assert_eq!(rows, effort_level_names(Provider::OpenAi), "{before:?}");
        }
    }

    /// The Effort tab reached before the swap's reply came in is built
    /// again on the next frame, from the provider the agent adopted.
    #[tokio::test]
    async fn an_effort_tab_open_while_the_model_swaps_follows_the_new_provider() {
        use crate::panels::SettingsTab;
        use agent::providers::effort_level_names;
        use agent::Provider;

        let mut app = test_app();
        app.settings.model = Some("anthropic:claude-test".parse().unwrap());
        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::ModelChange)
            .unwrap();
        crate::slash::info::open(&mut app, SettingsTab::Effort, None);
        let rows = |app: &App| -> Vec<String> {
            let sheet = app.panel.sheet().unwrap();
            sheet.rows().iter().map(|row| row.id.clone()).collect()
        };
        assert_eq!(rows(&app), effort_level_names(Provider::Anthropic));

        deliver(
            &mut app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::ModelChange {
                    result: Ok(Ok(Some("openai:gpt-test".parse().unwrap()))),
                },
            ),
        )
        .await;
        app.refresh_panel();

        assert_eq!(rows(&app), effort_level_names(Provider::OpenAi));
        assert_eq!(app.panel.settings_tab(), Some(SettingsTab::Effort));
    }

    #[test]
    fn second_pending_reply_is_refused_while_first_is_in_flight() {
        let mut app = test_app();
        assert!(app
            .begin_agent_reply(PendingAgentReplyKind::ModelChange)
            .is_some());
        assert!(app
            .begin_agent_reply(PendingAgentReplyKind::Compact)
            .is_none());
    }

    #[tokio::test]
    async fn abandoned_late_reply_still_applies_authoritative_state() {
        let mut app = test_app();
        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::ModelChange)
            .unwrap();
        app.abandon_agent_reply_wait();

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
            .begin_agent_reply(PendingAgentReplyKind::ModelChange)
            .unwrap();
        app.settings.model = Some("openai:user-choice".parse().unwrap());
        app.invalidate_pending_agent_reply();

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
            .begin_agent_reply(PendingAgentReplyKind::ModelChange)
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
            Some(crate::turn::TurnBlock::Error { text })
                if text.contains("Model change failed: invalid model")
        ));
    }

    #[tokio::test]
    async fn external_config_commit_waits_for_successful_agent_reply() {
        let mut app = test_app();
        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::ConfigReload)
            .unwrap();
        let runtime = agent::Config {
            profile: Some("claude".to_string()),
            ..agent::Config::default()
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
            .begin_agent_reply(PendingAgentReplyKind::ConfigReload)
            .unwrap();
        let runtime = agent::Config {
            profile: Some("claude".to_string()),
            ..agent::Config::default()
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
    async fn mcp_completion_rebuilds_from_latest_app_config() {
        let mut app = test_app();
        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::McpReload)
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

        let AgentOp::ReloadConfig { cfg, reply, .. } = op_rx.recv().await.unwrap() else {
            panic!("expected MCP ReloadConfig");
        };
        assert_eq!(cfg.profile.as_deref(), Some("claude"));
        reply.send(Ok(Some("openai:old".parse().unwrap()))).unwrap();
        let event = pending_rx.recv().await.unwrap();
        handle_pending_reply(&mut app, event, &op_tx, &pending_tx).await;
        assert!(app.pending_reply.pending.is_none());
        assert!(matches!(
            app.conversation.pending_blocks.last(),
            Some(crate::turn::TurnBlock::System { text })
                if text.contains("MCP reloaded: 3 server(s).")
        ));
    }
}
