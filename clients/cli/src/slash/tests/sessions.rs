//! Slash tests of the session commands: title, archive, resume and the palette's sessions.

use super::*;
use crate::events::senders::LoopSenders;

#[tokio::test]
async fn session_subcommands_accept_tabs_and_newlines() {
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
        "/session\tload\nsession-id",
    )
    .await;

    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::LoadSession { session_id, .. }) if session_id == "session-id"
    ));
}

/// `/title <words>` names the session the TUI is in: the list `/resume`
/// opens says the words, and the notice is the SDK's.
#[tokio::test]
async fn title_names_the_session_the_list_then_shows() {
    use agent::capabilities_core::SessionMemory as _;
    let home = tempfile::TempDir::new().unwrap();
    let memory = Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
    memory
        .save_transcript(
            "session-1",
            &[agent::Message::user("fix the bridge")],
            "m",
            "/w",
        )
        .await
        .unwrap();
    let mut app = App::new_with_runtime_capabilities(crate::app::AppSeed {
        model: Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        cfg: Arc::new(crate::app::test_config()),
        global_cfg: Arc::new(crate::app::test_config()),
        session_id: Some("session-1".to_string()),
        slash_commands: vec![],
        workspace_dirs: Arc::from([]),
        capabilities: crate::app::CapabilityHandles::new(
            capability_mcp::McpCapability::shared(),
            memory.clone(),
            Arc::default(),
        ),
    });
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/title  Bridge   rewrite",
    )
    .await;

    assert_eq!(
        memory
            .session_meta("session-1")
            .await
            .unwrap()
            .title
            .as_deref(),
        Some("Bridge rewrite")
    );
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }] if text == "Session titled: Bridge rewrite"
    ));
    assert!(op_rx.try_recv().is_err(), "the agent is not asked");

    app.conversation.transcript.pending_blocks.clear();
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/title",
    )
    .await;
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::Error { text }] if text == agent::present::TITLE_USAGE
    ));
    assert_eq!(
        memory
            .session_meta("session-1")
            .await
            .unwrap()
            .title
            .as_deref(),
        Some("Bridge rewrite")
    );
}

/// Before the first message is saved there is nothing to name, and the
/// notice says what to do.
#[tokio::test]
async fn title_before_anything_is_saved_says_to_send_a_message() {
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

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/title A name",
    )
    .await;

    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::Error { text }] if text == agent::present::TITLE_NOTHING_SAVED
    ));
}

fn sheet_ids(app: &App) -> Vec<String> {
    match &app.panel {
        panels::ActivePanel::Session(sheet) => sheet
            .session_ids()
            .into_iter()
            .map(str::to_string)
            .collect(),
        _ => panic!("the sessions sheet is not open"),
    }
}

/// `/archive` puts the session the TUI is in away and starts a new id, as
/// `/clear` does: the screen is cleared, the agent is reset, the session is
/// kept and marked, and `/resume` no longer lists it.
#[tokio::test]
async fn archive_puts_the_session_away_and_starts_a_new_one() {
    use agent::capabilities_core::SessionMemory as _;
    let home = tempfile::TempDir::new().unwrap();
    let (mut app, memory) =
        app_with_sessions(&home, Some("session-1"), &[("session-1", "fix the bridge")]).await;
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/archive",
    )
    .await;

    assert_eq!(action, SlashAction::ClearScreen);
    assert!(matches!(op_rx.try_recv().unwrap(), AgentOp::NewSession));
    assert!(
        app.session_id.is_none(),
        "a new id is reserved by the next message"
    );
    assert!(memory.session_meta("session-1").await.unwrap().archived);
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }]
            if text == "Archived fix the bridge. Started a new conversation."
    ));

    app.conversation.transcript.pending_blocks.clear();
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/resume",
    )
    .await;
    assert!(sheet_ids(&app).is_empty(), "left out of /resume");
}

/// While the session's turn runs, `/archive` says why and does nothing; a
/// session not saved yet is told to send a message first.
#[tokio::test]
async fn archive_is_refused_while_a_turn_runs_and_needs_a_saved_session() {
    use agent::capabilities_core::SessionMemory as _;
    let home = tempfile::TempDir::new().unwrap();
    let (mut app, memory) =
        app_with_sessions(&home, Some("session-1"), &[("session-1", "fix the bridge")]).await;
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    app.turn.is_streaming = true;
    let action = run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/archive",
    )
    .await;
    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }] if *text == agent::present::session_in_use("session-1")
    ));
    assert!(!memory.session_meta("session-1").await.unwrap().archived);
    assert!(op_rx.try_recv().is_err(), "no reset");
    assert_eq!(app.session_id.as_deref(), Some("session-1"));

    app.turn.is_streaming = false;
    app.conversation.transcript.pending_blocks.clear();
    app.session_id = None;
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/archive",
    )
    .await;
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }] if text == agent::present::ARCHIVE_NOTHING_SAVED
    ));
}

/// `/resume` lists what is not archived; `/resume --archived` lists the
/// archived alone, in a sheet of their own.
#[tokio::test]
async fn resume_leaves_archived_sessions_out_and_archived_lists_them_alone() {
    let home = tempfile::TempDir::new().unwrap();
    let (mut app, memory) =
        app_with_sessions(&home, None, &[("kept", "kept"), ("away", "away")]).await;
    agent::sessions::archive(memory.as_ref(), "away", false).await;
    let (op_tx, _op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/resume",
    )
    .await;
    assert_eq!(sheet_ids(&app), ["kept"]);
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/session list",
    )
    .await;
    assert_eq!(sheet_ids(&app), ["kept"]);

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/resume --archived",
    )
    .await;
    assert_eq!(sheet_ids(&app), ["away"]);
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/resume list --archived",
    )
    .await;
    assert_eq!(sheet_ids(&app), ["away"]);
}

/// `/resume` lists the pinned sessions first, in the order they were pinned,
/// however old; the `--archived` sheet is not touched by pins.
#[tokio::test]
async fn resume_lists_the_pinned_sessions_first_in_pin_order() {
    let home = tempfile::TempDir::new().unwrap();
    let (mut app, memory) = app_with_sessions(
        &home,
        None,
        &[("old", "old"), ("mid", "mid"), ("new", "new")],
    )
    .await;
    agent::sessions::pin(memory.as_ref(), "mid", true).await;
    agent::sessions::pin(memory.as_ref(), "old", true).await;
    let (op_tx, _op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/resume",
    )
    .await;
    assert_eq!(sheet_ids(&app), ["mid", "old", "new"]);
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/resume list",
    )
    .await;
    assert_eq!(sheet_ids(&app), ["mid", "old", "new"]);

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/resume --archived",
    )
    .await;
    assert!(sheet_ids(&app).is_empty());
}

/// The palette's recent sessions leave archived ones out: typing an
/// archived session's words finds nothing to load, a kept one's loads it.
#[tokio::test]
async fn the_palette_leaves_archived_sessions_out() {
    use crossterm::event::{KeyCode, KeyEvent};
    let home = tempfile::TempDir::new().unwrap();
    let (mut app, memory) =
        app_with_sessions(&home, None, &[("kept", "keptwords"), ("away", "awaywords")]).await;
    agent::sessions::archive(memory.as_ref(), "away", false).await;
    for (typed, loads) in [("awaywords", false), ("keptwords", true)] {
        session_commands::open_palette(&mut app).await;
        let (mut cfg, mut global) = (
            app.settings.config.clone(),
            app.settings.global_config.clone(),
        );
        let writer = agent::config_writer::ConfigWriter::test_sink();
        for ch in typed.chars() {
            app.panel.send_key(
                KeyEvent::from(KeyCode::Char(ch)),
                &mut cfg,
                &mut global,
                &writer,
            );
        }
        let action = app.panel.send_key(
            KeyEvent::from(KeyCode::Enter),
            &mut cfg,
            &mut global,
            &writer,
        );
        assert_eq!(
            matches!(action, panels::PanelAction::LoadSession(_)),
            loads,
            "{typed}"
        );
    }
}

#[tokio::test]
async fn session_subcommands_are_case_insensitive_like_acp() {
    let home = tempfile::TempDir::new().unwrap();
    let mut app = App::new_with_runtime_capabilities(crate::app::AppSeed {
        model: Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        cfg: Arc::new(crate::app::test_config()),
        global_cfg: Arc::new(crate::app::test_config()),
        session_id: None,
        slash_commands: vec![],
        workspace_dirs: Arc::from([]),
        capabilities: crate::app::CapabilityHandles::new(
            capability_mcp::McpCapability::shared(),
            Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf())),
            Arc::default(),
        ),
    });
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/session LIST",
    )
    .await;

    assert!(matches!(app.panel, panels::ActivePanel::Session(_)));
}
