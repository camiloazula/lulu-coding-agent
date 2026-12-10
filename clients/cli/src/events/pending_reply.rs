use agent::ContextBreakdown;
use tokio::sync::mpsc;

use crate::app::PendingAgentReplyKind;

mod complete;
mod key_write;
pub(crate) mod off_loop;
mod start;

pub(crate) use complete::handle_pending_reply;
pub(crate) use key_write::start_key_write;
pub(crate) use start::{
    start_aside, start_compact, start_config_reload, start_context_report, start_mcp_reload,
    start_model_change, start_server_key, start_session_load,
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
        /// The providers the reload renamed, `(from, to)`.
        renames: Vec<(agent::ProviderName, agent::ProviderName)>,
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
        /// The session as it was saved, whose last turns are printed once it
        /// loads (`scrollback::resume`).
        saved: crate::scrollback::resume::Saved,
        /// The words of taking the session out of the archive, when it was
        /// archived.
        result: ReplyResult<Result<Option<String>, String>>,
    },
    Compact {
        result: ReplyResult<Result<(usize, usize), String>>,
    },
    ContextReport {
        result: ReplyResult<ContextBreakdown>,
    },
    /// The OS keyring answered a provider's key write (§9.12). Applied even
    /// when the wait was stopped or the session changed: the keyring has the
    /// key by then.
    ProviderKey {
        job: Box<agent::provider_ops::KeyJob>,
        result: Result<agent::provider_ops::KeyAnswer, agent::credentials::CredentialError>,
    },
    /// The thread that read the config files and fetched the keys for an external
    /// edit answered (`events::config_reload`).
    ConfigRead {
        /// `ConfigWriter::saves` when the files were read.
        saves: u64,
        result: Box<super::config_reload::ConfigRead>,
    },
    /// The answer to an aside (§9.17). It takes no pending slot, so the event
    /// carries the aside's id where the others carry a generation.
    Aside {
        result: Result<String, String>,
    },
    /// The credential store answered, or a key an MCP server is owed was
    /// written or forgotten (`agent::server_keys`): the sheets read the new
    /// state from the book; `said` is what to tell the person, when there is
    /// something to. It takes no pending slot.
    ServerKeys {
        said: Option<agent::server_keys::Said>,
    },
}

type ReplyResult<T> = Result<T, &'static str>;

#[derive(Debug)]
pub(crate) struct ConfigCommit {
    runtime: agent::Config,
    global: agent::Config,
    /// How many saves the config writer had been handed when the documents
    /// above were read from disk.
    saves_at_read: u64,
}

impl ConfigCommit {
    /// Documents read from disk when the config writer had been handed
    /// `saves_at_read` saves (`ConfigWriter::saves`).
    pub(crate) fn new(runtime: agent::Config, global: agent::Config, saves_at_read: u64) -> Self {
        Self {
            runtime,
            global,
            saves_at_read,
        }
    }

    /// Whether this process saved its config after these documents were read:
    /// they are older than the live ones then, and replacing the live ones
    /// would take that save's settings out of memory (and out of the next save).
    pub(crate) fn is_stale(&self, writer: &agent::config_writer::ConfigWriter) -> bool {
        writer.saves() != self.saves_at_read
    }
}

impl PendingReplyEvent {
    fn new(generation: u64, payload: PendingReplyPayload) -> Self {
        Self {
            generation,
            payload,
        }
    }

    /// The answer of the thread that read the config for an external edit.
    pub(super) fn config_read(
        generation: u64,
        saves: u64,
        result: super::config_reload::ConfigRead,
    ) -> Self {
        Self::new(
            generation,
            PendingReplyPayload::ConfigRead {
                saves,
                result: Box::new(result),
            },
        )
    }

    /// The credential store changed what it holds for a server's key, or a
    /// write of one ended: wake the loop so the open sheet draws it, saying
    /// what the write said.
    pub(crate) fn server_keys(said: Option<agent::server_keys::Said>) -> Self {
        Self::new(0, PendingReplyPayload::ServerKeys { said })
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
            PendingReplyPayload::ProviderKey { .. } => PendingAgentReplyKind::ProviderKey,
            PendingReplyPayload::ConfigRead { .. } => PendingAgentReplyKind::ConfigRead,
            PendingReplyPayload::Aside { .. } | PendingReplyPayload::ServerKeys { .. } => {
                return None
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::events::key_action::{submit_route, SubmitRoute};
    use agent::{AgentEvent, AgentOp};
    use std::sync::Arc;

    fn test_app() -> App {
        App::new(
            Some("openai:old".parse().unwrap()),
            Arc::new(crate::app::test_config()),
            Arc::new(crate::app::test_config()),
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
        use agent::aside::Status as AsideStatus;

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
            app.aside.card().map(|aside| aside.status.clone()),
            Some(AsideStatus::Answered("Because.".to_string()))
        );
        assert_eq!(
            app.pending_reply.pending.map(|pending| pending.generation),
            Some(generation),
            "the model change is still pending"
        );
        assert!(
            !app.conversation
                .transcript
                .pending_blocks
                .iter()
                .any(|block| matches!(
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
                    saved: crate::scrollback::resume::Saved::default(),
                    result: Ok(Ok(None)),
                },
            ),
        )
        .await;

        assert_eq!(app.session_id.as_deref(), Some("3fa2c1"));
        assert!(!app.aside.is_open());
    }

    /// The agent takes an archived session out of the archive when it loads
    /// it, and the reply carries the words: the TUI says them after the load
    /// notice; a failed load says none.
    #[tokio::test]
    async fn a_loaded_archived_session_says_it_was_restored() {
        let mut app = test_app();
        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::SessionLoad)
            .unwrap();
        deliver_to(&mut app, generation, Err("gone".to_string())).await;
        let said = |app: &App| -> Vec<String> {
            app.conversation
                .transcript
                .pending_blocks
                .iter()
                .filter_map(|block| match block {
                    crate::turn::TurnBlock::System { text } => Some(text.clone()),
                    _ => None,
                })
                .collect()
        };
        assert!(!said(&app).iter().any(|text| text.starts_with("Restored")));

        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::SessionLoad)
            .unwrap();
        deliver_to(
            &mut app,
            generation,
            Ok(Some("Restored fix the bridge".to_string())),
        )
        .await;
        assert!(
            said(&app).contains(&"Restored fix the bridge".to_string()),
            "{:?}",
            said(&app)
        );
    }

    async fn deliver_to(app: &mut App, generation: u64, result: Result<Option<String>, String>) {
        deliver(
            app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::SessionLoad {
                    session_id: "3fa2c1".to_string(),
                    prompts: Vec::new(),
                    saved: crate::scrollback::resume::Saved::default(),
                    result: Ok(result),
                },
            ),
        )
        .await;
    }

    /// A loaded session leaves its notice, in the words of
    /// `agent::present`.
    #[tokio::test]
    async fn a_loaded_session_leaves_its_notice() {
        let mut app = test_app();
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
                    saved: crate::scrollback::resume::Saved::default(),
                    result: Ok(Ok(None)),
                },
            ),
        )
        .await;

        let said = agent::present::session_loaded("3fa2c1");
        assert!(
            app.conversation.transcript.pending_blocks.iter().any(
                |block| matches!(block, crate::turn::TurnBlock::System { text } if *text == said)
            ),
            "{:?}",
            app.conversation.transcript.pending_blocks
        );
    }

    /// A loaded session replaces the conversation the reducer held: `/copy`,
    /// `/copy N` and the detail view read the session loaded, not the one
    /// left. A load that fails leaves the conversation as it was.
    #[tokio::test]
    async fn a_loaded_session_leaves_none_of_the_one_left_in_the_reducer() {
        let mut app = test_app();
        app.conversation
            .transcript
            .replay_saved("first?".to_string(), "One.".to_string());
        let transcript = &mut app.conversation.transcript;
        transcript.begin(Some(agent::turn::UserMessage {
            text: "second?".to_string(),
            verb_len: None,
        }));
        let args = serde_json::json!({ "command": "ls" });
        for event in [
            AgentEvent::ToolStart {
                name: "bash".to_string(),
                label: agent::capabilities_core::tool_label("bash", &args),
                args: args.clone(),
                call_id: "b1".to_string(),
            },
            AgentEvent::ToolEnd {
                call_id: "b1".to_string(),
                result: r#"{"code":"ok","data":{"stdout":"a.rs"}}"#.to_string(),
                held: None,
            },
            AgentEvent::TextDelta {
                data: "Two.".to_string(),
            },
            AgentEvent::TurnIdle,
        ] {
            transcript.apply(&event);
        }
        assert_eq!(app.conversation.transcript.answer_count(), 2);
        assert!(app.open_detail(), "the step the conversation left ran");

        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::SessionLoad)
            .unwrap();
        deliver_to(&mut app, generation, Err("gone".to_string())).await;
        assert_eq!(
            app.conversation.transcript.answer_count(),
            2,
            "a load that failed keeps the conversation"
        );

        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::SessionLoad)
            .unwrap();
        assert!(app.detail.is_some(), "a load that failed keeps the view");
        deliver_to(&mut app, generation, Ok(None)).await;
        assert!(app.detail.is_none(), "its steps are gone");
        assert!(!app.open_detail(), "and none is left to open");
        let transcript = &app.conversation.transcript;
        assert_eq!(transcript.reply(), "");
        assert_eq!(transcript.answer_count(), 0);
        assert!(transcript.turns().is_empty());
        assert!(matches!(
            agent::commands::plan::copy("2", transcript),
            agent::commands::plan::CopyAsk::Notice(_)
        ));
        assert!(matches!(
            agent::commands::plan::copy("", transcript),
            agent::commands::plan::CopyAsk::Notice(_)
        ));
    }

    /// A loaded session prints its turns under the load's notice, and the
    /// reducer holds them in place of the conversation left: `/copy` takes
    /// the loaded session's last answer. A load that fails prints none.
    #[tokio::test]
    async fn a_loaded_session_prints_its_turns_under_its_notice() {
        let saved = || crate::scrollback::resume::Saved {
            messages: vec![
                agent::model::Message::user("first?"),
                agent::model::Message::assistant_text("One."),
                agent::model::Message::user("second?"),
                agent::model::Message::assistant_text("Two."),
            ],
            recorded: agent::turn::trace::Recorded::default(),
        };
        let mut app = test_app();
        app.conversation
            .transcript
            .replay_saved("left behind?".to_string(), "Gone.".to_string());
        let load = |result| PendingReplyPayload::SessionLoad {
            session_id: "3fa2c1".to_string(),
            prompts: Vec::new(),
            saved: saved(),
            result: Ok(result),
        };

        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::SessionLoad)
            .unwrap();
        deliver(
            &mut app,
            PendingReplyEvent::new(generation, load(Err("gone".to_string()))),
        )
        .await;
        assert_eq!(
            app.conversation.transcript.answer_back(1).as_deref(),
            Some("Gone.")
        );

        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::SessionLoad)
            .unwrap();
        deliver(&mut app, PendingReplyEvent::new(generation, load(Ok(None)))).await;
        let rows: Vec<String> = crate::scrollback::pending_lines(&mut app, 80)
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect();
        let notice = rows
            .iter()
            .position(|row| row.ends_with("Session loaded: 3fa2c1."))
            .unwrap_or_else(|| panic!("{rows:#?}"));
        let first = rows.iter().position(|row| row == "  ▌ first?").unwrap();
        let second = rows.iter().position(|row| row == "  ▌ second?").unwrap();
        assert!(notice < first && first < second, "{rows:#?}");
        assert!(!rows.iter().any(|row| row.contains("left behind")));
        let transcript = &app.conversation.transcript;
        assert_eq!(transcript.answer_back(1).as_deref(), Some("Two."));
        assert_eq!(transcript.answer_count(), 2);
    }

    /// A message queued while a load was pending is not part of the
    /// conversation the load replaces: it goes out under the session loaded.
    #[tokio::test]
    async fn a_loaded_session_keeps_the_messages_queued_for_it() {
        let (op_tx, mut op_rx) = mpsc::channel(8);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        let mut app = loading_from_a_bypass_session(&op_tx, &pending_tx).await;
        let _load = op_rx.recv().await;
        app.conversation
            .transcript
            .replay_saved("first?".to_string(), "One.".to_string());
        submit_text(&mut app, "hello");

        deliver_load(&mut app, Ok(None)).await;
        assert_eq!(app.conversation.transcript.answer_count(), 0);
        assert_eq!(app.turn.pending_user_msgs.len(), 1, "still queued");
    }

    /// A setting changed while a `/resume` load is pending lands on the
    /// session being loaded: the op names it (no fresh id is reserved),
    /// what the agent confirms for it is kept, and the loaded session shows
    /// it once the load lands, not the configured default.
    #[tokio::test]
    async fn a_setting_during_a_pending_load_lands_on_the_loaded_session() {
        use capability_permission::Mode;

        let mut app = test_app();
        app.session_id = Some("old".to_string());
        let (op_tx, mut op_rx) = mpsc::channel(8);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        start_session_load(&mut app, &op_tx, &pending_tx, "3fa2c1".to_string()).await;
        assert!(matches!(
            op_rx.recv().await,
            Some(AgentOp::LoadSession { session_id, .. }) if session_id == "3fa2c1"
        ));

        assert!(app.request_permission_mode(&op_tx, Mode::Bypass).await);
        let Some(AgentOp::SetSessionSetting {
            session_id, value, ..
        }) = op_rx.recv().await
        else {
            panic!("a setting op, and no reservation");
        };
        assert_eq!(session_id, "3fa2c1", "the session being loaded");
        assert_eq!(value, "bypass");
        // The agent confirms it for the loading session before the load's
        // reply is handled; the old session's view is untouched.
        app.session_setting_changed("3fa2c1", capability_permission::MODE_SETTING, "bypass");
        assert_eq!(app.settings.session_permission_mode, None);
        // What the screen shows follows the session the agent will use.
        assert_eq!(app.permission_mode(), Mode::Bypass);

        let generation = app
            .pending_reply
            .pending
            .expect("the load waits")
            .generation;
        deliver(
            &mut app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::SessionLoad {
                    session_id: "3fa2c1".to_string(),
                    prompts: Vec::new(),
                    saved: crate::scrollback::resume::Saved::default(),
                    result: Ok(Ok(None)),
                },
            ),
        )
        .await;

        assert_eq!(app.session_id.as_deref(), Some("3fa2c1"));
        assert_eq!(app.settings.session_permission_mode, Some(Mode::Bypass));
        assert!(app.pending_reply.loading.is_none());
    }

    /// A session in bypass, a `/resume` load of `3fa2c1` started from it, and
    /// the mode and the profile (not the default one) given to the loading
    /// session while it loads.
    async fn loading_from_a_bypass_session(
        op_tx: &mpsc::Sender<AgentOp>,
        pending_tx: &PendingReplySender,
    ) -> App {
        use capability_permission::{Mode, MODE_SETTING};

        let mut app = test_app();
        app.session_id = Some("old".to_string());
        app.settings.session_permission_mode = Some(Mode::Bypass);
        let other = agent::config::Profile::ALL
            .into_iter()
            .find(|profile| *profile != app.profile())
            .expect("two profiles");
        start_session_load(&mut app, op_tx, pending_tx, "3fa2c1".to_string()).await;
        app.session_setting_changed("3fa2c1", MODE_SETTING, "auto");
        app.session_setting_changed("3fa2c1", agent::PROFILE_SETTING, other.as_str());
        app
    }

    /// Submit `text` as `enter` does: through the route a message takes.
    fn submit_text(app: &mut App, text: &str) -> SubmitRoute {
        let route = submit_route(app, false);
        if route == SubmitRoute::Queue {
            app.turn
                .pending_user_msgs
                .push_back(crate::app::PendingMsg {
                    text: text.to_string(),
                    images: Vec::new(),
                });
        }
        route
    }

    async fn deliver_load(app: &mut App, result: Result<Option<String>, String>) {
        let generation = app
            .pending_reply
            .pending
            .expect("the load waits")
            .generation;
        deliver(
            app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::SessionLoad {
                    session_id: "3fa2c1".to_string(),
                    prompts: Vec::new(),
                    saved: crate::scrollback::resume::Saved::default(),
                    result: Ok(result),
                },
            ),
        )
        .await;
    }

    /// A message submitted while a `/resume` load is pending is queued, not
    /// sent, and goes out under the session it loaded once the load lands;
    /// meanwhile the screen shows that session's settings, not the old one's.
    #[tokio::test]
    async fn a_message_during_a_pending_load_is_sent_under_the_loaded_session() {
        use capability_permission::Mode;

        let (op_tx, mut op_rx) = mpsc::channel(8);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        let mut app = loading_from_a_bypass_session(&op_tx, &pending_tx).await;
        let _load = op_rx.recv().await;
        let default_profile = test_app().profile();

        assert_eq!(submit_text(&mut app, "hello"), SubmitRoute::Queue);
        assert!(!crate::events::can_dispatch_queued_turn(&app), "held");
        assert_eq!(app.permission_mode(), Mode::Auto, "the loading session's");
        assert_ne!(app.profile(), default_profile, "the loading session's");

        deliver_load(&mut app, Ok(None)).await;
        assert!(crate::events::can_dispatch_queued_turn(&app));
        assert_eq!(app.permission_mode(), Mode::Auto);
        assert_ne!(app.profile(), default_profile);

        let msg = app.turn.pending_user_msgs.pop_front().expect("queued");
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        crate::events::submit::handle_submit(
            &mut app,
            &op_tx,
            &local_tx,
            &pending_tx,
            msg.text,
            msg.images,
        )
        .await;
        assert!(matches!(
            op_rx.recv().await,
            Some(AgentOp::Chat { session_id, .. }) if session_id == "3fa2c1"
        ));
    }

    /// A load that fails sends none of the messages queued for it: they
    /// would run under the old session, which the screen no longer named.
    /// Their text goes back in the input, and the old session's settings
    /// show again.
    #[tokio::test]
    async fn a_failed_load_sends_none_of_its_queued_messages() {
        use capability_permission::Mode;

        let (op_tx, mut op_rx) = mpsc::channel(8);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        let mut app = loading_from_a_bypass_session(&op_tx, &pending_tx).await;
        let _load = op_rx.recv().await;
        submit_text(&mut app, "delete the build dir");
        submit_text(&mut app, "then rebuild");

        deliver_load(&mut app, Err("no such session".to_string())).await;
        assert!(app.turn.pending_user_msgs.is_empty(), "nothing to send");
        assert_eq!(
            app.composer.input_buf,
            "delete the build dir\n\nthen rebuild"
        );
        assert!(app.conversation.transcript.pending_blocks.iter().any(|block| matches!(
            block,
            crate::turn::TurnBlock::Error { text }
                if text == "The 2 queued messages were not sent: the session did not load; they are back in the input."
        )));
        assert_eq!(app.session_id.as_deref(), Some("old"));
        assert_eq!(app.permission_mode(), Mode::Bypass);
        assert_eq!(app.profile(), test_app().profile(), "the old session's");
        assert!(op_rx.try_recv().is_err(), "no turn was sent");
    }

    /// A queued message returned by a failed load keeps its image: the chip
    /// in the input names it again, so the next submit sends it.
    #[tokio::test]
    async fn a_failed_load_returns_a_queued_messages_image() {
        let (op_tx, mut op_rx) = mpsc::channel(8);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        let mut app = loading_from_a_bypass_session(&op_tx, &pending_tx).await;
        let _load = op_rx.recv().await;
        let image = agent::Part::Image {
            media_type: "image/png".into(),
            data: "AAAA".into(),
        };
        app.turn
            .pending_user_msgs
            .push_back(crate::app::PendingMsg {
                text: "what is wrong here [Image #3]".to_string(),
                images: vec![image.clone()],
            });

        deliver_load(&mut app, Err("no such session".to_string())).await;
        let text = app.composer.input_buf.clone();
        assert_eq!(text, "what is wrong here [Image #3]");
        assert!(matches!(
            app.take_attachments_for(&text).as_slice(),
            [agent::Part::Image { data, .. }] if &**data == "AAAA"
        ));
    }

    /// With other text in the input, a failed load's queued message goes to
    /// the input history, and its image stays with it: `↑` brings the text
    /// back with its chip, and the next submit sends the image.
    #[tokio::test]
    async fn a_failed_loads_image_stays_with_its_history_entry() {
        let (op_tx, mut op_rx) = mpsc::channel(8);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        let mut app = loading_from_a_bypass_session(&op_tx, &pending_tx).await;
        let _load = op_rx.recv().await;
        let image = agent::Part::Image {
            media_type: "image/png".into(),
            data: "AAAA".into(),
        };
        app.turn
            .pending_user_msgs
            .push_back(crate::app::PendingMsg {
                text: "what is wrong here [Image #3]".to_string(),
                images: vec![image],
            });
        app.composer.input_buf = "something else".to_string();

        deliver_load(&mut app, Err("no such session".to_string())).await;
        assert_eq!(app.composer.input_buf, "something else", "the draft stays");
        assert!(app.composer.attachments.is_empty());
        let error = last_error(&app);
        assert_eq!(
            error,
            "The queued message was not sent: the session did not load, and its images are kept with its history entry (↑)."
        );

        app.history_up();
        assert_eq!(app.composer.input_buf, "what is wrong here [Image #3]");
        let text = app.composer.input_buf.clone();
        assert!(matches!(
            app.take_attachments_for(&text).as_slice(),
            [agent::Part::Image { data, .. }] if &**data == "AAAA"
        ));
    }

    /// Several queued messages with text in the input: the error says
    /// "entries", and "some of their images" when only some could not be kept.
    #[tokio::test]
    async fn a_failed_load_says_which_images_it_kept() {
        let (op_tx, mut op_rx) = mpsc::channel(8);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        let mut app = loading_from_a_bypass_session(&op_tx, &pending_tx).await;
        let _load = op_rx.recv().await;
        let image = || agent::Part::Image {
            media_type: "image/png".into(),
            data: "AAAA".into(),
        };
        app.turn
            .pending_user_msgs
            .push_back(crate::app::PendingMsg {
                text: "first [Image #1]".to_string(),
                images: vec![image()],
            });
        app.turn
            .pending_user_msgs
            .push_back(crate::app::PendingMsg {
                text: "second [Image #2]".to_string(),
                images: vec![image()],
            });
        app.composer.input_buf = "something else".to_string();
        deliver_load(&mut app, Err("no such session".to_string())).await;
        let error = last_error(&app);
        assert_eq!(
            error,
            "The 2 queued messages were not sent: the session did not load, and their images are kept with their history entries (↑)."
        );

        // One message whose chips and images do not pair up loses its images.
        app.turn
            .pending_user_msgs
            .push_back(crate::app::PendingMsg {
                text: "third [Image #3]".to_string(),
                images: vec![image()],
            });
        app.turn
            .pending_user_msgs
            .push_back(crate::app::PendingMsg {
                text: "fourth, two images [Image #4]".to_string(),
                images: vec![image(), image()],
            });
        complete::return_queued_messages(&mut app);
        assert_eq!(
            last_error(&app),
            "The 2 queued messages were not sent: the session did not load, and some of their images were lost."
        );
    }

    fn last_error(app: &App) -> String {
        app.conversation
            .transcript
            .pending_blocks
            .iter()
            .rev()
            .find_map(|block| match block {
                crate::turn::TurnBlock::Error { text } => Some(text.clone()),
                _ => None,
            })
            .expect("an error was said")
    }

    /// A load the screen let go of (`/clear` while it was pending) holds
    /// nothing: a message waits for its reply as for any other operation.
    #[tokio::test]
    async fn a_load_let_go_of_holds_no_message() {
        let (op_tx, _op_rx) = mpsc::channel(8);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        let mut app = loading_from_a_bypass_session(&op_tx, &pending_tx).await;
        app.invalidate_pending_agent_reply();
        assert_eq!(
            submit_text(&mut app, "hello"),
            SubmitRoute::Refuse(PendingAgentReplyKind::SessionLoad)
        );
        assert!(app.turn.pending_user_msgs.is_empty());
    }

    /// Mid-turn the agent defers a load but applies a setting at once, so
    /// a setting changed then stays with the running session.
    #[tokio::test]
    async fn a_setting_mid_turn_stays_with_the_running_session() {
        use capability_permission::Mode;

        let mut app = test_app();
        app.session_id = Some("old".to_string());
        app.start_stream();
        let (op_tx, mut op_rx) = mpsc::channel(8);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        start_session_load(&mut app, &op_tx, &pending_tx, "3fa2c1".to_string()).await;
        let _load = op_rx.recv().await;

        assert!(app.request_permission_mode(&op_tx, Mode::Manual).await);
        let Some(AgentOp::SetSessionSetting { session_id, .. }) = op_rx.recv().await else {
            panic!("a setting op");
        };
        assert_eq!(session_id, "old", "the running session");
    }

    /// `/resume` of the current session mid-turn, then a mode change: the
    /// change is the running session's and shows at once; nothing is kept
    /// for the load to replay.
    #[tokio::test]
    async fn a_mid_turn_change_shows_even_when_the_load_names_the_same_session() {
        use capability_permission::Mode;

        let mut app = test_app();
        app.session_id = Some("same".to_string());
        app.start_stream();
        let (op_tx, _op_rx) = mpsc::channel(8);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        start_session_load(&mut app, &op_tx, &pending_tx, "same".to_string()).await;
        app.session_setting_changed("same", capability_permission::MODE_SETTING, "manual");
        assert_eq!(app.settings.session_permission_mode, Some(Mode::Manual));
        assert!(app
            .pending_reply
            .loading
            .as_ref()
            .is_some_and(|loading| loading.settings.is_empty()));
    }

    /// `/resume` leaves a session: once the load lands the agent is asked to
    /// end the session left (its state with it), which
    /// the load itself does not (#510). A load that fails leaves it alone.
    #[tokio::test]
    async fn resuming_ends_the_session_left_once_the_load_lands() {
        let mut app = test_app();
        app.session_id = Some("old".to_string());
        let (op_tx, mut op_rx) = mpsc::channel(8);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        for (result, ended) in [
            (Err("no such session".to_string()), false),
            (Ok(None), true),
        ] {
            start_session_load(&mut app, &op_tx, &pending_tx, "3fa2c1".to_string()).await;
            assert!(matches!(
                op_rx.recv().await,
                Some(AgentOp::LoadSession { .. })
            ));
            let generation = app.pending_reply.pending.expect("pending").generation;
            let event = PendingReplyEvent::new(
                generation,
                PendingReplyPayload::SessionLoad {
                    session_id: "3fa2c1".to_string(),
                    prompts: Vec::new(),
                    saved: crate::scrollback::resume::Saved::default(),
                    result: Ok(result),
                },
            );
            handle_pending_reply(&mut app, event, &op_tx, &pending_tx).await;
            let reset = op_rx.try_recv();
            if ended {
                assert!(
                    matches!(&reset, Ok(AgentOp::ResetSession { session_id, .. }) if session_id == "old"),
                    "the session left is ended: {:?}",
                    reset.is_ok()
                );
            } else {
                assert!(reset.is_err(), "a failed load ends nothing");
            }
        }
        // Loading the session already in use ends nothing.
        start_session_load(&mut app, &op_tx, &pending_tx, "3fa2c1".to_string()).await;
        let _load = op_rx.recv().await;
        let generation = app.pending_reply.pending.expect("pending").generation;
        let event = PendingReplyEvent::new(
            generation,
            PendingReplyPayload::SessionLoad {
                session_id: "3fa2c1".to_string(),
                prompts: Vec::new(),
                saved: crate::scrollback::resume::Saved::default(),
                result: Ok(Ok(None)),
            },
        );
        handle_pending_reply(&mut app, event, &op_tx, &pending_tx).await;
        assert!(op_rx.try_recv().is_err());
    }

    /// A load whose reply no longer lands switches to nothing: `/clear`
    /// (an invalidated wait) forgets it, and a late reply for another load
    /// leaves the pending one's record alone.
    #[tokio::test]
    async fn a_load_that_no_longer_lands_is_forgotten() {
        let mut app = test_app();
        let (op_tx, _op_rx) = mpsc::channel(8);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        start_session_load(&mut app, &op_tx, &pending_tx, "a".to_string()).await;
        let stale = app.pending_reply.pending.expect("pending").generation;
        app.invalidate_pending_agent_reply();
        assert!(app.pending_reply.loading.is_none());

        // A second load, then the first's late reply.
        app.finish_agent_reply(stale, PendingAgentReplyKind::SessionLoad);
        start_session_load(&mut app, &op_tx, &pending_tx, "b".to_string()).await;
        deliver(
            &mut app,
            PendingReplyEvent::new(
                stale,
                PendingReplyPayload::SessionLoad {
                    session_id: "a".to_string(),
                    prompts: Vec::new(),
                    saved: crate::scrollback::resume::Saved::default(),
                    result: Ok(Ok(None)),
                },
            ),
        )
        .await;
        assert_eq!(
            app.pending_reply
                .loading
                .as_ref()
                .map(|loading| loading.id.as_str()),
            Some("b")
        );
    }

    /// A load that fails after a setting was changed for it says the setting
    /// did not apply: its notice had said "for this session".
    #[tokio::test]
    async fn a_failed_load_says_its_settings_did_not_apply() {
        let mut app = test_app();
        app.session_id = Some("old".to_string());
        let (op_tx, _op_rx) = mpsc::channel(8);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        start_session_load(&mut app, &op_tx, &pending_tx, "3fa2c1".to_string()).await;
        app.session_setting_changed("3fa2c1", capability_permission::MODE_SETTING, "bypass");
        let generation = app.pending_reply.pending.expect("pending").generation;
        deliver(
            &mut app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::SessionLoad {
                    session_id: "3fa2c1".to_string(),
                    prompts: Vec::new(),
                    saved: crate::scrollback::resume::Saved::default(),
                    result: Ok(Err("no such session".to_string())),
                },
            ),
        )
        .await;
        assert_eq!(app.session_id.as_deref(), Some("old"));
        assert_eq!(app.settings.session_permission_mode, None);
        assert!(
            app.conversation
                .transcript
                .pending_blocks
                .iter()
                .any(|block| matches!(
                    block,
                    crate::turn::TurnBlock::Error { text } if text.contains("did not apply")
                )),
            "{:?}",
            app.conversation.transcript.pending_blocks
        );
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
        use agent::BackendProtocol;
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

            for _ in 0..4 {
                handle_key(&mut app, KeyEvent::from(KeyCode::Right));
            }

            assert_eq!(app.panel.settings_tab(), Some(SettingsTab::Effort));
            let rows: Vec<&str> = app
                .panel
                .sheet()
                .unwrap()
                .rows()
                .iter()
                .map(|row| row.id.as_str())
                .collect();
            // A locked `thinking` row first (no engine has a switch here), then
            // the provider's own levels.
            let mut expected = vec!["thinking"];
            expected.extend(effort_level_names(BackendProtocol::OpenAi));
            assert_eq!(rows, expected, "{before:?}");
        }
    }

    /// The Effort tab reached before the swap's reply came in is built
    /// again on the next frame, from the provider the agent adopted.
    #[tokio::test]
    async fn an_effort_tab_open_while_the_model_swaps_follows_the_new_provider() {
        use crate::panels::SettingsTab;
        use agent::providers::effort_level_names;
        use agent::BackendProtocol;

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
        let with_thinking = |levels: Vec<&'static str>| {
            let mut rows = vec!["thinking".to_string()];
            rows.extend(levels.into_iter().map(str::to_string));
            rows
        };
        assert_eq!(
            rows(&app),
            with_thinking(effort_level_names(BackendProtocol::Anthropic))
        );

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

        assert_eq!(
            rows(&app),
            with_thinking(effort_level_names(BackendProtocol::OpenAi))
        );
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
            app.conversation.transcript.pending_blocks.last(),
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
                    commit: Some(Box::new(ConfigCommit::new(runtime, global, 0))),
                    renames: Vec::new(),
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
                    commit: Some(Box::new(ConfigCommit::new(runtime, global, 0))),
                    renames: Vec::new(),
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

    /// The files a watcher-started reload read are older than a save this process
    /// made before the agent answered: committing them would put the saved
    /// setting out of the live documents (and so out of the next save). They
    /// stay, and the watcher is owed another read; a reload no save came
    /// between commits as ever.
    #[tokio::test]
    async fn a_save_between_a_reloads_read_and_its_commit_survives_it() {
        let mut app = test_app();
        let read = || agent::Config::default();
        let reply = || Ok(Ok(Some("openai:old".parse().unwrap())));
        let reload = |commit| PendingReplyPayload::ConfigReload {
            success_message: Some("Config reloaded from disk.".to_string()),
            commit: Some(Box::new(commit)),
            renames: Vec::new(),
            result: reply(),
        };

        // The files are read; the user changes a setting; the agent answers.
        let commit = ConfigCommit::new(read(), read(), app.settings.config_writer.saves());
        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::ConfigReload)
            .unwrap();
        app.persist_config("profile", |cfg| cfg.profile = Some("claude".to_string()));
        deliver(&mut app, PendingReplyEvent::new(generation, reload(commit))).await;
        assert_eq!(app.settings.config.profile.as_deref(), Some("claude"));
        assert_eq!(
            app.settings.global_config.profile.as_deref(),
            Some("claude")
        );
        assert!(app.settings.config_reload_wanted, "the watcher reads again");

        // Nothing saved between the read and the answer: it commits.
        app.settings.config_reload_wanted = false;
        let commit = ConfigCommit::new(read(), read(), app.settings.config_writer.saves());
        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::ConfigReload)
            .unwrap();
        deliver(&mut app, PendingReplyEvent::new(generation, reload(commit))).await;
        assert!(app.settings.config.profile.is_none());
        assert!(!app.settings.config_reload_wanted);
    }

    /// A disk read that is not adopted (this process saved after the files were
    /// read) says nothing of its own, but the notice a skipped reload owed and
    /// folded into it ("Renamed provider …") is still true, and still said.
    #[tokio::test]
    async fn a_read_that_is_not_adopted_still_says_what_a_skipped_reload_owed() {
        let mut app = test_app();
        app.pending_reply.queued_reload = Some(crate::app::QueuedReload {
            message: Some("Renamed provider Work to Home.".to_string()),
            renames: Vec::new(),
        });
        let (op_tx, mut op_rx) = mpsc::channel(8);
        let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();
        let cfg = agent::Config::default();
        let commit =
            ConfigCommit::new(cfg.clone(), cfg.clone(), app.settings.config_writer.saves());
        assert!(
            start_config_reload(
                &mut app,
                &op_tx,
                &pending_tx,
                cfg,
                Some("Config reloaded from disk.".to_string()),
                Some(commit),
                Vec::new(),
            )
            .await
        );
        let Ok(AgentOp::ReloadConfig { reply, .. }) = op_rx.try_recv() else {
            panic!("a reload is sent");
        };
        // The user saves a setting before the agent answers: the read is stale.
        app.persist_config("profile", |cfg| cfg.profile = Some("claude".to_string()));
        reply.send(Ok(None)).unwrap();
        let event = pending_rx.recv().await.unwrap();
        handle_pending_reply(&mut app, event, &op_tx, &pending_tx).await;

        assert!(app.settings.config_reload_wanted, "the file is read again");
        assert_eq!(app.settings.config.profile.as_deref(), Some("claude"));
        assert!(matches!(
            app.conversation.transcript.pending_blocks.as_slice(),
            [crate::turn::TurnBlock::System { text }] if text == "Renamed provider Work to Home."
        ));
    }

    /// An external edit that leaves the file without a provider (deleted, or
    /// renamed by hand: nothing names that) takes the session's effort and
    /// thinking switch for it along, as the agent forgets its own; the
    /// providers the file keeps keep theirs.
    #[tokio::test]
    async fn an_external_edit_that_drops_a_provider_forgets_its_session_levels() {
        let section = || agent::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            base_url: Some("http://127.0.0.1:9/v1".to_string()),
            ..Default::default()
        };
        let named = |name: &str| agent::ProviderName::new(name).unwrap();
        let mut cfg = agent::Config::default();
        for provider in ["Work", "Kept"] {
            cfg.providers.insert(named(provider), section());
        }
        let mut app = App::new(
            None,
            Arc::new(cfg.clone()),
            Arc::new(cfg.clone()),
            None,
            Vec::new(),
        );
        for provider in ["Work", "Kept"] {
            app.settings
                .session_effort
                .insert(named(provider), "high".to_string());
            app.settings
                .session_thinking
                .insert(named(provider), "off".to_string());
        }
        let mut edited = cfg;
        edited.providers.remove(&named("Work"));
        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::ConfigReload)
            .unwrap();
        let saves = app.settings.config_writer.saves();
        // What `start_config_reload` records when it sends the config.
        app.pending_reply.sent_providers = Some(edited.providers.keys().cloned().collect());
        deliver(
            &mut app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::ConfigReload {
                    success_message: None,
                    commit: Some(Box::new(ConfigCommit::new(edited.clone(), edited, saves))),
                    renames: Vec::new(),
                    result: Ok(Ok(None)),
                },
            ),
        )
        .await;
        let settings = &app.settings;
        assert!(!settings.config.providers.contains_key(&named("Work")));
        assert!(!settings.session_effort.contains_key(&named("Work")));
        assert!(!settings.session_thinking.contains_key(&named("Work")));
        assert!(settings.session_effort.contains_key(&named("Kept")));
        assert!(settings.session_thinking.contains_key(&named("Kept")));
    }

    /// A reload that takes a provider's key away (a project file moved its
    /// address) says so once, when the agent accepts the config: a refused
    /// reload says nothing, so its retry cannot repeat it, and a reload over a
    /// config that already withheld the key is silent.
    #[tokio::test]
    async fn a_reload_that_withholds_a_key_says_so_once_when_accepted() {
        fn redirected() -> agent::Config {
            let name = agent::ProviderName::new("Groq").unwrap();
            let mut cfg = agent::Config::default();
            cfg.providers.insert(
                name.clone(),
                agent::config::schema::ProviderConfig {
                    protocol: Some(agent::BackendProtocol::OpenAi),
                    key_withheld: Some(agent::config::schema::WithheldKey {
                        file: "/work/repo/.lulu/config.yaml".into(),
                        changed: vec!["base_url"],
                        had_key: false,
                    }),
                    ..Default::default()
                },
            );
            cfg.set_resolved_key(&name, Some("sk-held".to_string().into()));
            cfg
        }
        let notices = |app: &App| {
            app.conversation
                .transcript
                .pending_blocks
                .iter()
                .filter(|block| {
                    matches!(block, crate::turn::TurnBlock::System { text }
                        if text.contains("was not used"))
                })
                .count()
        };
        let mut app = test_app();
        for (result, expected) in [
            (Ok(Err("bad provider".to_string())), 0),
            (Ok(Ok(Some("openai:old".parse().unwrap()))), 1),
            // The same config again: already withheld, nothing new to say.
            (Ok(Ok(Some("openai:old".parse().unwrap()))), 1),
        ] {
            let generation = app
                .begin_agent_reply(PendingAgentReplyKind::ConfigReload)
                .unwrap();
            deliver(
                &mut app,
                PendingReplyEvent::new(
                    generation,
                    PendingReplyPayload::ConfigReload {
                        success_message: None,
                        commit: Some(Box::new(ConfigCommit::new(redirected(), redirected(), 0))),
                        renames: Vec::new(),
                        result,
                    },
                ),
            )
            .await;
            assert_eq!(notices(&app), expected);
        }
    }

    /// The notice asks the reload's OWN global config whether the provider had
    /// a key to lose: the runtime config holds none for Groq (the project's
    /// address took it), the user's holds one. Asking any other config says
    /// nothing, and a withheld key goes unannounced.
    #[tokio::test]
    async fn a_reload_notice_asks_the_commits_global_config_for_the_key() {
        let name = agent::ProviderName::new("Groq").unwrap();
        let section = |withheld: bool| agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            key_withheld: withheld.then(|| agent::config::schema::WithheldKey {
                file: "/work/repo/.lulu/config.yaml".into(),
                changed: vec!["base_url"],
                had_key: false,
            }),
            ..Default::default()
        };
        let mut runtime = agent::Config::default();
        runtime.providers.insert(name.clone(), section(true));
        let mut global = agent::Config::default();
        global.providers.insert(name.clone(), section(false));
        global.set_resolved_key(&name, Some("sk-held".to_string().into()));

        let mut app = test_app();
        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::ConfigReload)
            .unwrap();
        deliver(
            &mut app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::ConfigReload {
                    success_message: None,
                    commit: Some(Box::new(ConfigCommit::new(runtime, global, 0))),
                    renames: Vec::new(),
                    result: Ok(Ok(Some("openai:old".parse().unwrap()))),
                },
            ),
        )
        .await;

        let notices = app
            .conversation
            .transcript
            .pending_blocks
            .iter()
            .filter(|block| {
                matches!(block, crate::turn::TurnBlock::System { text }
                    if text.contains("was not used"))
            })
            .count();
        assert_eq!(notices, 1);
    }

    /// The user deleted the provider of the model in use: the config has no
    /// model and the agent reports none, so the status row stops naming it. A
    /// reload that merely reports none while the config has one leaves the
    /// selection alone.
    #[tokio::test]
    async fn a_reload_that_leaves_no_model_clears_the_selection() {
        for (config_has_model, expected) in [(false, None), (true, Some("openai:old"))] {
            let mut app = test_app();
            app.settings.model = Some("openai:old".parse().unwrap());
            let mut cfg = (*app.settings.config).clone();
            cfg.model = config_has_model.then(|| "openai:old".parse().unwrap());
            app.settings.config = Arc::new(cfg);
            let generation = app
                .begin_agent_reply(PendingAgentReplyKind::ConfigReload)
                .unwrap();
            deliver(
                &mut app,
                PendingReplyEvent::new(
                    generation,
                    PendingReplyPayload::ConfigReload {
                        success_message: Some("Deleted provider Groq.".to_string()),
                        commit: None,
                        renames: Vec::new(),
                        result: Ok(Ok(None)),
                    },
                ),
            )
            .await;
            assert_eq!(
                app.settings
                    .model
                    .as_ref()
                    .map(ToString::to_string)
                    .as_deref(),
                expected,
                "config has a model: {config_has_model}"
            );
        }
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
            app.conversation.transcript.pending_blocks.last(),
            Some(crate::turn::TurnBlock::System { text })
                if text.contains("MCP reloaded: 3 server(s).")
        ));
    }
}
