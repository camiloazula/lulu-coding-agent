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
    press_key(app, KeyEvent::from(code))
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn type_text(app: &mut App, text: &str) {
    for ch in text.chars() {
        press_key(app, KeyEvent::from(KeyCode::Char(ch)));
    }
}

/// The step block a `!cmd` run of `command` ends with.
fn shell_run(command: &str) -> crate::turn::TurnBlock {
    crate::turn::local_tool_block(
        crate::turn::step::LOCAL_RUN,
        serde_json::json!({ "value": command }),
        crate::turn::ToolStatus::Done,
        "out",
        Some(5),
    )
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
        "{:?} | {:?} | {:?} {} {} {:?} {:?} {:?} {} | {:?} {:?} {} | {:?} | {:?} | {:?}",
        app.detail,
        app.panel,
        app.composer.input_buf,
        app.composer.cursor_pos,
        app.composer.palette_idx,
        app.composer.history.browsing(),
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
        description: format!("{name} description"),
        usage: String::new(),
        aliases: Vec::new(),
        shortcut: None,
        keywords: Vec::new(),
    };
    KeysSheet::new(&[command("status"), command("clear")])
}

/// Settings › Integrations on the real registry: with no search plugin
/// installed, the web search section says so.
fn integrations() -> crate::panels::integrations::IntegrationsSheet {
    crate::panels::integrations::IntegrationsSheet::new(
        capability_mcp::McpCapability::shared(),
        Arc::new(crate::registration::capability_registry(
            capability_memory::register(),
            capability_mcp::register(),
        )),
        Arc::from([]),
        &agent::Config::default(),
        &agent::Config::default(),
    )
}

/// The real capabilities: links to settings, toggles and locked rows.
fn capabilities() -> CapabilitiesSheet {
    let registry = crate::registration::capability_registry(
        capability_memory::register(),
        capability_mcp::register(),
    );
    CapabilitiesSheet::new(&agent::Config::default(), Arc::new(registry))
}

/// `app` after `ctrl+d` on its open sheet.
fn after_ctrl_d(mut app: App) -> App {
    press_key(&mut app, ctrl('d'));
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
        press_key(&mut app, *key);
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

/// Settings › Integrations with integration `id` open (`/mcp` and
/// `enter`), then `keys`.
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
    app.push_transcript_cell(crate::app::detail_view::tests::run("first", 2));
    app.push_transcript_cell(crate::app::detail_view::tests::run("second", 60));
    type_text(&mut app, "draft");
    assert!(matches!(press_key(&mut app, ctrl('o')), KeyAction::None));
    assert!(app.detail.is_some());
    if let Some(typed) = typed {
        type_text(&mut app, "/");
        type_text(&mut app, typed);
    }
    app
}

// Every context the TUI has today, in the states that change its keys,
// family by family.

/// The detail view, and searching it.
fn detail_states() -> Vec<Setup> {
    vec![
        ("detail view", || detail_app(None)),
        ("detail view, searching", || detail_app(Some("line 1"))),
    ]
}

/// The input, empty or with text, with a step to open, while a turn runs,
/// with the command list or the file picker open, and after a problem.
fn input_states() -> Vec<Setup> {
    vec![
        ("input, empty", || {
            let mut app = test_app();
            app.composer.history.record("earlier");
            app
        }),
        ("input, empty, no history", test_app),
        // With a step to open, the input binds and shows `ctrl+o expand`.
        ("input, empty, a step", || {
            let mut app = test_app();
            app.composer.history.record("earlier");
            app.conversation
                .transcript
                .pending_blocks
                .push(crate::app::detail_view::tests::run("cargo test", 3));
            app
        }),
        ("input, text, running, a step", || {
            let mut app = test_app();
            app.conversation
                .transcript
                .pending_blocks
                .push(crate::app::detail_view::tests::run("cargo test", 3));
            type_text(&mut app, "draft");
            app.start_stream();
            app
        }),
        ("input, command list, a step", || {
            let mut app = test_app();
            app.conversation
                .transcript
                .pending_blocks
                .push(crate::app::detail_view::tests::run("cargo test", 3));
            type_text(&mut app, "/");
            app
        }),
        ("input, text", || {
            let mut app = test_app();
            app.composer.history.record("earlier");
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
                .push(crate::app::detail_view::tests::run("cargo test", 3));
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
    ]
}

/// The cards above the input: a `!cmd` run asking, an aside, a question and
/// a confirmation.
fn card_states() -> Vec<Setup> {
    vec![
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
            app.settle_aside(id, Err(agent::aside::AsideError::NoAnswer));
            app
        }),
        ("aside, failed, text, running", || {
            let mut app = test_app();
            app.start_stream();
            let id = app.open_aside("why?");
            app.settle_aside(id, Err(agent::aside::AsideError::NoAnswer));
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
    ]
}

/// The sheets that list, show or choose: settings pages, sessions, skills,
/// context, status, keys and integrations.
fn sheet_states() -> Vec<Setup> {
    vec![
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
        ("sheet: capabilities, one with settings", || {
            let mut sheet = capabilities();
            crate::panels::sheet::SheetOwner::sheet_mut(&mut sheet).set_focus("cap:io-local");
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
        ("sheet: telemetry", || {
            with_panel(telemetry(), &[KeyCode::Down, KeyCode::Down])
        }),
    ]
}

/// The sheets with a form: an MCP server and the model.
fn form_sheet_states() -> Vec<Setup> {
    vec![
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
    ]
}

/// The `ctrl+k` palette, over typed text and filtered.
fn palette_states() -> Vec<Setup> {
    vec![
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
        press_key(&mut app, ctrl('k')),
        KeyAction::OpenPalette
    ));
    app.open_palette(&[session("3fa2c1")]);
    for ch in typed {
        press_key(&mut app, KeyEvent::from(KeyCode::Char(*ch)));
    }
    app
}

mod esc;
mod hint_rows;
mod input;
mod palette;
