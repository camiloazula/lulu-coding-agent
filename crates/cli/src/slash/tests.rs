use super::*;
use crate::app::{App, PendingMsg, SlashCap};
use std::sync::{Arc, PoisonError};

fn write_project_skill(workspace: &std::path::Path, name: &str, description: &str) {
    let dir = workspace.join(".lulu/skills").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {description}\n---\nBody\n"),
    )
    .unwrap();
}

fn skills_slash_cap() -> SlashCap {
    let instance = capability_skills::register();
    let commands = instance.slash_commands().to_vec();
    SlashCap { instance, commands }
}

#[test]
fn every_builtin_palette_command_is_known() {
    for c in COMMANDS {
        assert!(
            is_builtin_verb(c.name),
            "palette verb /{} not recognized",
            c.name
        );
    }
}

#[test]
fn dispatcher_aliases_are_known() {
    assert!(is_builtin_verb("quit"));
    assert!(is_builtin_verb("/quit"));
    assert!(is_builtin_verb("/exit"));
    assert!(is_builtin_verb("tabily"));
    assert!(is_builtin_verb("/tabily"));
    assert!(is_builtin_verb("duckduckgo"));
    assert!(is_builtin_verb("/duckduckgo"));
}

#[test]
fn recognition_is_case_insensitive() {
    // `handle_slash` lowercases the verb, so detection must too.
    assert!(is_builtin_verb("/Clear"));
    assert!(is_builtin_verb("/MODEL"));
    assert!(is_builtin_verb("/Quit"));
}

#[test]
fn file_paths_and_non_commands_are_not_verbs() {
    assert!(!is_builtin_verb("/Users/me/screenshot.png"));
    assert!(!is_builtin_verb("/tmp/report.pdf"));
    assert!(!is_builtin_verb("/notacommand"));
    assert!(!is_builtin_verb("/"));
    assert!(!is_builtin_verb(""));
    assert!(!is_builtin_verb("   "));
}

#[test]
fn known_verbs_with_args_are_recognized_by_first_word() {
    // `handle_submit` passes only the first whitespace-delimited word.
    assert!(is_builtin_verb("session")); // verb extracted upstream
    assert!(is_builtin_verb("model"));
}

#[tokio::test]
async fn skills_slash_dispatch_opens_panel() {
    let mut app = App::new(
        "test".to_string(),
        Arc::new(config::Config::default()),
        Arc::new(config::Config::default()),
        None,
        vec![skills_slash_cap()],
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/skills").await;

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(app.panel, panels::ActivePanel::Skills(_)));
}

#[tokio::test]
async fn mcp_slash_dispatch_opens_panel() {
    let mut app = App::new(
        "test".to_string(),
        Arc::new(config::Config::default()),
        Arc::new(config::Config::default()),
        None,
        vec![],
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/mcp").await;

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(app.panel, panels::ActivePanel::Mcp(_)));
}

#[tokio::test]
async fn exit_slash_returns_quit_action() {
    let mut app = App::new(
        "test".to_string(),
        Arc::new(config::Config::default()),
        Arc::new(config::Config::default()),
        None,
        vec![],
    );
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/exit").await;

    assert_eq!(action, SlashAction::Quit);
    assert!(op_rx.try_recv().is_err());
}

#[tokio::test]
async fn clear_slash_resets_view_and_requests_screen_clear() {
    let mut app = App::new(
        "test".to_string(),
        Arc::new(config::Config::default()),
        Arc::new(config::Config::default()),
        Some("session-1".to_string()),
        vec![],
    );
    app.pending_blocks.push(TurnBlock::UserBar {
        text: "old prompt".to_string(),
    });
    app.push_transcript_cell(TurnBlock::System {
        text: "old transcript".to_string(),
    });
    app.active_block = Some(TurnBlock::Text {
        text: "streaming".to_string(),
    });
    app.stream_in_fence = true;
    app.last_pushed_was_blank = false;
    app.last_pushed_kind = Some(crate::turn::BlockKind::Text);
    app.last_response = "old response".to_string();
    app.pending_user_msgs.push_back(PendingMsg {
        text: "queued".to_string(),
        images: Vec::new(),
    });
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/clear").await;

    assert_eq!(action, SlashAction::ClearScreen);
    assert!(matches!(op_rx.try_recv().unwrap(), EngineOp::NewSession));
    assert!(app.transcript_cells.is_empty());
    assert!(app.active_block.is_none());
    assert!(!app.stream_in_fence);
    assert!(app.last_pushed_was_blank);
    assert!(app.last_pushed_kind.is_none());
    assert!(app.last_response.is_empty());
    assert!(app.pending_user_msgs.is_empty());
    assert!(app.session_id.is_none());
    assert!(matches!(
        app.pending_blocks.as_slice(),
        [TurnBlock::System { text }] if text == "Conversation cleared."
    ));
}

#[tokio::test]
async fn clear_slash_cancels_stream_before_new_session() {
    let mut app = App::new(
        "test".to_string(),
        Arc::new(config::Config::default()),
        Arc::new(config::Config::default()),
        Some("old-session".to_string()),
        vec![],
    );
    app.start_stream();
    app.active_block = Some(TurnBlock::Text {
        text: "old answer".to_string(),
    });
    let (op_tx, mut op_rx) = mpsc::channel(2);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = handle_slash(&mut app, &op_tx, &pending_tx, "/clear").await;

    assert_eq!(action, SlashAction::ClearScreen);
    assert!(matches!(op_rx.try_recv().unwrap(), EngineOp::Cancel));
    assert!(matches!(op_rx.try_recv().unwrap(), EngineOp::NewSession));
    assert!(app.suppress_engine_events_until_session_cleared);
    assert!(app.is_streaming);
    assert!(app.active_block.is_none());
    assert!(app.session_id.is_none());
}

#[tokio::test]
async fn web_search_provider_slash_dispatch_opens_settings_panel() {
    let mut app = App::new(
        "test".to_string(),
        Arc::new(config::Config::default()),
        Arc::new(config::Config::default()),
        None,
        vec![],
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    handle_slash(&mut app, &op_tx, &pending_tx, "/ddg").await;
    assert!(matches!(
        app.panel,
        panels::ActivePanel::CapabilitySettings(_)
    ));

    handle_slash(&mut app, &op_tx, &pending_tx, "/exa").await;
    assert!(matches!(
        app.panel,
        panels::ActivePanel::CapabilitySettings(_)
    ));

    handle_slash(&mut app, &op_tx, &pending_tx, "/tavily").await;
    assert!(matches!(
        app.panel,
        panels::ActivePanel::CapabilitySettings(_)
    ));
}

#[test]
fn skill_slash_invocation_dispatches_as_chat() {
    let _guard = crate::test_support::WORKSPACE_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let workspace = tempfile::tempdir().unwrap();
    write_project_skill(workspace.path(), "manual-test", "Manual smoke-test skill");
    capabilities_core::set_workspace_dirs(vec![workspace.path().to_path_buf()]);
    let mut app = App::new(
        "test".to_string(),
        Arc::new(config::Config::default()),
        Arc::new(config::Config::default()),
        None,
        vec![skills_slash_cap()],
    );
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    assert!(is_known_verb(&app, "manual-test"));
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(handle_slash(
            &mut app,
            &op_tx,
            &pending_tx,
            "/manual-test check the support file",
        ));

    match op_rx.try_recv().unwrap() {
        EngineOp::Chat { text, images } => {
            assert!(images.is_empty());
            assert!(text.contains("Use the `manual-test` skill"));
            assert!(text.contains("check the support file"));
        }
        other => panic!("expected skill slash to dispatch chat, got {other:?}"),
    }
    assert!(app.is_streaming);
}

#[test]
fn skill_slash_commands_appear_in_palette_when_capability_active() {
    let _guard = crate::test_support::WORKSPACE_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let workspace = tempfile::tempdir().unwrap();
    write_project_skill(workspace.path(), "manual-test", "Manual smoke-test skill");
    capabilities_core::set_workspace_dirs(vec![workspace.path().to_path_buf()]);
    let app = App::new(
        "test".to_string(),
        Arc::new(config::Config::default()),
        Arc::new(config::Config::default()),
        None,
        vec![skills_slash_cap()],
    );

    let matches = palette(&app);
    assert!(matches
        .iter()
        .any(|cmd| { cmd.name == "manual-test" && cmd.desc == "Manual smoke-test skill" }));
}

#[test]
fn skill_slash_commands_are_disabled_with_capability() {
    let _guard = crate::test_support::WORKSPACE_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let workspace = tempfile::tempdir().unwrap();
    write_project_skill(workspace.path(), "manual-test", "Manual smoke-test skill");
    capabilities_core::set_workspace_dirs(vec![workspace.path().to_path_buf()]);
    let app = App::new(
        "test".to_string(),
        Arc::new(config::Config::default()),
        Arc::new(config::Config::default()),
        None,
        Vec::new(),
    );

    assert!(!is_known_verb(&app, "manual-test"));
    assert!(!palette(&app).iter().any(|cmd| cmd.name == "manual-test"));
}

#[tokio::test]
async fn skills_subcommands_open_panel_without_mutating_config() {
    let mut merged = config::Config {
        model: Some("openai:project".to_string()),
        ..config::Config::default()
    };
    merged
        .providers
        .entry("openai".to_string())
        .or_default()
        .base_url = Some("http://project-only.invalid/v1".to_string());
    let global = config::Config::default();
    let mut app = App::new(
        "test".to_string(),
        Arc::new(merged),
        Arc::new(global),
        None,
        Vec::new(),
    );

    let (op_tx, mut op_rx) = mpsc::channel(1);
    handle_skills_cli(&mut app, &op_tx, "trust project");

    assert!(matches!(app.panel, panels::ActivePanel::Skills(_)));
    assert!(app.global_config.skills_trusted_pins().is_empty());
    assert!(op_rx.try_recv().is_err());
    assert!(matches!(
        app.pending_blocks.last(),
        Some(TurnBlock::System { text }) if text.contains("interactive skills panel")
    ));
}
