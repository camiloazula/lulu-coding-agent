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
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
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

/// `ctrl+l` clears the screen and nothing else (§6.1): the typed text, its
/// caret and its attachments stay, so `enter send` is still on offer.
#[test]
fn ctrl_l_clears_the_screen_and_keeps_the_input() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        vec![],
    );
    for ch in "draft".chars() {
        handle_key(&mut app, KeyEvent::from(KeyCode::Char(ch)));
    }
    app.composer.attachments.push(crate::app::Attachment {
        id: 1,
        part: agent::Part::Image {
            media_type: "image/png".into(),
            data: "AAAA".into(),
        },
    });

    let action = handle_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('l'), crossterm::event::KeyModifiers::CONTROL),
    );

    assert!(matches!(action, KeyAction::ClearScreen));
    assert_eq!(app.composer.input_buf, "draft");
    assert_eq!(app.composer.cursor_pos, "draft".len());
    assert_eq!(app.composer.attachments.len(), 1);
    assert!(input_keymap(&app)
        .bindings()
        .iter()
        .any(|binding| binding.action == Action::Send));
}

/// While the agent owes a reply, `ctrl+r` still shows and hides a secret field:
/// it changes no setting, and a shown key must be able to be masked again.
#[test]
fn a_pending_reply_does_not_stop_ctrl_r_on_a_secret_field() {
    let cfg = Arc::new(agent::Config::default());
    let mut app = App::new(None, Arc::clone(&cfg), Arc::clone(&cfg), None, vec![]);
    app.panel = ActivePanel::settings(crate::panels::ProvidersSheet::new(&cfg));
    // `Add provider`, then the API key's field.
    handle_key(&mut app, KeyEvent::from(KeyCode::Enter));
    app.panel
        .sheet_mut()
        .unwrap()
        .set_focus(crate::panels::providers::form::API_KEY);
    handle_key(&mut app, KeyEvent::from(KeyCode::Enter));
    handle_key(&mut app, KeyEvent::from(KeyCode::Char('k')));
    app.begin_agent_reply(crate::app::PendingAgentReplyKind::McpReload)
        .unwrap();
    let ctrl_r = KeyEvent::new(KeyCode::Char('r'), crossterm::event::KeyModifiers::CONTROL);

    assert!(matches!(handle_key(&mut app, ctrl_r), KeyAction::None));
    assert!(
        app.panel.keymap().binding(Action::HideField).is_some(),
        "shown now"
    );
    assert!(matches!(handle_key(&mut app, ctrl_r), KeyAction::None));
    assert!(app.panel.keymap().binding(Action::RevealField).is_some());
    // Typing a character is still a change the pending reply refuses.
    assert!(app.pending_reply.pending.is_some());
}
