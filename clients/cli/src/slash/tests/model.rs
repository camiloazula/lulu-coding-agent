//! Slash tests of the profile, effort and model commands, and a pending switch holding others.

use super::*;
use crate::events::senders::LoopSenders;

/// Answer the palette refresh a profile change asks for with `commands`,
/// returning the ops the agent got before it.
fn answer_command_refresh(
    mut op_rx: mpsc::Receiver<AgentOp>,
    commands: Vec<SlashCommandSpec>,
) -> tokio::task::JoinHandle<(Vec<AgentOp>, mpsc::Receiver<AgentOp>)> {
    tokio::spawn(async move {
        let mut before = Vec::new();
        while let Some(op) = op_rx.recv().await {
            match op {
                AgentOp::SlashCommands { session_id, reply } => {
                    assert_eq!(session_id, "s-1", "the session's own commands");
                    reply.send(commands).unwrap();
                    return (before, op_rx);
                }
                op => before.push(op),
            }
        }
        panic!("the agent channel closed before the command refresh");
    })
}

/// `/profile <profile>` switches the current session at once, mid-turn
/// included, accepts any case, saves the default, and refreshes the palette
/// with that session's commands (its profile's skills).
#[tokio::test]
async fn profile_switches_the_session_mid_turn_and_saves_the_default() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    app.session_id = Some("s-1".to_string());
    app.start_stream();
    let (op_tx, op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let skill = SlashCommandSpec::new("claude-skill", "a skill").model_turn();
    let agent = answer_command_refresh(op_rx, vec![skill]);

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/profile Claude",
    )
    .await;
    let (before, mut op_rx) = agent.await.unwrap();
    assert!(matches!(
        before.as_slice(),
        [AgentOp::SetSessionSetting { session_id, name, value, .. }]
            if session_id == "s-1" && name == "profile" && value == "claude"
    ));
    assert_eq!(app.settings.slash_commands.len(), 1);
    assert_eq!(app.settings.slash_commands[0].name, "claude-skill");
    assert!(app.turn.is_streaming, "the turn keeps running");
    assert_eq!(
        app.settings.global_config.profile.as_deref(),
        Some("claude")
    );
    assert_eq!(app.settings.config.profile.as_deref(), Some("claude"));
    assert_eq!(
        app.profile(),
        agent::config::Profile::Claude,
        "the saved default, before the agent confirms the session's"
    );
    app.session_setting_changed("s-1", "profile", "claude");
    assert_eq!(app.profile(), agent::config::Profile::Claude);
    // The save hands the agent the new config after the switch.
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { cfg, .. }) if cfg.profile.as_deref() == Some("claude")
    ));

    // An alias is sent as its canonical profile.
    let agent = answer_command_refresh(
        std::mem::replace(&mut op_rx, mpsc::channel(1).1),
        Vec::new(),
    );
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/profile codex",
    )
    .await;
    let (before, _) = agent.await.unwrap();
    assert!(matches!(
        before.as_slice(),
        [AgentOp::SetSessionSetting { name, value, .. }] if name == "profile" && value == "agents"
    ));

    // A session boundary is back at the configured default: the last one
    // saved.
    app.reset_session_settings();
    assert_eq!(app.profile(), agent::config::Profile::Agents);
}

/// `/clear` starts a session at the configured profile: when the old one had
/// chosen another, the palette lists the configured profile's skills again.
#[tokio::test]
async fn clear_after_a_profile_change_lists_the_default_profiles_skills() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![SlashCommandSpec::new("claude-skill", "a skill")],
    );
    app.session_id = Some("s-1".to_string());
    app.settings.session_profile = Some(agent::config::Profile::Claude);
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let agent = tokio::spawn(async move {
        assert!(matches!(op_rx.recv().await, Some(AgentOp::NewSession)));
        match op_rx.recv().await {
            Some(AgentOp::SlashCommands { session_id, reply }) => {
                assert_eq!(session_id, "", "no session yet: the configured profile");
                reply
                    .send(vec![SlashCommandSpec::new("agents-skill", "a skill")])
                    .unwrap();
            }
            other => panic!("expected a command refresh, got {other:?}"),
        }
    });

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/clear",
    )
    .await;
    agent.await.unwrap();
    assert_eq!(app.settings.slash_commands[0].name, "agents-skill");
}

/// `--save` also makes the profile the configured default and hands the
/// agent the new config; the sheet's `ctrl+s` takes the same path.
#[tokio::test]
async fn profile_save_writes_the_default_and_refreshes_the_agent() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    app.session_id = Some("s-1".to_string());
    let (op_tx, op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let agent = answer_command_refresh(op_rx, Vec::new());

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/profile claude",
    )
    .await;
    let (before, mut op_rx) = agent.await.unwrap();
    assert!(matches!(
        before.as_slice(),
        [AgentOp::SetSessionSetting { name, value, .. }] if name == "profile" && value == "claude"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { cfg, .. }) if cfg.profile.as_deref() == Some("claude")
    ));
    assert_eq!(
        app.settings.config.profile(),
        agent::config::Profile::Claude
    );
    assert_eq!(
        app.settings.global_config.profile.as_deref(),
        Some("claude")
    );
}

#[tokio::test]
async fn invalid_profile_is_an_error_and_does_not_refresh_config() {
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
        "/profile unknown",
    )
    .await;

    assert_eq!(action, SlashAction::Continue);
    assert!(app.settings.config.profile.is_none());
    assert!(app.settings.global_config.profile.is_none());
    assert!(op_rx.try_recv().is_err());
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::Error { text }] if *text == agent::present::unknown_setting(
            agent::present::SessionSetting::Profile,
            "unknown",
            None,
            &["agents", "claude", "off"],
        )
    ));
}

#[tokio::test]
async fn pending_model_rebuild_blocks_newer_local_config_mutations() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    app.session_id = Some("s-1".to_string());
    app.begin_agent_reply(crate::app::PendingAgentReplyKind::ModelChange)
        .unwrap();
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/permissions manual",
    )
    .await;
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/effort high",
    )
    .await;
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/profile claude",
    )
    .await;

    assert!(app.settings.config.permission_mode().is_none());
    assert_eq!(
        app.settings.config.effort(&agent::ProviderName::openai()),
        agent::config::DEFAULT_EFFORT
    );
    assert!(app.settings.config.profile.is_none());
    // The mode still switches the session (taking a turn out of `bypass`
    // waits for nothing); only its save waits, and says so.
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { name, value, .. }) if name == "mode" && value == "manual"
    ));
    assert!(
        op_rx.try_recv().is_err(),
        "nothing saved, nothing else sent"
    );
    assert!(app
        .conversation
        .transcript
        .pending_blocks
        .iter()
        .any(|block| matches!(block, TurnBlock::System { text } if text.ends_with("not saved while waiting for model change"))));
}

/// `/effort <level>` switches the current session at once, mid-turn
/// included, and saves the provider's default; a level the selected provider
/// does not accept is rejected before anything is sent.
#[tokio::test]
async fn effort_switches_the_session_mid_turn_and_saves_the_default() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    app.session_id = Some("s-1".to_string());
    app.start_stream();
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/effort HIGH",
    )
    .await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { session_id, name, value, .. })
            if session_id == "s-1" && name == "effort" && value == "high"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { .. })
    ));

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/effort max",
    )
    .await;
    assert!(op_rx.try_recv().is_err(), "`max` is not an OpenAI level");
    assert_eq!(
        app.settings
            .global_config
            .effort(&agent::ProviderName::openai()),
        "high",
        "the level saved, not the refused one"
    );
}

/// An effort change waits for a pending model switch, mid-turn included:
/// the TUI still holds the outgoing provider, so it can neither vouch for a
/// level (`none` is an `openai` level, not an `anthropic` one) nor tell
/// which provider the agent files it under. Nothing is sent or reported as
/// applied; once the switch lands, levels are checked and recorded against
/// the new provider.
#[tokio::test]
async fn an_effort_change_waits_for_a_pending_model_switch() {
    use agent::ProviderName;
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    app.session_id = Some("s-1".to_string());
    app.start_stream();
    let generation = app
        .begin_agent_reply(crate::app::PendingAgentReplyKind::ModelChange)
        .unwrap();
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/effort none",
    )
    .await;
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/effort high",
    )
    .await;
    // The picker's path.
    permissions::set_effort(&mut app, &op_tx, "high").await;

    assert!(op_rx.try_recv().is_err(), "nothing sent mid-switch");
    assert!(app.settings.session_effort.is_empty());
    let blocks = std::mem::take(&mut app.conversation.transcript.pending_blocks);
    assert_eq!(blocks.len(), 3);
    assert!(blocks.iter().all(|block| matches!(
        block,
        TurnBlock::System { text } if text.contains("Still waiting for model change")
    )));

    // The switch lands: the agent now runs Anthropic.
    let _ = app.finish_agent_reply(generation, crate::app::PendingAgentReplyKind::ModelChange);
    app.settings.model = Some("anthropic:test".parse().unwrap());

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/effort none",
    )
    .await;
    assert!(
        op_rx.try_recv().is_err(),
        "`none` is not an Anthropic level"
    );
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/effort high",
    )
    .await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { session_id, name, value, .. })
            if session_id == "s-1" && name == "effort" && value == "high"
    ));
    app.session_setting_changed("s-1", "effort", "high");
    assert_eq!(
        app.settings
            .session_effort
            .get(&ProviderName::anthropic())
            .map(String::as_str),
        Some("high")
    );
    assert!(!app
        .settings
        .session_effort
        .contains_key(&ProviderName::openai()));
}

#[tokio::test]
async fn model_argument_uses_pending_model_change_path_with_tab_separator() {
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
        "/model\topenai:test-model",
    )
    .await;

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetModel { model, .. }) if model.to_string() == "openai:test-model"
    ));
    assert!(app.pending_reply.pending.is_some());
}

/// A provider's name may carry spaces: `/model` takes the rest of the line, so
/// `Work OpenAI:gpt-5.5` reaches the agent whole.
#[tokio::test]
async fn model_argument_takes_a_provider_name_with_spaces() {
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

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/model Work OpenAI:gpt-5.5",
    )
    .await;

    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetModel { model, .. })
            if model.provider.as_str() == "Work OpenAI" && model.id == "gpt-5.5"
    ));
}

#[tokio::test]
async fn bare_model_still_opens_the_picker() {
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

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/model",
    )
    .await;

    assert!(matches!(
        app.panel.settings_tab(),
        Some(panels::SettingsTab::Model)
    ));
    assert!(op_rx.try_recv().is_err());
}
