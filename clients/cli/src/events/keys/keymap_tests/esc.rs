//! Key tests of the esc ladder: the shell card, sub-screens, the detail view, the file picker.

use super::*;

/// The shell card (§9.18): `enter` on the empty input saves its runs, and
/// `esc` leaves them out, before it closes the aside card or stops the
/// turn; with the card gone, `esc` goes on down the ladder.
#[test]
fn enter_saves_and_esc_leaves_out_the_shell_card_first() {
    let mut app = test_app();
    app.shell_run_finished(shell_run("ls"));
    press(&mut app, KeyCode::Enter);
    assert!(!app.shell.is_asking());
    assert_eq!(app.shell.saved().len(), 1, "saved for the next message");

    let mut app = test_app();
    app.start_stream();
    app.open_aside("why?");
    app.shell_run_finished(shell_run("ls"));
    assert_eq!(escape_step(&app), Escape::Shell);
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::None));
    assert!(
        !app.shell.is_asking() && app.shell.saved().is_empty(),
        "skipped"
    );
    assert!(app.aside.is_open(), "the aside is next");
    assert_eq!(escape_step(&app), Escape::Aside);
}

/// Rung 2 is one level (§6.2): a sheet's sub-screen goes back to its list,
/// editing a field there cancels the edit first, and only then does `esc`
/// close the sheet. The typed text stays throughout.
#[test]
fn esc_leaves_a_sub_screen_one_level_at_a_time() {
    let cfg = agent::Config::default();
    let registry = Arc::new(crate::registration::capability_registry(
        capability_memory::register(),
        capability_mcp::register(),
    ));
    let page = CapabilitiesSheet::opened(&cfg, registry, "io-local");
    let mut app = with_panel(ActivePanel::settings(page), &[]);
    app.composer.input_buf = "draft".to_string();
    let title = |app: &App| match app.panel.sheet() {
        Some(sheet) => {
            let rows = sheet.rows();
            rows.first().map(|row| row.id.clone()).unwrap_or_default()
        }
        None => "closed".to_string(),
    };
    app.panel
        .sheet_mut()
        .expect("a sheet")
        .set_focus("set:io-local/sandbox_writable");
    let key = "cap:io-local";
    assert_eq!(title(&app), key, "the capability's settings");
    // Edit a setting.
    press(&mut app, KeyCode::Enter);
    assert_eq!(
        app.panel
            .keymap()
            .binding(Action::CancelEdit)
            .map(Binding::label),
        Some("esc".to_string())
    );
    assert_eq!(escape_step(&app), Escape::Sheet);
    press(&mut app, KeyCode::Esc);
    assert_eq!(
        title(&app),
        key,
        "the edit is cancelled, the sub-screen stays"
    );
    press(&mut app, KeyCode::Esc);
    assert_eq!(
        app.panel
            .sheet()
            .map(|sheet| sheet.title().to_string())
            .as_deref(),
        Some("Settings"),
        "back to the list"
    );
    assert!(matches!(
        app.panel.settings_tab(),
        Some(SettingsTab::Capabilities)
    ));
    press(&mut app, KeyCode::Esc);
    assert!(matches!(app.panel, ActivePanel::None));
    assert_eq!(app.composer.input_buf, "draft");
}

/// The ladder, step by step, with every rung present at once: a sheet
/// editing a field, the command list, a question and a running turn.
#[test]
fn esc_walks_the_ladder_in_order() {
    let mut app = test_app();
    app.panel = telemetry();
    // Down to the endpoint row, and edit it.
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.panel.keymap(), crate::panels::sheet::field_keymap());
    app.composer.input_buf = "/he".to_string();
    app.composer.cursor_pos = 3;
    ask(&mut app);
    app.start_stream();

    // 1. Cancel the field being edited: the sheet stays open.
    assert_eq!(escape_step(&app), Escape::Sheet);
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::None));
    assert!(matches!(app.panel.settings_tab(), Some(SettingsTab::Logs)));
    assert_ne!(app.panel.keymap(), crate::panels::sheet::field_keymap());

    // 2. Close the sheet...
    assert_eq!(escape_step(&app), Escape::Sheet);
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::None));
    assert!(!app.panel.is_open());

    // ...then the command list, which stays closed while the text stays.
    assert!(!cmd_matches(&app).is_empty());
    assert_eq!(escape_step(&app), Escape::Commands);
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::None));
    assert!(cmd_matches(&app).is_empty());

    // 3. Answer the question with its safe choice.
    assert_eq!(escape_step(&app), Escape::Deny);
    assert!(matches!(
        press(&mut app, KeyCode::Esc),
        KeyAction::RespondApproval {
            approval_id: 7,
            answer: agent::ApprovalAnswer::Deny,
        }
    ));
    assert!(app.turn.approval_prompt.is_none());

    // 4. Stop the running turn. The typed text stays.
    assert_eq!(escape_step(&app), Escape::Stop);
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::Cancel));
    assert_eq!(app.composer.input_buf, "/he");

    // 5. Once the turn has stopped, the first press of the clear: the text
    // stays until a second one.
    app.turn.is_streaming = false;
    assert_eq!(escape_step(&app), Escape::Clear);
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::None));
    assert_eq!(app.composer.input_buf, "/he");
    assert!(app.composer.esc_armed_at.is_some());
    assert!(
        cmd_matches(&app).is_empty(),
        "still closed at the same text"
    );

    // Changing the text opens the list again.
    type_text(&mut app, "l");
    assert!(!cmd_matches(&app).is_empty());
}

/// `ctrl+o` opens the detail view on the last step (§9.15); `←` `→` move
/// between steps, `/` searches, `y` copies, and `esc` walks back: the
/// search field first (rung 1), then the view (rung 2). The typed text
/// stays throughout.
#[test]
fn ctrl_o_opens_the_detail_view_and_esc_returns() {
    let mut app = test_app();
    type_text(&mut app, "draft");
    assert!(matches!(handle_key(&mut app, ctrl('o')), KeyAction::None));
    assert!(app.detail.is_none(), "no step yet: nothing opens");
    assert!(matches!(handle_key(&mut app, ctrl('r')), KeyAction::None));
    assert_eq!(
        snapshot(&app),
        snapshot(&{
            let mut app = test_app();
            type_text(&mut app, "draft");
            app
        }),
        "ctrl+r unfolds nothing any more"
    );

    let mut app = detail_app(None);
    assert_eq!(keymap(&app).context(), Context::Detail);
    assert_eq!(app.detail.as_ref().unwrap().step, 1, "the last step");
    press(&mut app, KeyCode::Left);
    assert_eq!(app.detail.as_ref().unwrap().step, 0);
    press(&mut app, KeyCode::Right);
    assert_eq!(app.detail.as_ref().unwrap().step, 1);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.detail.as_ref().unwrap().scroll, 1);
    match handle_key(&mut app, KeyEvent::from(KeyCode::Char('y'))) {
        KeyAction::CopyStep(text) => assert!(text.starts_with("$ second\n"), "{text}"),
        other => panic!("y copies: {other:?}"),
    }

    type_text(&mut app, "/");
    assert_eq!(keymap(&app), Keymap::detail(true));
    type_text(&mut app, "y/");
    assert_eq!(
        app.detail.as_ref().unwrap().search.as_ref().unwrap().query,
        "y/",
        "letters type into the field"
    );
    assert_eq!(escape_step(&app), Escape::Detail);
    press(&mut app, KeyCode::Esc);
    assert!(app.detail.as_ref().unwrap().search.is_none(), "rung 1");
    press(&mut app, KeyCode::Esc);
    assert!(app.detail.is_none(), "rung 2: back to the conversation");
    assert_eq!(app.composer.input_buf, "draft");
    assert_eq!(keymap(&app).context(), Context::Input);
}

#[test]
fn esc_closes_the_file_picker_until_the_text_changes() {
    let mut app = test_app();
    index_files(&mut app);
    type_text(&mut app, "look at @");
    assert!(app.composer.picker.is_open());
    assert_eq!(keymap(&app).context(), Context::FilePicker);

    assert_eq!(escape_step(&app), Escape::FilePicker);
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::None));
    assert!(!app.composer.picker.is_open());
    assert_eq!(app.composer.input_buf, "look at @");
    assert_eq!(keymap(&app).context(), Context::Input);

    type_text(&mut app, "s");
    assert!(app.composer.picker.is_open(), "typing reopens it");
}
