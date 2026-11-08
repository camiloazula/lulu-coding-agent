//! The key grammar on the real handler (design spec §6): the esc ladder,
//! `esc esc`, `?`, `shift+tab`, `ctrl+c`, and hint rows that show exactly the
//! keys each context answers to.

use std::sync::Arc;

use crossterm::event::KeyModifiers;

use super::*;
use crate::keymap::test_keys::{press as key_event, universe};
use crate::keymap::Binding;
use crate::panels::{
    CapabilitiesSheet, ContextSheet, EffortSheet, KeysSheet, LogsSheet, ModelSheet,
    PermissionsSheet, ProfileSheet, SessionsSheet, SettingsTab, SkillsSheet, StatusSheet,
};
use agent::file_picker::FileEntry;

fn test_app() -> App {
    App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    )
}

fn press(app: &mut App, code: KeyCode) -> KeyAction {
    handle_key(app, KeyEvent::from(code))
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn type_text(app: &mut App, text: &str) {
    for ch in text.chars() {
        handle_key(app, KeyEvent::from(KeyCode::Char(ch)));
    }
}

/// The step block a `!cmd` run of `cmd` ends with.
fn shell_run(cmd: &str) -> crate::turn::TurnBlock {
    crate::turn::local_tool_block(
        crate::turn::step::LOCAL_RUN,
        serde_json::json!({ "value": cmd }),
        crate::turn::ToolStatus::Done,
        "out",
        Some(5),
    )
}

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

fn ask(app: &mut App) {
    app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
        7,
        "bash",
        serde_json::json!({"command": "cargo test"}),
    ));
}

/// `/resume delete 3fa2c1` asking first.
fn confirm(app: &mut App) {
    app.confirmation = Some(crate::app::Confirmation {
        question: "Delete session 3fa2c1".to_string(),
        detail: "Turns end early".to_string(),
        action: crate::app::question::Confirmed::DeleteSession("3fa2c1".to_string()),
    });
}

/// A file index the picker queries instead of the background scan.
fn index_files(app: &mut App) {
    let entry = |path: &str, is_dir| FileEntry {
        rel_path: path.to_string(),
        name: path.rsplit('/').next().unwrap_or(path).to_string(),
        is_dir,
        len: 0,
    };
    app.composer.picker.set_index(vec![
        entry("src", true),
        entry("src/main.rs", false),
        entry("README.md", false),
    ]);
    app.composer.file_index_rx = None;
}

fn row(app: &App) -> String {
    keymap(app)
        .hint_line(200)
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

/// Everything a key can change that a user would see.
fn snapshot(app: &App) -> String {
    format!(
        "{:?} | {:?} | {:?} {} {} {} {:?} {:?} {} | {:?} {:?} {} | {:?} | {:?} | {:?}",
        app.detail,
        app.panel,
        app.composer.input_buf,
        app.composer.cursor_pos,
        app.composer.palette_idx,
        app.composer.history_idx,
        app.composer.closed_for,
        app.composer
            .picker
            .rows()
            .iter()
            .map(|row| row.label.as_str())
            .collect::<Vec<_>>(),
        app.composer.picker.focus(),
        app.turn
            .approval_prompt
            .as_ref()
            .map(|prompt| (prompt.approval_id, prompt.focused())),
        app.confirmation,
        app.turn.is_streaming,
        app.settings.global_config,
        app.aside.card().cloned(),
        app.shell.asking().len(),
    )
}

/// Rung 2 is one level (§6.2): a sheet's sub-screen goes back to its list,
/// editing a field there cancels the edit first, and only then does `esc`
/// close the sheet. The typed text stays throughout.
#[test]
fn esc_leaves_a_sub_screen_one_level_at_a_time() {
    let mut page = integrations();
    page.focus("web-search-exa", &agent::Config::default());
    let mut app = with_panel(ActivePanel::settings(page), &[]);
    handle_key(&mut app, ctrl('e'));
    app.composer.input_buf = "draft".to_string();
    let title = |app: &App| match app.panel.sheet() {
        Some(sheet) => {
            let rows = sheet.rows();
            rows.first().map(|row| row.id.clone()).unwrap_or_default()
        }
        None => "closed".to_string(),
    };
    let key = "set:web-search-exa/api_key";
    assert_eq!(title(&app), key, "the provider's settings");
    // Edit its key.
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
    assert_eq!(title(&app), "mcp", "back to the list");
    assert!(matches!(
        app.panel.settings_tab(),
        Some(SettingsTab::Integrations)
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

/// A named state of the TUI, rebuilt from scratch for every key tried.
type Setup = (&'static str, fn() -> App);

fn with_panel(panel: ActivePanel, keys: &[KeyCode]) -> App {
    let mut app = test_app();
    app.panel = panel;
    for code in keys {
        press(&mut app, *code);
    }
    app
}

fn session(id: &str) -> agent::capabilities_core::SessionMeta {
    agent::capabilities_core::SessionMeta {
        id: id.to_string(),
        timestamp: "2026-09-28T10:00:00Z".to_string(),
        model: "openai:test".to_string(),
        cwd: "/tmp".to_string(),
        turns: 1,
        title: None,
        archived: false,
        pinned: None,
    }
}

fn two_commands() -> KeysSheet {
    let command = |name: &str| crate::slash::Cmd {
        name: name.to_string(),
        desc: format!("{name} description"),
        usage: String::new(),
        aliases: Vec::new(),
        shortcut: None,
        keywords: Vec::new(),
    };
    KeysSheet::new(&[command("status"), command("clear")])
}

/// The real capabilities: a slot to open, toggles and locked rows.
fn capabilities() -> CapabilitiesSheet {
    let registry = crate::registration::capability_registry(
        capability_memory::register(),
        capability_mcp::register(),
        capability_browser::register(),
    );
    CapabilitiesSheet::new(&agent::Config::default(), Arc::new(registry))
}

/// Settings › Integrations on the real registry: the web search providers
/// are there.
fn integrations() -> crate::panels::integrations::IntegrationsSheet {
    crate::panels::integrations::IntegrationsSheet::new(
        capability_mcp::register(),
        capability_browser::register(),
        Arc::new(crate::registration::capability_registry(
            capability_memory::register(),
            capability_mcp::register(),
            capability_browser::register(),
        )),
        &agent::Config::default(),
        &agent::Config::default(),
    )
}

/// `app` after `ctrl+d` on its open sheet.
fn after_ctrl_d(mut app: App) -> App {
    handle_key(&mut app, ctrl('d'));
    app
}

/// The model sheet with `openai:gpt-a` in use, after `keys`.
fn model_app(keys: &[KeyEvent]) -> App {
    let mut app = test_app();
    let mut cfg = agent::Config {
        model: Some("openai:gpt-a".parse().unwrap()),
        ..agent::Config::default()
    };
    crate::app::with_cloud_providers(&mut cfg);
    let cfg = Arc::new(cfg);
    app.settings.config = Arc::clone(&cfg);
    app.settings.global_config = cfg;
    app.panel = ActivePanel::settings(ModelSheet::with_loaded_models(
        &app.settings.config,
        &[
            (
                agent::ProviderName::openai(),
                vec!["gpt-a".to_string(), "gpt-b".to_string()],
            ),
            (
                agent::ProviderName::anthropic(),
                vec!["claude-a".to_string()],
            ),
        ],
    ));
    for key in keys {
        handle_key(&mut app, *key);
    }
    app
}

/// The MCP sheet after adding a stdio server (its form opens), then
/// `keys`, then the focus on `focus` when given.
fn mcp_app(keys: &[KeyCode], focus: Option<&str>) -> App {
    let mut app = integration_app(crate::panels::integrations::MCP, &[]);
    if let Some(sheet) = app.panel.sheet_mut() {
        sheet.set_focus("add-stdio");
    }
    press(&mut app, KeyCode::Enter);
    for code in keys {
        press(&mut app, *code);
    }
    if let (Some(sheet), Some(focus)) = (app.panel.sheet_mut(), focus) {
        sheet.set_focus(focus);
    }
    app
}

/// Settings › Integrations with integration `id` open (`/mcp`, `/browser`
/// and `enter`), then `keys`.
fn integration_app(id: &str, keys: &[KeyCode]) -> App {
    let mut app = test_app();
    crate::slash::info::open(&mut app, SettingsTab::Integrations, Some(id));
    press(&mut app, KeyCode::Enter);
    for code in keys {
        press(&mut app, *code);
    }
    app
}

/// Settings › Logs, on the telemetry rows (`/telemetry`).
fn telemetry() -> ActivePanel {
    let mut logs = LogsSheet::new(&agent::Config::default());
    crate::panels::sheet::SheetOwner::sheet_mut(&mut logs)
        .set_focus(agent::settings_fields::logs::TELEMETRY_ENABLED.id);
    ActivePanel::settings(logs)
}

/// Two steps, the last one long, and the detail view open on it (`ctrl+o`),
/// with `typed` in its search field when there is one.
fn detail_app(typed: Option<&str>) -> App {
    let mut app = test_app();
    app.push_transcript_cell(crate::app::detail::tests::run("first", 2));
    app.push_transcript_cell(crate::app::detail::tests::run("second", 60));
    type_text(&mut app, "draft");
    assert!(matches!(handle_key(&mut app, ctrl('o')), KeyAction::None));
    assert!(app.detail.is_some());
    if let Some(typed) = typed {
        type_text(&mut app, "/");
        type_text(&mut app, typed);
    }
    app
}

/// Every context the TUI has today, in the states that change its keys.
fn states() -> Vec<Setup> {
    vec![
        ("detail view", || detail_app(None)),
        ("detail view, searching", || detail_app(Some("line 1"))),
        ("input, empty", || {
            let mut app = test_app();
            app.composer.input_history.push("earlier".to_string());
            app
        }),
        ("input, empty, no history", test_app),
        // With a step to open, the input binds and shows `ctrl+o expand`.
        ("input, empty, a step", || {
            let mut app = test_app();
            app.composer.input_history.push("earlier".to_string());
            app.conversation
                .transcript
                .pending_blocks
                .push(crate::app::detail::tests::run("cargo test", 3));
            app
        }),
        ("input, text, running, a step", || {
            let mut app = test_app();
            app.conversation
                .transcript
                .pending_blocks
                .push(crate::app::detail::tests::run("cargo test", 3));
            type_text(&mut app, "draft");
            app.start_stream();
            app
        }),
        ("input, command list, a step", || {
            let mut app = test_app();
            app.conversation
                .transcript
                .pending_blocks
                .push(crate::app::detail::tests::run("cargo test", 3));
            type_text(&mut app, "/");
            app
        }),
        ("input, text", || {
            let mut app = test_app();
            app.composer.input_history.push("earlier".to_string());
            type_text(&mut app, "draft");
            app
        }),
        ("input, text, running", || {
            let mut app = test_app();
            type_text(&mut app, "draft");
            app.start_stream();
            app
        }),
        ("input, empty, running", || {
            let mut app = test_app();
            app.start_stream();
            app
        }),
        ("input, command list", || {
            let mut app = test_app();
            type_text(&mut app, "/");
            app
        }),
        ("input, command list, running", || {
            let mut app = test_app();
            type_text(&mut app, "/");
            app.start_stream();
            app
        }),
        ("file picker", || {
            let mut app = test_app();
            index_files(&mut app);
            type_text(&mut app, "@");
            app
        }),
        // With a step to open, the file picker answers `ctrl+o` too.
        ("file picker, a step", || {
            let mut app = test_app();
            app.conversation
                .transcript
                .pending_blocks
                .push(crate::app::detail::tests::run("cargo test", 3));
            index_files(&mut app);
            type_text(&mut app, "@");
            app
        }),
        // After a problem, `enter` on the empty idle input resumes or tries
        // again (§9.10).
        ("input, empty, resume", || {
            let mut app = test_app();
            app.turn.redo = Some(crate::keymap::Redo::Resume);
            app
        }),
        ("input, empty, try again", || {
            let mut app = test_app();
            app.turn.redo = Some(crate::keymap::Redo::TryAgain);
            app
        }),
        // The shell card (§9.18): `enter save` on the empty input and `esc
        // skip`, before the aside's keys and before `esc stop`.
        ("shell, asking", || {
            let mut app = test_app();
            app.shell_run_finished(shell_run("ls"));
            app
        }),
        ("shell, asking, running, an aside", || {
            let mut app = test_app();
            app.start_stream();
            app.open_aside("why?");
            app.shell_run_finished(shell_run("ls"));
            app
        }),
        // The aside card (§9.17): `esc dismiss` while it thinks, `enter
        // keep` on the empty input once it answered, and typed text sends.
        ("aside, thinking, running", || {
            let mut app = test_app();
            app.start_stream();
            app.open_aside("why?");
            app
        }),
        ("aside, answered", || {
            let mut app = test_app();
            let id = app.open_aside("why?");
            app.settle_aside(id, Ok("Because.".to_string()));
            app
        }),
        ("aside, answered, a step to resume", || {
            let mut app = test_app();
            app.turn.redo = Some(crate::keymap::Redo::Resume);
            let id = app.open_aside("why?");
            app.settle_aside(id, Ok("Because.".to_string()));
            app
        }),
        ("aside, answered, text", || {
            let mut app = test_app();
            let id = app.open_aside("why?");
            app.settle_aside(id, Ok("Because.".to_string()));
            type_text(&mut app, "draft");
            app
        }),
        ("aside, failed", || {
            let mut app = test_app();
            let id = app.open_aside("why?");
            app.settle_aside(id, Err("The model gave no answer.".to_string()));
            app
        }),
        ("aside, failed, text, running", || {
            let mut app = test_app();
            app.start_stream();
            let id = app.open_aside("why?");
            app.settle_aside(id, Err("The model gave no answer.".to_string()));
            type_text(&mut app, "draft");
            app
        }),
        ("question", || {
            let mut app = test_app();
            ask(&mut app);
            app
        }),
        ("question, running, command list", || {
            let mut app = test_app();
            type_text(&mut app, "/");
            ask(&mut app);
            app.start_stream();
            app
        }),
        ("question, no session rule", || {
            let mut app = test_app();
            app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
                7,
                "bash",
                serde_json::json!({"command": "cargo test && cargo build"}),
            ));
            app
        }),
        ("confirmation", || {
            let mut app = test_app();
            confirm(&mut app);
            app
        }),
        ("confirmation, running", || {
            let mut app = test_app();
            confirm(&mut app);
            app.start_stream();
            app
        }),
        ("sheet: permissions", || {
            with_panel(
                ActivePanel::settings(PermissionsSheet::new(capability_permission::Mode::Manual)),
                &[],
            )
        }),
        ("sheet: profile", || {
            let active = test_app().profile();
            with_panel(ActivePanel::settings(ProfileSheet::new(active)), &[])
        }),
        ("sheet: effort", || {
            let panel = EffortSheet::new(&["off", "low", "high"], "off");
            with_panel(ActivePanel::settings(panel), &[])
        }),
        ("sheet: sessions", || {
            let panel = SessionsSheet::new(vec![session("a"), session("b")]);
            with_panel(ActivePanel::Session(panel), &[])
        }),
        ("sheet: sessions, asking to delete", || {
            let panel = SessionsSheet::new(vec![session("a"), session("b")]);
            after_ctrl_d(with_panel(ActivePanel::Session(panel), &[]))
        }),
        ("sheet: no sessions", || {
            with_panel(ActivePanel::Session(SessionsSheet::new(Vec::new())), &[])
        }),
        ("sheet: skills", || {
            let panel = SkillsSheet::new(
                &agent::Config::default(),
                agent::config::DEFAULT_PROFILE,
                Arc::from(Vec::new()),
            );
            with_panel(ActivePanel::Skills(panel), &[])
        }),
        ("sheet: logs", || {
            with_panel(
                ActivePanel::settings(LogsSheet::new(&agent::Config::default())),
                &[],
            )
        }),
        ("sheet: logs, a level", || {
            with_panel(
                ActivePanel::settings(LogsSheet::new(&agent::Config::default())),
                &[KeyCode::Down],
            )
        }),
        ("sheet: permissions, filtered to one", || {
            with_panel(
                ActivePanel::settings(PermissionsSheet::new(capability_permission::Mode::Manual)),
                &[KeyCode::Char('b'), KeyCode::Char('y')],
            )
        }),
        ("sheet: permissions, filtered to none", || {
            with_panel(
                ActivePanel::settings(PermissionsSheet::new(capability_permission::Mode::Manual)),
                &[KeyCode::Char('z')],
            )
        }),
        ("sheet: context", || {
            let breakdown = agent::ContextBreakdown {
                window_tokens: 0,
                used_tokens: 0,
                segments: Vec::new(),
                plan: agent::capabilities_core::budget::WindowPlan::new(0),
                detail: agent::ContextDetail::default(),
            };
            let panel = ContextSheet::new("test".to_string(), &breakdown);
            with_panel(ActivePanel::Context(panel), &[])
        }),
        ("sheet: status", || {
            let report = agent::StatusReport {
                workspace: vec![agent::StatusRow::new("git", "main")],
                model: vec![agent::StatusRow::new("model", "test")],
                limits: Vec::new(),
                openai: Vec::new(),
                capabilities: Vec::new(),
                checks: Vec::new(),
                warnings: vec!["No key".to_string()],
            };
            with_panel(ActivePanel::Status(StatusSheet::new(report)), &[])
        }),
        ("sheet: status unavailable", || {
            let panel = StatusSheet::unavailable("The agent stopped.");
            with_panel(ActivePanel::Status(panel), &[])
        }),
        ("sheet: no capabilities", || {
            let panel = CapabilitiesSheet::new(&agent::Config::default(), Arc::default());
            with_panel(ActivePanel::settings(panel), &[])
        }),
        ("sheet: capabilities", || {
            with_panel(ActivePanel::settings(capabilities()), &[])
        }),
        ("sheet: capabilities, web search", || {
            let mut sheet = capabilities();
            crate::panels::sheet::SheetOwner::sheet_mut(&mut sheet).set_focus("slot:web-search");
            with_panel(ActivePanel::settings(sheet), &[])
        }),
        ("sheet: keys", || {
            with_panel(ActivePanel::Keys(two_commands()), &[])
        }),
        ("sheet: keys, a command", || {
            let keys = [KeyCode::Char('/'), KeyCode::Char('s'), KeyCode::Char('t')];
            with_panel(ActivePanel::Keys(two_commands()), &keys)
        }),
        ("sheet: integrations", || {
            with_panel(ActivePanel::settings(integrations()), &[])
        }),
        ("sheet: integrations, web search", || {
            let mut page = integrations();
            page.focus("web-search", &agent::Config::default());
            with_panel(ActivePanel::settings(page), &[])
        }),
        ("sheet: integrations, a provider's settings", || {
            let mut page = integrations();
            page.focus("web-search-tavily", &agent::Config::default());
            let mut app = with_panel(ActivePanel::settings(page), &[]);
            handle_key(&mut app, ctrl('e'));
            app
        }),
        ("sheet: browser", || {
            integration_app(crate::panels::integrations::BROWSER, &[KeyCode::Down])
        }),
        ("sheet: browser, editing", || {
            integration_app(
                crate::panels::integrations::BROWSER,
                &[KeyCode::Down, KeyCode::Enter, KeyCode::Char('9')],
            )
        }),
        ("sheet: telemetry", || {
            with_panel(telemetry(), &[KeyCode::Down, KeyCode::Down])
        }),
        ("sheet: mcp list", || mcp_app(&[KeyCode::Esc], None)),
        ("sheet: mcp list, a server", || {
            mcp_app(&[KeyCode::Esc], Some("server:stdio"))
        }),
        ("sheet: mcp server", || mcp_app(&[], None)),
        ("sheet: mcp server, trust", || mcp_app(&[], Some("trusted"))),
        ("sheet: mcp server, transport", || {
            mcp_app(&[], Some("http"))
        }),
        ("sheet: mcp server, delete", || mcp_app(&[], Some("delete"))),
        ("sheet: mcp server, deleting", || {
            let mut app = mcp_app(&[], Some("delete"));
            press(&mut app, KeyCode::Enter);
            app
        }),
        ("sheet: mcp server, editing", || {
            mcp_app(&[KeyCode::Enter, KeyCode::Char('x')], None)
        }),
        ("sheet: model", || model_app(&[])),
        ("sheet: model, settings link", || {
            model_app(&[key_event(Key::DOWN), key_event(Key::DOWN)])
        }),
        ("sheet: model, provider", || model_app(&[ctrl('e')])),
        ("sheet: model, provider strict tools", || {
            model_app(&[ctrl('e'), key_event(Key::DOWN), key_event(Key::DOWN)])
        }),
        // The base URL: with no API key, saving it starts no fetch.
        ("sheet: model, editing a field", || {
            let keys = [Key::DOWN, Key::ENTER, Key::char('k')].map(key_event);
            model_app(&[&[ctrl('e')][..], &keys].concat())
        }),
        ("sheet: model settings", || {
            let down = key_event(Key::DOWN);
            model_app(&[down, down, key_event(Key::ENTER)])
        }),
        ("palette", || palette_app("", &[])),
        ("palette, over typed text", || palette_app("draft", &[])),
        ("palette, a setting", || palette_app("", &['b', 'y', 'p'])),
        ("palette, a session", || palette_app("", &['3', 'f', 'a'])),
        ("palette, nothing matches", || palette_app("", &['#', '#'])),
    ]
}

/// The `ctrl+k` palette over `input`, with `typed` in its filter.
fn palette_app(input: &str, typed: &[char]) -> App {
    let mut app = test_app();
    type_text(&mut app, input);
    assert!(matches!(
        handle_key(&mut app, ctrl('k')),
        KeyAction::OpenPalette
    ));
    app.open_palette(&[session("3fa2c1")]);
    for ch in typed {
        handle_key(&mut app, KeyEvent::from(KeyCode::Char(*ch)));
    }
    app
}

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
/// that only hold it (`/browser`, `/capabilities`): `/e` + `tab` completes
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

/// Bindings whose every effect reaches outside the TUI (the logger swaps
/// the process's log layer): shown and resolved, never pressed here.
const NOT_PRESSED: &[(&str, Action)] = &[
    ("sheet: logs", Action::Toggle),
    ("sheet: logs, a level", Action::Choose),
];

/// The state `setup` builds, as the run loop has drawn it before any key:
/// the open sheet brought up to date with the session, so a key is judged
/// only by what it changes.
fn drawn(setup: fn() -> App) -> App {
    let mut app = setup();
    app.refresh_panel();
    app
}

/// Every key a hint row shows does something in that context, and every key
/// that does something is on the row, unless it types into a field or is an
/// app key (quit, stop, clear the screen), which the spec's rows leave out.
#[tokio::test]
async fn every_key_a_hint_row_shows_is_accepted_and_every_accepted_key_is_shown() {
    let events = universe();
    for (name, setup) in states() {
        let keymap = keymap(&setup());
        assert!(!keymap.bindings().is_empty(), "{name}: an empty hint row");

        // Shown → accepted: some key of every binding changes something.
        for binding in keymap.bindings().iter().chain(keymap.choices()) {
            if NOT_PRESSED.contains(&(name, binding.action)) {
                continue;
            }
            let acted = binding.keys.iter().any(|key| {
                let mut app = drawn(setup);
                let before = snapshot(&app);
                let action = handle_key(&mut app, key_event(*key));
                !matches!(action, KeyAction::None) || snapshot(&app) != before
            });
            assert!(
                acted,
                "{name}: `{} {}` is shown but does nothing",
                binding.label(),
                binding.action.words()
            );
        }

        // Accepted → shown: a key the keymap neither binds nor types does
        // nothing at all.
        let mut app = drawn(setup);
        let before = snapshot(&app);
        for event in &events {
            if keymap.resolve(*event).is_some() || keymap.is_typing(*event) {
                continue;
            }
            let action = handle_key(&mut app, *event);
            assert!(
                matches!(action, KeyAction::None),
                "{name}: {event:?} is not shown but acts: {action:?}"
            );
            assert_eq!(
                snapshot(&app),
                before,
                "{name}: {event:?} is not shown but changes the screen"
            );
        }
    }
}

/// An approval's choices (§9.11): each letter picks its choice, `↑↓` move
/// the focus (stopping at the ends) and `enter` picks the focused one; `a`
/// works only when a session rule is offered.
#[test]
fn an_approval_is_answered_by_letter_or_by_focus() {
    let answer = |keys: &[KeyCode]| {
        let mut app = test_app();
        ask(&mut app);
        let mut last = KeyAction::None;
        for key in keys {
            last = press(&mut app, *key);
        }
        match last {
            KeyAction::RespondApproval {
                approval_id: 7,
                answer,
            } => Some(answer),
            _ => None,
        }
    };
    use agent::ApprovalAnswer::{AllowForSession, AllowOnce, Deny};
    assert_eq!(answer(&[KeyCode::Char('y')]), Some(AllowOnce));
    assert_eq!(answer(&[KeyCode::Char('a')]), Some(AllowForSession));
    assert_eq!(answer(&[KeyCode::Char('n')]), Some(Deny));
    assert_eq!(
        answer(&[KeyCode::Char('A')]),
        Some(AllowForSession),
        "any case"
    );
    assert_eq!(
        answer(&[KeyCode::Enter]),
        Some(AllowOnce),
        "focus starts first"
    );
    assert_eq!(
        answer(&[KeyCode::Down, KeyCode::Enter]),
        Some(AllowForSession)
    );
    assert_eq!(
        answer(&[KeyCode::Down, KeyCode::Down, KeyCode::Down, KeyCode::Enter]),
        Some(Deny),
        "stops at the last"
    );
    assert_eq!(
        answer(&[KeyCode::Up, KeyCode::Down, KeyCode::Up, KeyCode::Enter]),
        Some(AllowOnce),
        "stops at the first"
    );
    assert_eq!(answer(&[KeyCode::Char('x')]), None, "no other letter");

    // No rule can cover a compound command: no `a`, and `n` is second.
    let mut app = test_app();
    app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
        7,
        "bash",
        serde_json::json!({"command": "cargo test && cargo build"}),
    ));
    assert!(matches!(
        press(&mut app, KeyCode::Char('a')),
        KeyAction::None
    ));
    assert!(app.turn.approval_prompt.is_some(), "still asking");
    press(&mut app, KeyCode::Down);
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        KeyAction::RespondApproval { answer: Deny, .. }
    ));
}

/// A confirmation: `enter` confirms, `esc` keeps; nothing else answers.
#[test]
fn a_confirmation_is_answered_by_enter_or_esc() {
    let mut app = test_app();
    confirm(&mut app);
    assert!(matches!(
        press(&mut app, KeyCode::Char('y')),
        KeyAction::None
    ));
    assert!(app.confirmation.is_some());
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        KeyAction::Confirm(crate::app::question::Confirmed::DeleteSession(id)) if id == "3fa2c1"
    ));
    assert!(app.confirmation.is_none());

    let mut app = test_app();
    confirm(&mut app);
    app.start_stream();
    assert_eq!(escape_step(&app), Escape::Keep, "keep before stop");
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::None));
    assert!(app.confirmation.is_none());
    assert_eq!(escape_step(&app), Escape::Stop);
}

/// The approval's hint row and the live line's stop hint come from the
/// keymap of the moment: `esc` is shown doing what the ladder will do.
#[test]
fn the_question_row_and_the_live_line_follow_the_ladder() {
    let mut app = test_app();
    ask(&mut app);
    assert_eq!(row(&app), "↑↓ move  ·  enter choose  ·  esc deny");
    app.panel = ActivePanel::settings(ProfileSheet::new(app.profile()));
    assert_eq!(
        row(&app),
        "↑↓ move  ·  enter choose  ·  esc close",
        "esc closes the sheet before it answers"
    );

    let mut app = test_app();
    confirm(&mut app);
    assert_eq!(row(&app), "enter delete  ·  esc keep");
    app.panel = ActivePanel::settings(ProfileSheet::new(app.profile()));
    assert_eq!(row(&app), "enter delete  ·  esc close");

    let mut app = test_app();
    app.start_stream();
    let stop = keymap(&app).binding(Action::Stop);
    assert_eq!(stop.map(Binding::label), Some("esc".to_string()));
    app.panel = ActivePanel::settings(ProfileSheet::new(app.profile()));
    assert_eq!(keymap(&app).binding(Action::Stop), None);
}

/// The aside card closes before the turn stops (§6.2 step 4): `esc` then
/// dismisses it, the turn goes on, and the live line stops offering `esc
/// stop` while `esc` would not stop it. The next `esc` stops the turn.
#[test]
fn esc_closes_the_aside_before_it_stops_the_turn() {
    let mut app = test_app();
    app.start_stream();
    app.open_aside("what is a hook?");

    assert_eq!(escape_step(&app), Escape::Aside);
    assert_eq!(keymap(&app).binding(Action::Stop), None);
    assert_eq!(
        keymap(&app).binding(Action::Dismiss).map(Binding::label),
        Some("esc".to_string())
    );
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::None));
    assert!(!app.aside.is_open());
    assert!(app.turn.is_streaming, "the turn goes on");

    assert_eq!(escape_step(&app), Escape::Stop);
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::Cancel));
}

/// In an idle session `esc` closes the card first; only the next press
/// starts clearing the input.
#[test]
fn esc_closes_an_aside_when_no_turn_runs() {
    let mut app = test_app();
    app.composer.input_buf = "draft".to_string();
    app.open_aside("what is a hook?");

    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::None));

    assert!(!app.aside.is_open());
    assert_eq!(app.composer.input_buf, "draft");
    assert!(app.composer.esc_armed_at.is_none(), "closing never arms");
    assert_eq!(escape_step(&app), Escape::Clear);
}

/// A question holds the keyboard, so it answers `esc` before the card does.
#[test]
fn a_question_answers_esc_before_the_aside() {
    let mut app = test_app();
    ask(&mut app);
    app.open_aside("what is a hook?");

    assert_eq!(escape_step(&app), Escape::Deny);
    assert!(matches!(
        press(&mut app, KeyCode::Esc),
        KeyAction::RespondApproval {
            answer: agent::ApprovalAnswer::Deny,
            ..
        }
    ));
    assert!(app.aside.is_open(), "the card stays");
    assert_eq!(escape_step(&app), Escape::Aside);
}

/// `enter` on an empty input keeps an answered aside: the card becomes a
/// notice and the answer in the transcript view, and closes. With text
/// typed, `enter` still sends the text; a card still waiting binds nothing.
#[test]
fn enter_keeps_an_answered_aside_only_on_an_empty_input() {
    let mut app = test_app();
    let id = app.open_aside("why?");
    assert_eq!(keymap(&app).binding(Action::KeepAnswer), None, "waiting");
    app.settle_aside(id, Ok("Because.".to_string()));
    assert_eq!(
        keymap(&app).binding(Action::KeepAnswer).map(Binding::label),
        Some("enter".to_string())
    );

    app.composer.input_buf = "draft".to_string();
    assert_eq!(keymap(&app).binding(Action::KeepAnswer), None);
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        KeyAction::Submit(text) if text == "draft"
    ));
    assert!(app.aside.is_open(), "the card stays while text is sent");

    assert!(matches!(press(&mut app, KeyCode::Enter), KeyAction::None));
    assert!(!app.aside.is_open(), "kept, and closed");
    assert!(app
        .conversation
        .transcript
        .pending_blocks
        .iter()
        .any(|block| matches!(block, crate::turn::TurnBlock::Text { text } if text == "Because.")));
}

/// An answered aside takes `enter` before a problem state does: the
/// answer on screen is kept, and the hint row says so, not `enter resume`.
#[test]
fn keeping_an_answer_comes_before_resuming_a_stopped_turn() {
    let mut app = test_app();
    app.turn.redo = Some(crate::keymap::Redo::Resume);
    assert_eq!(
        keymap(&app).binding(Action::Resume).map(Binding::label),
        Some("enter".to_string())
    );
    let id = app.open_aside("why?");
    app.settle_aside(id, Ok("Because.".to_string()));

    assert_eq!(keymap(&app).binding(Action::Resume), None);
    assert!(matches!(press(&mut app, KeyCode::Enter), KeyAction::None));
    assert!(!app.aside.is_open());
    assert_eq!(
        keymap(&app).binding(Action::Resume).map(Binding::label),
        Some("enter".to_string()),
        "resume is back once the card is gone"
    );
}

/// `ctrl+c` in the `@` file picker clears the input like anywhere else it
/// has text, which closes the picker; a running turn goes on.
#[test]
fn ctrl_c_in_the_file_picker_clears_the_input() {
    for running in [false, true] {
        let mut app = test_app();
        index_files(&mut app);
        if running {
            app.start_stream();
        }
        type_text(&mut app, "look at @");
        assert_eq!(keymap(&app).context(), Context::FilePicker);
        assert!(matches!(handle_key(&mut app, ctrl('c')), KeyAction::None));
        assert_eq!(app.composer.input_buf, "", "running: {running}");
        assert_eq!(keymap(&app).context(), Context::Input);
        assert_eq!(app.turn.is_streaming, running);
    }
}

/// A double press is two presses in a row: a paste, or a turn starting,
/// between them disarms the first; so does an `esc` that does something
/// else on the ladder.
#[test]
fn a_paste_or_a_turn_between_two_presses_disarms_them() {
    let mut app = test_app();
    type_text(&mut app, "draft");
    press(&mut app, KeyCode::Esc);
    assert!(app.composer.esc_armed_at.is_some());
    app.insert_str(" and more");
    assert!(app.composer.esc_armed_at.is_none());
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.composer.input_buf, "draft and more", "armed again only");

    app.start_stream();
    assert!(app.composer.esc_armed_at.is_none());
    // Stopping the turn is the ladder's step; it arms nothing.
    assert!(matches!(press(&mut app, KeyCode::Esc), KeyAction::Cancel));
    assert!(app.composer.esc_armed_at.is_none());

    let mut app = test_app();
    handle_key(&mut app, ctrl('c'));
    assert!(app.turn.ctrl_c_armed_at.is_some());
    app.insert_str("pasted");
    assert!(app.turn.ctrl_c_armed_at.is_none());
    handle_key(&mut app, ctrl('c'));
    assert!(
        !matches!(handle_key(&mut app, ctrl('c')), KeyAction::Quit),
        "the clear does not count toward quitting"
    );
}
