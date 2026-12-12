//! Key tests of the input: a mention, clearing the text, enter, `?`, shift+tab and ctrl+c.

use super::*;

/// `tab` on a file leaves `@path` against the caret, which is still a mention,
/// so the picker goes on listing it; `enter`'s space ends it. A name with a
/// space is written escaped, as the loader reads it.
#[test]
fn tab_and_enter_insert_the_focused_file_as_a_mention() {
    let mut app = test_app();
    index_files(&mut app);
    app.composer.picker.set_index(vec![
        FileEntry {
            rel_path: "README.md".to_string(),
            name: "README.md".to_string(),
            is_dir: false,
            len: 0,
        },
        FileEntry {
            rel_path: "my notes.md".to_string(),
            name: "my notes.md".to_string(),
            is_dir: false,
            len: 0,
        },
    ]);
    type_text(&mut app, "see @RE");
    assert!(matches!(press(&mut app, KeyCode::Tab), KeyAction::None));
    assert_eq!(app.composer.input_buf, "see @README.md");
    assert!(app.composer.picker.is_open(), "still the mention");
    assert!(matches!(press(&mut app, KeyCode::Enter), KeyAction::None));
    assert_eq!(app.composer.input_buf, "see @README.md ");
    assert!(!app.composer.picker.is_open(), "the space ended it");

    type_text(&mut app, "@my");
    assert!(matches!(press(&mut app, KeyCode::Enter), KeyAction::None));
    assert_eq!(app.composer.input_buf, "see @README.md @my\\ notes.md ");
}

/// One `esc` with text in the input keeps the text, and a second in a row
/// clears it; a key between them disarms it. While a turn runs, `esc` stops
/// it and keeps the text.
#[test]
fn esc_twice_clears_the_typed_text() {
    let mut app = test_app();
    type_text(&mut app, "draft");
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::None));
    assert_eq!(app.composer.input_buf, "draft");

    // A key between the presses starts the count again.
    press(&mut app, KeyCode::Left);
    assert!(app.composer.esc_armed_at.is_none());
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::None));
    assert_eq!(app.composer.input_buf, "draft");

    // A first press older than the window arms again rather than clears.
    app.composer.esc_armed_at = std::time::Instant::now()
        .checked_sub(crate::app::DOUBLE_PRESS_WINDOW + std::time::Duration::from_millis(1));
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::None));
    assert_eq!(app.composer.input_buf, "draft");

    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::None));
    assert_eq!(app.composer.input_buf, "");
    assert_eq!(app.composer.cursor_pos, 0);
    assert!(app.composer.esc_armed_at.is_none());
    // Nothing left to clear.
    assert_eq!(escape_step(&app), Escape::Nothing);

    type_text(&mut app, "draft");
    app.start_stream();
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::Cancel));
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::Cancel));
    assert_eq!(app.composer.input_buf, "draft");
}

/// `ctrl+c` clears the input in one press, idle or while a turn runs; the
/// turn goes on. `ctrl+u` no longer clears it.
#[test]
fn ctrl_c_clears_the_typed_text() {
    let mut app = test_app();
    type_text(&mut app, "draft");
    assert!(matches!(handle_key(&mut app, ctrl('u')), KeyAction::None));
    assert_eq!(app.composer.input_buf, "draft");
    assert!(matches!(handle_key(&mut app, ctrl('c')), KeyAction::None));
    assert_eq!(app.composer.input_buf, "");
    assert_eq!(app.composer.cursor_pos, 0);
    assert!(
        app.turn.ctrl_c_armed_at.is_none(),
        "clearing never arms quit"
    );

    type_text(&mut app, "next");
    app.start_stream();
    assert!(matches!(handle_key(&mut app, ctrl('c')), KeyAction::None));
    assert_eq!(app.composer.input_buf, "");
    assert!(app.turn.is_streaming, "the turn goes on");
}

/// The problem states' `enter` (§9.10): after a turn stopped before
/// finishing, `enter` on the empty input sends the message that resumes it;
/// after a failed turn, it runs `/retry`. With text typed, `enter` sends the
/// text; with no problem, it does nothing.
#[test]
fn enter_on_an_empty_input_resumes_or_retries_the_last_turn() {
    let mut app = test_app();
    assert!(matches!(press(&mut app, KeyCode::Enter), KeyAction::None));

    app.turn.redo = Some(crate::keymap::Redo::Resume);
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        KeyAction::Submit(text) if text == RESUME_MESSAGE
    ));
    app.turn.redo = Some(crate::keymap::Redo::TryAgain);
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        KeyAction::Submit(command) if command == "/retry"
    ));
    type_text(&mut app, "why");
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        KeyAction::Submit(text) if text == "why"
    ));
    app.start_stream();
    assert!(matches!(press(&mut app, KeyCode::Enter), KeyAction::None));
}

#[test]
fn question_mark_opens_the_keys_only_on_an_empty_input() {
    let mut app = test_app();
    let question_mark = KeyEvent::new(KeyCode::Char('?'), KeyModifiers::SHIFT);
    assert!(matches!(
        handle_key(&mut app, question_mark),
        KeyAction::Submit(command) if command == "/keys"
    ));
    assert_eq!(app.composer.input_buf, "");

    type_text(&mut app, "why");
    assert!(matches!(
        handle_key(&mut app, question_mark),
        KeyAction::None
    ));
    assert_eq!(app.composer.input_buf, "why?");
}

#[test]
fn shift_tab_cycles_the_mode_from_the_input_only() {
    let shift_tab = KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT);
    let mut app = test_app();
    assert!(matches!(
        handle_key(&mut app, shift_tab),
        KeyAction::CyclePermissions
    ));

    index_files(&mut app);
    type_text(&mut app, "@");
    assert!(matches!(handle_key(&mut app, shift_tab), KeyAction::None));

    let mut app = test_app();
    ask(&mut app);
    assert!(matches!(handle_key(&mut app, shift_tab), KeyAction::None));

    let mut app = test_app();
    app.panel = ActivePanel::settings(ProfileSheet::new(app.profile()));
    assert!(matches!(handle_key(&mut app, shift_tab), KeyAction::None));
}

#[test]
fn ctrl_c_stops_a_turn_and_quits_only_from_an_idle_empty_input() {
    let mut app = test_app();
    assert!(matches!(handle_key(&mut app, ctrl('c')), KeyAction::None));
    assert!(matches!(handle_key(&mut app, ctrl('c')), KeyAction::Quit));

    // With text, the first press clears it; quitting takes two more.
    let mut app = test_app();
    type_text(&mut app, "draft");
    assert!(matches!(handle_key(&mut app, ctrl('c')), KeyAction::None));
    assert_eq!(app.composer.input_buf, "");
    assert!(matches!(handle_key(&mut app, ctrl('c')), KeyAction::None));
    assert!(matches!(handle_key(&mut app, ctrl('c')), KeyAction::Quit));

    let mut app = test_app();
    app.start_stream();
    assert!(matches!(handle_key(&mut app, ctrl('c')), KeyAction::Cancel));
}

/// §6.1: `ctrl+c` means the same with a sheet or a question open. It stops
/// the running turn (a sheet stays open, a question's card closes with the
/// turn), and never backs out of a sheet like `esc`.
#[test]
fn ctrl_c_stops_a_turn_from_a_sheet_and_from_a_question() {
    let mut app = test_app();
    app.panel = telemetry();
    app.start_stream();
    assert!(matches!(handle_key(&mut app, ctrl('c')), KeyAction::Cancel));
    assert!(matches!(app.panel.settings_tab(), Some(SettingsTab::Logs)));

    // Editing a field: the edit stays too.
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.panel.keymap(), crate::panels::sheet::field_keymap());
    assert!(matches!(handle_key(&mut app, ctrl('c')), KeyAction::Cancel));
    assert_eq!(app.panel.keymap(), crate::panels::sheet::field_keymap());

    let mut app = test_app();
    app.start_stream();
    ask(&mut app);
    assert!(matches!(handle_key(&mut app, ctrl('c')), KeyAction::Cancel));
    assert!(app.turn.approval_prompt.is_none());

    // A question over a sheet: the turn stops, the sheet stays.
    let mut app = test_app();
    app.panel = telemetry();
    app.start_stream();
    ask(&mut app);
    assert!(matches!(handle_key(&mut app, ctrl('c')), KeyAction::Cancel));
    assert!(app.turn.approval_prompt.is_none());
    assert!(matches!(app.panel.settings_tab(), Some(SettingsTab::Logs)));

    // While a reply is awaited, the press only stops that wait
    // (`dispatch_key_action`): the turn goes on, so its question stays.
    let mut app = test_app();
    app.start_stream();
    ask(&mut app);
    app.begin_agent_reply(crate::app::PendingAgentReplyKind::ContextReport);
    assert!(matches!(handle_key(&mut app, ctrl('c')), KeyAction::Cancel));
    assert!(app.turn.approval_prompt.is_some());

    // Idle with an empty input, a sheet open: two presses quit, as anywhere.
    let mut app = test_app();
    app.panel = telemetry();
    assert!(matches!(handle_key(&mut app, ctrl('c')), KeyAction::None));
    assert!(matches!(app.panel.settings_tab(), Some(SettingsTab::Logs)));
    assert!(matches!(handle_key(&mut app, ctrl('c')), KeyAction::Quit));
}
