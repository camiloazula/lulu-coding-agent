//! Slash tests of dispatch: status, clear, exit, permissions, retry and the settings tabs.

use super::*;
use crate::events::senders::LoopSenders;

#[tokio::test]
async fn mcp_slash_dispatch_opens_panel() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/mcp",
    )
    .await;

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(
        app.panel.settings_tab(),
        Some(panels::SettingsTab::Integrations)
    ));
}

#[tokio::test]
async fn status_slash_dispatch_opens_result_panel() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    app.session_id = Some("status-session".to_string());
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let responder = tokio::spawn(async move {
        let AgentOp::StatusSnapshot { session_id, reply } = op_rx.recv().await.unwrap() else {
            panic!("expected agent status snapshot request");
        };
        // The status names the TUI's conversation, so its rows are that
        // session's own (its reasoning effort among them).
        assert_eq!(session_id, "status-session");
        reply
            .send(agent::StatusReport {
                workspace: vec![agent::StatusRow {
                    field: "cwd".to_string(),
                    value: "workspace".to_string(),
                }],
                model: Vec::new(),
                limits: Vec::new(),
                openai: Vec::new(),
                capabilities: Vec::new(),
                checks: Vec::new(),
                warnings: Vec::new(),
            })
            .unwrap();
    });

    let action = run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/status",
    )
    .await;
    responder.await.unwrap();

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(app.panel, panels::ActivePanel::Status(_)));
    assert!(app.conversation.transcript.pending_blocks.is_empty());
}

#[tokio::test]
async fn unknown_slash_dispatch_is_an_error_row() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/wat",
    )
    .await;

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(app.panel, panels::ActivePanel::None));
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::Error { text }]
            if text == "Unknown command: /wat. Type /keys to see every command."
    ));
}

#[tokio::test]
async fn exit_slash_returns_quit_action() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/exit",
    )
    .await;

    assert_eq!(action, SlashAction::Quit);
    assert!(op_rx.try_recv().is_err());
}

#[tokio::test]
async fn clear_slash_resets_view_and_requests_screen_clear() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        Some("session-1".to_string()),
        vec![],
    );
    app.conversation
        .transcript
        .pending_blocks
        .push(TurnBlock::UserBar {
            text: "old prompt".to_string(),
            verb_len: None,
        });
    app.push_transcript_cell(TurnBlock::System {
        text: "old transcript".to_string(),
    });
    app.conversation.transcript.active_block = Some(TurnBlock::Text {
        text: "streaming".to_string(),
    });
    app.conversation.last_pushed_was_blank = false;
    app.conversation.last_pushed_kind = Some(crate::turn::BlockKind::Text);
    app.conversation.transcript.reply_so_far.last_response = "old response".to_string();
    app.turn.pending_user_msgs.push_back(PendingMsg {
        text: "queued".to_string(),
        images: Vec::new(),
    });
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/clear",
    )
    .await;

    assert_eq!(action, SlashAction::ClearScreen);
    assert!(matches!(op_rx.try_recv().unwrap(), AgentOp::NewSession));
    assert!(app.conversation.transcript.transcript_cells.is_empty());
    assert!(app.conversation.transcript.active_block.is_none());
    assert!(app.conversation.last_pushed_was_blank);
    assert!(app.conversation.last_pushed_kind.is_none());
    assert!(app
        .conversation
        .transcript
        .reply_so_far
        .last_response
        .is_empty());
    assert!(app.turn.pending_user_msgs.is_empty());
    assert!(app.session_id.is_none());
    assert!(matches!(app.panel, panels::ActivePanel::None));
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }] if text == "Conversation cleared."
    ));
}

#[tokio::test]
async fn clear_slash_sends_one_atomic_reset_while_streaming() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        Some("old-session".to_string()),
        vec![],
    );
    app.start_stream();
    app.conversation.transcript.active_block = Some(TurnBlock::Text {
        text: "old answer".to_string(),
    });
    let (op_tx, mut op_rx) = mpsc::channel(2);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/clear",
    )
    .await;

    assert_eq!(action, SlashAction::ClearScreen);
    assert!(matches!(op_rx.try_recv().unwrap(), AgentOp::NewSession));
    assert!(op_rx.try_recv().is_err());
    assert!(app.turn.suppress_agent_events_until_session_cleared);
    assert!(app.turn.is_streaming);
    assert!(app.conversation.transcript.active_block.is_none());
    assert!(app.session_id.is_none());
}

#[tokio::test]
async fn clear_preserves_authoritative_model_reply_but_invalidates_session_reply() {
    let mut model_app = App::new(
        Some("openai:old".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let generation = model_app
        .begin_agent_reply(crate::app::PendingAgentReplyKind::ModelChange)
        .unwrap();
    let (op_tx, mut op_rx) = mpsc::channel(2);
    session_commands::clear(&mut model_app, &op_tx).await;
    assert!(matches!(op_rx.try_recv(), Ok(AgentOp::NewSession)));
    assert!(model_app
        .pending_reply
        .pending
        .is_some_and(|pending| { pending.generation == generation && !pending.abandoned }));

    let mut session_app = App::new(
        Some("openai:old".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let generation = session_app
        .begin_agent_reply(crate::app::PendingAgentReplyKind::SessionLoad)
        .unwrap();
    session_commands::clear(&mut session_app, &op_tx).await;
    assert!(session_app
        .pending_reply
        .pending
        .is_some_and(|pending| pending.generation == generation && pending.abandoned));
    assert_ne!(session_app.pending_reply.generation, generation);
}

/// A result is a notice (`→`), or an error (`✗`) when it failed: never a
/// tool row (§9.6, §9.9).
#[test]
fn results_are_notices_and_failures_are_errors() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );

    sys_msg(&mut app, "For reference.");
    outcome(&mut app, true, "Done.");
    outcome(&mut app, false, "Failed.");
    error_msg(&mut app, "Broken.");

    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [
            TurnBlock::System { text: first },
            TurnBlock::System { text: second },
            TurnBlock::Error { text: third },
            TurnBlock::Error { text: fourth },
        ] if first == "For reference." && second == "Done." && third == "Failed." && fourth == "Broken."
    ));
}

/// `/permissions <mode>` switches the session, mid-turn and with a prompt
/// on screen alike, and saves the default: the agent is asked, then handed
/// the saved config, and the waiting prompt stays.
#[tokio::test]
async fn permissions_change_the_session_and_save_the_default() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    app.session_id = Some("s-1".to_string());
    app.start_stream();
    app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
        7,
        "write",
        serde_json::json!({}),
    ));
    let (op_tx, mut op_rx) = mpsc::channel(4);

    permissions::mode(&mut app, &op_tx, "bypass").await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { session_id, name, value, .. })
            if session_id == "s-1" && name == "mode" && value == "bypass"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { cfg, .. }) if cfg.permission_mode().as_deref() == Some("bypass")
    ));
    assert_eq!(
        app.settings.config.permission_mode().as_deref(),
        Some("bypass")
    );
    assert_eq!(
        app.settings.global_config.permission_mode().as_deref(),
        Some("bypass")
    );
    assert!(app.turn.approval_prompt.is_some(), "the prompt still waits");

    permissions::mode(&mut app, &op_tx, "auto").await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { value, .. }) if value == "auto"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { .. })
    ));
    assert_eq!(
        app.settings.global_config.permission_mode().as_deref(),
        Some("auto")
    );
    assert!(matches!(
        app.conversation.transcript.pending_blocks.last(),
        Some(TurnBlock::System { text }) if text == "Saved as default: permission mode auto"
    ));
}

#[tokio::test]
async fn an_unknown_mode_lists_the_three_modes() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );

    let (op_tx, mut op_rx) = mpsc::channel(1);
    permissions::mode(&mut app, &op_tx, "cycle").await;
    assert!(op_rx.try_recv().is_err(), "nothing reaches the agent");

    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::Error { text }]
            if text.contains("manual, auto, bypass") && !text.contains("bypass, cycle")
    ));
}

#[tokio::test]
async fn turn_driving_command_send_failure_finishes_with_error() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, op_rx) = mpsc::channel(1);
    drop(op_rx);

    apply_outcome(
        &mut app,
        &op_tx,
        "skill-test",
        SlashOutcome::Chat("use the skill".to_string()),
    )
    .await;

    assert!(!app.turn.is_streaming);
    assert!(matches!(
        app.conversation.transcript.pending_blocks.last(),
        Some(TurnBlock::Error { text }) if text.contains("agent is unavailable")
    ));
}

/// `/retry` asks the agent to run the conversation's last question again,
/// under the conversation's id, and starts the stream its turn fills. It
/// waits for a turn in flight, since it starts one.
#[tokio::test]
async fn retry_starts_a_turn_over_the_last_question() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    app.session_id = Some("20260926-retry".to_string());
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/retry",
    )
    .await;

    assert_eq!(action, SlashAction::Continue);
    assert!(app.turn.is_streaming, "the retried turn streams");
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::Retry { session_id }) if session_id == "20260926-retry"
    ));
    assert!(requires_idle(&app, "retry"));
    assert!(palette(&app).iter().any(|command| command.name == "retry"));

    // With the agent gone, the stream closes on an error row.
    let (op_tx, op_rx) = mpsc::channel(1);
    drop(op_rx);
    let mut app = App::new(
        None,
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/retry",
    )
    .await;
    assert!(!app.turn.is_streaming);
}

/// `/provider` and its alias `/providers` open Settings › Providers (§10), and
/// the palette finds each provider as a row of that tab.
#[tokio::test]
async fn provider_opens_the_providers_tab() {
    let mut cfg = agent::Config::default();
    crate::app::with_cloud_providers(&mut cfg);
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(cfg.clone()),
        Arc::new(cfg),
        None,
        vec![],
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    for command in ["/provider", "/providers"] {
        app.panel = panels::ActivePanel::None;
        run_slash(
            &mut app,
            &LoopSenders::for_test(&op_tx, &pending_tx),
            command,
        )
        .await;
        assert_eq!(
            app.panel.settings_tab(),
            Some(panels::SettingsTab::Providers),
            "{command}"
        );
        let ids: Vec<String> = app
            .panel
            .sheet()
            .unwrap()
            .rows()
            .iter()
            .map(|row| row.id.clone())
            .collect();
        assert_eq!(ids, ["provider:anthropic", "provider:openai", "add"]);
    }
    assert!(is_builtin_verb("provider") && is_builtin_verb("providers"));
}

/// `/websearch` opens Settings › Integrations on the web search section
/// (§10): with no search plugin installed, on the one row that says so.
/// The old provider commands are gone.
#[tokio::test]
async fn websearch_opens_the_web_search_section() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    app.settings.capabilities.registry = Arc::new(crate::registration::capability_registry(
        capability_memory::register(),
        capability_mcp::register(),
    ));
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/websearch",
    )
    .await;
    assert_eq!(
        app.panel.settings_tab(),
        Some(panels::SettingsTab::Integrations)
    );
    let focused = app
        .panel
        .sheet()
        .and_then(|sheet| sheet.focused().map(|row| row.id.clone()));
    assert_eq!(focused.as_deref(), Some("web-search-none"));
    for provider in ["/ddg", "/duckduckgo", "/exa", "/tavily", "/langsearch"] {
        assert!(!is_builtin_verb(provider), "{provider}");
    }
}
