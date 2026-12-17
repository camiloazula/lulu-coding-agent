//! Key-action tests of approvals, panel operations, and the saved permission and thinking levels.

use super::*;
use crate::events::senders::LoopSenders;

/// An allow is only the answer; `Deny, and tell Lulu why` also stops the
/// turn, so the input is the user's to say why.
#[test]
fn a_deny_stops_the_turn_and_an_allow_does_not() {
    use agent::ApprovalAnswer::{AllowForSession, AllowOnce, Deny};
    for answer in [AllowOnce, AllowForSession] {
        let ops = approval_ops(4, answer);
        assert_eq!(ops.len(), 1, "{answer:?}");
        assert!(matches!(
            ops[0],
            AgentOp::ApprovalResponse { approval_id: 4, answer: sent } if sent == answer
        ));
    }
    let ops = approval_ops(4, Deny);
    assert!(matches!(
        ops.as_slice(),
        [
            AgentOp::ApprovalResponse {
                approval_id: 4,
                answer: Deny
            },
            AgentOp::CancelDenied
        ]
    ));
}

/// `↓` then `enter` in the open sheet `panel`: what the sheet asks for.
fn choose_from(app: &mut App, panel: &mut ActivePanel) -> PanelAction {
    use crossterm::event::{KeyCode, KeyEvent};
    let mut press = |key| {
        panel.send_key(
            key,
            &mut app.settings.config,
            &mut app.settings.global_config,
            &app.settings.config_writer,
        )
    };
    let _ = press(KeyEvent::from(KeyCode::Down));
    press(KeyEvent::from(KeyCode::Enter))
}

/// A `!cmd` run going, so a test can tell whether a notice touched the
/// runs.
fn with_a_run_going(app: &mut App) {
    drop(app.shell.start(
        "true".to_string(),
        std::path::PathBuf::from("."),
        Duration::from_secs(1),
    ));
    assert!(app.shell.is_running());
}

/// What a settled operation leaves in `app`: rows of text, and no `!cmd`
/// run's trace: no shell card, nothing to save, the runs as they were.
fn assert_only_rows(app: &App) {
    assert!(!app.shell.is_asking(), "no shell card");
    assert!(app.shell.saved().is_empty(), "nothing to save");
    assert!(app.shell.is_running(), "the runs untouched");
    assert!(
        app.conversation
            .transcript
            .pending_blocks
            .iter()
            .all(|block| matches!(block, TurnBlock::System { .. } | TurnBlock::Error { .. })),
        "rows of text only: {:?}",
        app.conversation.transcript.pending_blocks
    );
}

/// A background operation settles as a notice, or an error: a row, and no
/// `!cmd` run's end.
#[test]
fn a_settled_operation_is_a_row_and_no_run_ends() {
    let mut app = app();
    with_a_run_going(&mut app);
    settle_operation(
        &mut app,
        OperationNotice::Done(agent::mcp_config::DISCONNECTED.to_string()),
    );
    settle_operation(
        &mut app,
        OperationNotice::Failed("MCP reload failed: offline".to_string()),
    );
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }, TurnBlock::Error { text: error }]
            if text == agent::mcp_config::DISCONNECTED && error.contains("offline")
    ));
    assert_only_rows(&app);
}

/// The panel operations that settle in the background (an MCP
/// disconnect) send their notice over the operations' channel, which
/// the run loop prints as a row.
#[tokio::test]
async fn a_panel_operation_settles_as_a_notice_row() {
    for (action, notice) in [(PanelAction::McpDisconnect, agent::mcp_config::DISCONNECTED)] {
        let mut app = app();
        with_a_run_going(&mut app);
        let (op_tx, _op_rx) = mpsc::channel(4);
        let (notice_tx, mut notice_rx) = mpsc::unbounded_channel();
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        dispatch_panel_action(
            &mut app,
            &LoopSenders::for_test(&op_tx, &pending_tx).with_notice(&notice_tx),
            action,
        )
        .await;

        let result = tokio::time::timeout(Duration::from_secs(30), notice_rx.recv())
            .await
            .expect("the operation settles")
            .expect("its result is sent");
        assert_eq!(result, OperationNotice::Done(notice.to_string()));
        settle_operation(&mut app, result);
        assert!(matches!(
            app.conversation.transcript.pending_blocks.last(),
            Some(TurnBlock::System { text }) if text == notice
        ));
        assert_only_rows(&app);
    }
}

#[tokio::test]
async fn selecting_a_permission_mode_saves_it_as_the_default() {
    let mut app = app();
    app.session_id = Some("s-1".to_string());
    app.panel = ActivePanel::settings(PermissionsSheet::new(capability_permission::Mode::Manual));
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    dispatch_panel_action(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        PanelAction::SetPermissionMode {
            mode: capability_permission::Mode::Auto,
        },
    )
    .await;

    assert!(!app.panel.is_open());
    // The session's mode goes to the agent, and the new default with the
    // config it is saved in, so a new session starts in it.
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { session_id, name, value, .. })
            if session_id == "s-1" && name == "mode" && value == "auto"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { cfg, .. })
            if cfg.permission_mode().as_deref() == Some("auto")
    ));
    assert_eq!(
        app.settings.global_config.permission_mode().as_deref(),
        Some("auto")
    );
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }] if text == "Saved as default: permission mode auto"
    ));
}

/// `shift+tab` saves the mode it moves to, so a new session starts in
/// it, and says nothing; while a rebuild is in flight the session still
/// switches at once, and the notice says the default is not saved.
#[tokio::test]
async fn cycling_the_permission_mode_saves_it_as_the_default() {
    use capability_permission::Mode;
    let mut app = app();
    app.session_id = Some("s-1".to_string());
    let (op_tx, mut op_rx) = mpsc::channel(4);

    assert_eq!(app.cycle_permission_mode(&op_tx).await, None);
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { name, value, .. })
            if name == "mode" && value == Mode::Auto.next().as_str()
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { .. })
    ));
    assert_eq!(
        app.settings.global_config.permission_mode().as_deref(),
        Some(Mode::Auto.next().as_str()),
        "the configured default was auto, the next is saved"
    );
    assert!(app.conversation.transcript.pending_blocks.is_empty());

    app.begin_agent_reply(PendingAgentReplyKind::ModelChange);
    let notice = app.cycle_permission_mode(&op_tx).await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { name, .. }) if name == "mode"
    ));
    assert!(op_rx.try_recv().is_err(), "nothing saved while waiting");
    assert_eq!(
        app.settings.global_config.permission_mode().as_deref(),
        Some(Mode::Auto.next().as_str())
    );
    assert!(notice
        .as_deref()
        .is_some_and(|notice| notice.ends_with("not saved while waiting for model change")));
}

/// `enter` in the sheet saves: the session switches, the config gets the
/// new default, and the agent is handed that config.
#[tokio::test]
async fn choosing_a_permission_mode_in_the_picker_writes_the_default() {
    let mut app = app();
    app.session_id = Some("s-1".to_string());
    let mut panel =
        ActivePanel::settings(PermissionsSheet::new(capability_permission::Mode::Manual));
    let action = choose_from(&mut app, &mut panel);
    assert!(matches!(
        action,
        PanelAction::SetPermissionMode {
            mode: capability_permission::Mode::Auto
        }
    ));
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    dispatch_panel_action(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        action,
    )
    .await;

    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { value, .. }) if value == "auto"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { cfg, .. })
            if cfg.permission_mode().as_deref() == Some("auto")
    ));
    assert_eq!(
        app.settings.global_config.permission_mode().as_deref(),
        Some("auto")
    );
}

#[tokio::test]
async fn selecting_a_thinking_level_saves_it_as_the_default() {
    let mut app = app();
    app.session_id = Some("s-1".to_string());
    app.panel = ActivePanel::settings(EffortSheet::new(&["low", "high"], "low"));
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    dispatch_panel_action(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        PanelAction::SetEffort {
            level: "high".to_string(),
        },
    )
    .await;

    assert!(!app.panel.is_open());
    // The session's effort goes to the agent, and the provider's new
    // default is saved.
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { session_id, name, value, .. })
            if session_id == "s-1" && name == "effort" && value == "high"
    ));
    assert_eq!(
        app.settings
            .global_config
            .effort(&agent::ProviderName::openai()),
        "high"
    );
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }] if text == "Saved as default: effort high for openai"
    ));
}

/// `enter` in the effort sheet saves: the session switches, the
/// provider's default is written, and the agent is handed that config.
#[tokio::test]
async fn choosing_a_thinking_level_in_the_picker_writes_the_default() {
    let mut app = app();
    app.session_id = Some("s-1".to_string());
    let mut panel = ActivePanel::settings(EffortSheet::new(&["low", "high"], "low"));
    let action = choose_from(&mut app, &mut panel);
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    dispatch_panel_action(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        action,
    )
    .await;

    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { name, value, .. })
            if name == "effort" && value == "high"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { cfg, .. })
            if cfg.effort(&agent::ProviderName::openai()) == "high"
    ));
    assert_eq!(
        app.settings
            .global_config
            .effort(&agent::ProviderName::openai()),
        "high"
    );
}

/// A level from an earlier model's list (`max` is Anthropic's, and the
/// model in use is `OpenAI`'s) is refused: the session and the config
/// keep their effort, as for `/effort max`.
#[tokio::test]
async fn saving_another_providers_effort_level_writes_nothing() {
    let names = agent::providers::effort_level_names;
    assert!(names(agent::BackendProtocol::Anthropic).contains(&"max"));
    assert!(!names(agent::BackendProtocol::OpenAi).contains(&"max"));
    let mut app = app();
    app.session_id = Some("s-1".to_string());
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    dispatch_panel_action(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        PanelAction::SetEffort {
            level: "max".to_string(),
        },
    )
    .await;

    assert!(op_rx.try_recv().is_err(), "nothing sent to the agent");
    assert_eq!(
        app.settings
            .global_config
            .effort(&agent::ProviderName::openai()),
        agent::config::DEFAULT_EFFORT
    );
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::Error { text }] if text.starts_with("Unknown effort 'max' for openai")
    ));
}
