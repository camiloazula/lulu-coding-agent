//! Key tests of the command palette: a setting, a command, and what a typed letter or name runs.

use super::*;

/// `ctrl+k` opens the palette from the input and the file picker; `enter`
/// on a setting opens its tab with it focused, `tab` completes a command
/// into the empty input, and `esc` closes the palette, leaving the text.
#[test]
fn the_palette_opens_a_setting_completes_a_command_and_closes() {
    let mut app = test_app();
    index_files(&mut app);
    type_text(&mut app, "@");
    assert_eq!(keymap(&app).context(), Context::FilePicker);
    assert!(matches!(
        handle_key(&mut app, ctrl('k')),
        KeyAction::OpenPalette
    ));

    let mut app = palette_app("", &['b', 'y', 'p']);
    let focused = app.panel.sheet().and_then(|sheet| sheet.focused()).cloned();
    assert_eq!(
        focused.map(|row| row.label),
        Some("Permissions › Bypass".to_string())
    );
    assert!(matches!(press(&mut app, KeyCode::Enter), KeyAction::None));
    assert_eq!(app.panel.settings_tab(), Some(SettingsTab::Permissions));
    assert_eq!(app.settings_tab, SettingsTab::Permissions);
    let focused = app.panel.sheet().and_then(|sheet| sheet.focused()).cloned();
    assert_eq!(focused.map(|row| row.id), Some("bypass".to_string()));

    let mut app = palette_app("", &['c', 'o', 'm', 'p']);
    assert!(matches!(press(&mut app, KeyCode::Tab), KeyAction::None));
    assert!(!app.panel.is_open());
    assert_eq!(app.composer.input_buf, "/compact ");
    assert_eq!(app.composer.cursor_pos, 9);

    let mut app = palette_app("draft", &['c']);
    assert!(matches!(press(&mut app, KeyCode::Tab), KeyAction::None));
    assert!(app.panel.is_open(), "tab never replaces typed text");
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::None));
    assert!(!app.panel.is_open());
    assert_eq!(app.composer.input_buf, "draft");

    let mut app = palette_app("", &['c', 'o', 'm', 'p']);
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        KeyAction::Submit(command) if command == "/compact"
    ));
    assert!(!app.panel.is_open());
}

/// Opened over `/mo`, the palette closes the command list under it until
/// the text changes.
#[test]
fn the_palette_closes_the_command_list_under_it() {
    let mut app = test_app();
    type_text(&mut app, "/mo");
    assert!(!cmd_matches(&app).is_empty());
    app.open_palette(&[]);
    assert!(cmd_matches(&app).is_empty());
    press(&mut app, KeyCode::Esc);
    assert!(!app.panel.is_open());
    assert!(
        cmd_matches(&app).is_empty(),
        "still closed at the same text"
    );
    type_text(&mut app, "d");
    assert_eq!(cmd_matches(&app)[0].name, "mode");
}

/// A command whose name starts with the typed letter leads, over those
/// that only hold it (`/profile`, `/capabilities`): `/e` + `tab` completes
/// `/effort`, `/s` + `enter` runs `/sandbox` (the first of the `s` commands,
/// as the list is alphabetical), and `w` in `ctrl+k` runs `/websearch`.
#[test]
fn one_typed_letter_leads_with_the_command_it_starts() {
    let mut app = test_app();
    type_text(&mut app, "/e");
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.composer.input_buf, "/effort ");

    let mut app = test_app();
    type_text(&mut app, "/s");
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        KeyAction::Submit(command) if command == "/sandbox"
    ));

    let mut app = palette_app("", &['w']);
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        KeyAction::Submit(command) if command == "/websearch"
    ));
}

/// A typed name runs itself (§9.13): with a skill `pr`, `/pr` + `enter`
/// submits `/pr`, though `/profile` leads the list; `↑` moves from it to
/// the command above, and typing brings the focus back to it.
#[test]
fn a_typed_name_runs_itself_over_a_command_listed_first() {
    let mut app = test_app();
    app.settings
        .slash_commands
        .push(agent::SlashCommandSpec::new("pr", "Open a pull request"));
    type_text(&mut app, "/pr");
    assert_eq!(cmd_matches(&app)[0].name, "profile");
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        KeyAction::Submit(command) if command == "/pr"
    ));

    type_text(&mut app, "/p");
    press(&mut app, KeyCode::Down);
    type_text(&mut app, "r");
    press(&mut app, KeyCode::Up);
    let above = match press(&mut app, KeyCode::Enter) {
        KeyAction::Submit(command) => command,
        other => panic!("{other:?}"),
    };
    assert_ne!(above, "/pr");
    assert!(crate::slash::is_builtin_verb(&above), "{above}");

    type_text(&mut app, "/pr");
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.composer.input_buf, "/pr ");
}
