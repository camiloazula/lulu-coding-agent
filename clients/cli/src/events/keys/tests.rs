use std::sync::Arc;

use super::*;
use crate::panels::sheet::SheetOwner;
use crate::panels::{ActivePanel, KeysSheet, ProfileSheet, SettingsTab};

/// The keys sheet with one command, focused on it.
fn help_panel() -> ActivePanel {
    let mut keys = KeysSheet::new(&[crate::slash::Cmd {
        name: "status".to_string(),
        desc: "Show status".to_string(),
        usage: String::new(),
        aliases: Vec::new(),
        shortcut: None,
        keywords: Vec::new(),
    }]);
    keys.sheet_mut().set_focus("/status");
    ActivePanel::Keys(keys)
}

#[test]
fn enter_on_help_command_submits_command_and_closes_panel() {
    let mut app = App::new(
        Some(agent::ModelRef::new(agent::Provider::OpenAi, "test-model")),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        vec![],
    );
    app.panel = help_panel();
    app.begin_agent_reply(crate::app::PendingAgentReplyKind::ModelChange)
        .unwrap();

    let action = handle_key(&mut app, KeyEvent::from(KeyCode::Enter));

    assert!(matches!(action, KeyAction::Submit(command) if command == "/status"));
    assert!(matches!(app.panel, ActivePanel::None));
}

#[test]
fn approval_prompt_has_precedence_over_an_open_panel() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        vec![],
    );
    app.panel = help_panel();
    app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
        42,
        "read",
        serde_json::Value::Null,
    ));

    let action = handle_key(&mut app, KeyEvent::from(KeyCode::Enter));

    assert!(matches!(
        action,
        KeyAction::RespondApproval {
            approval_id: 42,
            answer: agent::ApprovalAnswer::AllowOnce,
        }
    ));
    assert!(app.turn.approval_prompt.is_none());
    assert!(matches!(app.panel, ActivePanel::Keys(_)));
}

#[test]
fn pending_rebuild_blocks_panel_mutation_before_handler_runs() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        vec![],
    );
    app.panel = ActivePanel::settings(ProfileSheet::new(app.profile()));
    app.begin_agent_reply(crate::app::PendingAgentReplyKind::ModelChange)
        .unwrap();

    let action = handle_key(&mut app, KeyEvent::from(KeyCode::Enter));

    assert!(matches!(
        action,
        KeyAction::Notice { text, failed: false } if text.contains("model change")
    ));
    assert!(app.settings.config.profile.is_none());
    assert_eq!(app.panel.settings_tab(), Some(SettingsTab::Profile));
}

#[test]
fn pending_reply_blocks_changes_but_not_moving_about_the_sheet() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        vec![],
    );
    // A save on the server list starts an MCP reload; the sheet stays nested.
    crate::slash::info::mcp(&mut app);
    handle_key(&mut app, KeyEvent::from(KeyCode::Enter));
    assert!(app.panel.edits_mcp());
    app.panel.sheet_mut().unwrap().set_focus("reload");
    app.begin_agent_reply(crate::app::PendingAgentReplyKind::McpReload)
        .unwrap();

    let action = handle_key(&mut app, KeyEvent::from(KeyCode::Enter));

    assert!(matches!(
        action,
        KeyAction::Notice { text, failed: false } if text.contains("Still waiting for")
    ));
    assert!(app.panel.edits_mcp());

    // `esc` goes back one level to the integrations page (§6.2), not out of
    // the whole sheet.
    let action = handle_key(&mut app, KeyEvent::from(KeyCode::Esc));

    assert!(matches!(action, KeyAction::None));
    assert!(app.panel.is_open(), "esc closes one level, not the sheet");
    assert!(!app.panel.edits_mcp());
    assert_eq!(app.panel.settings_tab(), Some(SettingsTab::Integrations));

    // `→` still switches tab while the reply is pending.
    let action = handle_key(&mut app, KeyEvent::from(KeyCode::Right));

    assert!(matches!(action, KeyAction::None));
    assert_eq!(app.panel.settings_tab(), Some(SettingsTab::Logs));
    assert!(app.pending_reply.pending.is_some());
}

#[test]
fn active_turn_blocks_mcp_panel_before_it_can_touch_connections() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        vec![],
    );
    // `/mcp` opens the integrations page on its row; `enter` opens the
    // server list, which a turn in flight then keeps read-only.
    crate::slash::info::mcp(&mut app);
    handle_key(&mut app, KeyEvent::from(KeyCode::Enter));
    assert!(app.panel.edits_mcp());
    app.panel.sheet_mut().unwrap().set_focus("reload");
    app.start_stream();

    let action = handle_key(&mut app, KeyEvent::from(KeyCode::Enter));

    assert!(matches!(
        action,
        KeyAction::Notice { text, failed: false } if text.contains("current turn")
    ));
    assert!(app.pending_reply.pending.is_none());
    assert!(app.panel.edits_mcp());

    // The guard blocks only what edits MCP state: `esc` still goes back one
    // level to the integrations page (§6.2), not out of the whole sheet.
    let action = handle_key(&mut app, KeyEvent::from(KeyCode::Esc));

    assert!(matches!(action, KeyAction::None));
    assert!(app.panel.is_open(), "esc closes one level, not the sheet");
    assert!(!app.panel.edits_mcp());
    assert_eq!(app.panel.settings_tab(), Some(SettingsTab::Integrations));

    // Back on the server list, `→` still leaves it for the next tab.
    handle_key(&mut app, KeyEvent::from(KeyCode::Enter));
    assert!(app.panel.edits_mcp());
    let action = handle_key(&mut app, KeyEvent::from(KeyCode::Right));

    assert!(matches!(action, KeyAction::None));
    assert!(!app.panel.edits_mcp());
    assert_eq!(app.panel.settings_tab(), Some(SettingsTab::Logs));
}
