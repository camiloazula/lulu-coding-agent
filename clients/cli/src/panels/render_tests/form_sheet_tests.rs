//! The form sheets (roadmap PR 8, design spec §9.12) drawn into a buffer:
//! the model sheet with its provider tabs, an MCP server's form, and every
//! form on a 24-row terminal, scrolled, with the cursor on the edited field.

use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Position;
use ratatui::style::Modifier;

use super::*;
use crate::panels::sheet::{RowKind, SheetOwner};
use crate::panels::{ActivePanel, ModelSheet, PanelAction};

const WIDTH: u16 = 100;

/// The mockups' config: a local OpenAI-protocol server in use, and one MCP
/// server with a secret in its environment.
pub(super) fn model_cfg() -> Config {
    let mut cfg = Config {
        model: Some(
            "openai:nemotron-3.5-lightning"
                .parse()
                .expect("a model reference"),
        ),
        ..Config::default()
    };
    cfg.providers
        .entry(agent::Provider::OpenAi)
        .or_default()
        .base_url = Some("http://localhost:8000/v1".to_string());
    let servers = serde_json::json!({
        "github": {
            "transport": "stdio",
            "command": "npx -y @modelcontextprotocol/server-github",
            "env": { "GITHUB_TOKEN": "ghp-secret" },
            "startup_timeout_secs": 45,
        },
        "search": { "transport": "http", "url": "https://mcp.example/search" },
    });
    cfg.capabilities.insert(
        "mcp".to_string(),
        agent::config::schema::CapabilityEntry {
            enabled: true,
            configurations: [("servers".to_string(), servers)].into_iter().collect(),
        },
    );
    cfg
}

/// The model sheet on [`model_cfg`], its lists in.
pub(super) fn model_sheet() -> ModelSheet {
    ModelSheet::with_loaded_models(
        &model_cfg(),
        &[
            (
                agent::Provider::OpenAi,
                vec![
                    "nemotron-3.5-lightning".to_string(),
                    "qwen2.5-coder:14b".to_string(),
                    "gemma3:12b".to_string(),
                ],
            ),
            (
                agent::Provider::Anthropic,
                vec!["claude-sonnet-4-5".to_string()],
            ),
        ],
    )
}

/// The MCP sheet on [`model_cfg`], with the `github` server's form open.
pub(super) fn mcp_with_server() -> McpSheet {
    let cfg = Arc::new(model_cfg());
    let mut sheet = McpSheet::new(capability_mcp::register(), &cfg);
    sheet.sheet_mut().set_focus("server:github");
    press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Enter));
    sheet
}

fn press(owner: &mut impl SheetOwner, cfg: &Arc<Config>, key: KeyEvent) -> PanelAction {
    let writer = crate::config_writer::ConfigWriter::test_sink();
    let mut global = Arc::clone(cfg);
    SheetOwner::handle_key(owner, key, &mut Arc::clone(cfg), &mut global, &writer)
}

/// `owner`'s sheet drawn `WIDTH` wide at the height it asks for: the buffer,
/// the rows inside the box (trimmed at the end), and the cursor.
fn inner(owner: &impl SheetOwner) -> (Buffer, Vec<String>, Option<Position>) {
    let sheet = owner.sheet();
    let area = Rect::new(0, 0, WIDTH, sheet.height());
    let mut buffer = Buffer::empty(area);
    let cursor = {
        let mut frame = Frame::for_test(&mut buffer);
        sheet.render(&mut frame, area);
        frame.cursor_position()
    };
    let rows = rows(&buffer)
        .iter()
        .map(|row| inside(row).trim_end().to_string())
        .collect();
    (buffer, rows, cursor)
}

/// The row that contains `text`, and its `y` in the buffer (the box's top
/// border is row 0, as in the buffer: no row of a box is empty).
fn find_row(rows: &[String], text: &str) -> (u16, String) {
    let (at, row) = rows
        .iter()
        .enumerate()
        .find(|(_, row)| row.contains(text))
        .unwrap_or_else(|| panic!("no `{text}`: {rows:#?}"));
    (u16::try_from(at).unwrap(), row.clone())
}

/// The style of the first cell showing `text` on row `y`.
fn style_on(buffer: &Buffer, y: u16, text: &str) -> ratatui::style::Style {
    let row = row_at(buffer, y);
    let x = crate::ui_text::display_width(&row[..row.find(text).unwrap()]) as u16;
    style_at(buffer, x, y)
}

/// The model mockup: provider tabs with the active one underlined, the
/// filter, the models as a choose-one list with the one in use, the link to
/// its settings, the provider on the detail line, and the list's keys.
#[test]
fn the_model_sheet_has_provider_tabs_and_a_choose_one_list() {
    let theme = crate::theme::theme();
    let (buffer, rows, _) = inner(&model_sheet());
    let (_, title) = find_row(&rows, "Model");
    assert!(
        title.starts_with(" Model   saved to ~/.lulu/config.yaml"),
        "{rows:#?}"
    );
    assert!(title.ends_with("esc close"), "{rows:#?}");
    let (y, tabs) = find_row(&rows, "Anthropic");
    assert_eq!(tabs, " Anthropic   OpenAI");
    let active = style_on(&buffer, y, "OpenAI");
    assert_eq!(active.fg, Some(theme.accent));
    assert!(active
        .add_modifier
        .contains(Modifier::BOLD | Modifier::UNDERLINED));
    assert_eq!(style_on(&buffer, y, "Anthropic").fg, Some(theme.muted));
    assert_eq!(rows[y as usize + 1], " filter   type to narrow the list");
    let (_, chosen) = find_row(&rows, "nemotron-3.5-lightning  ");
    assert!(
        chosen.starts_with("  › ● nemotron-3.5-lightning  in use"),
        "{rows:#?}"
    );
    let (_, other) = find_row(&rows, "qwen2.5-coder:14b");
    assert_eq!(other, "    ○ qwen2.5-coder:14b");
    let (_, link) = find_row(&rows, "Model settings");
    assert!(link.starts_with("      Model settings"), "{rows:#?}");
    assert!(link.ends_with("nemotron-3.5-lightning ▸"), "{rows:#?}");
    let strict = if agent::providers::strict_tools_default(true) {
        "strict"
    } else {
        "native"
    };
    assert_eq!(
        rows[rows.len() - 3],
        format!(" Provider  base URL http://localhost:8000/v1 · no API key · {strict} tool calls")
    );
    assert_eq!(
        rows[rows.len() - 2],
        " ↑↓ move  ·  ←→ provider  ·  enter use  ·  ctrl+e edit provider  ·  esc close"
    );
}

/// A provider whose list failed says why, in `err`; `ctrl+e` opens its
/// details, a sub-screen with the key masked.
#[test]
fn a_failed_list_says_why_and_ctrl_e_opens_the_provider() {
    let theme = crate::theme::theme();
    let cfg = Arc::new(model_cfg());
    let mut sheet = model_sheet();
    sheet.fail(agent::Provider::OpenAi, "Model server unreachable.", &cfg);
    let (buffer, rows, _) = inner(&sheet);
    let (y, row) = find_row(&rows, "Model server unreachable.");
    assert_eq!(row, "    Model server unreachable.");
    assert_eq!(style_on(&buffer, y, "Model server").fg, Some(theme.err));
    assert!(!rows.iter().any(|row| row.contains("Model settings")));

    press(
        &mut sheet,
        &cfg,
        KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL),
    );
    let (_, rows, _) = inner(&sheet);
    let (_, title) = find_row(&rows, "OpenAI provider");
    assert!(title.ends_with("esc back"), "{rows:#?}");
    let (_, key) = find_row(&rows, "API key");
    assert!(key.starts_with("  › API key"), "{rows:#?}");
    assert!(key.ends_with("not set"), "{rows:#?}");
    let (_, url) = find_row(&rows, "Base URL");
    assert!(url.ends_with("http://localhost:8000/v1"), "{rows:#?}");
    find_row(&rows, "Strict tool calls");
    assert_eq!(rows[rows.len() - 2], " ↑↓ move  ·  enter edit  ·  esc back");

    // The key is typed masked, the cursor after the mask.
    press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Enter));
    for ch in "sk-1".chars() {
        press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Char(ch)));
    }
    let (buffer, rows, cursor) = inner(&sheet);
    let (y, key) = find_row(&rows, "API key");
    assert!(key.ends_with("API key            ••••"), "{rows:#?}");
    assert!(!rows.join("\n").contains("sk-1"));
    let x = u16::try_from(crate::ui_text::display_width(&key)).unwrap() + 1;
    assert_eq!(cursor, Some(Position::new(x, y)));
    assert_eq!(buffer[(x - 1, y)].symbol(), "•");
}

/// The form mockup: an MCP server's fields, a secret in the environment
/// shown as set, a timeout being edited (underlined, the cursor after it),
/// the delete in `err`, the field's help on the detail line and the field
/// editor's keys.
#[test]
fn an_mcp_servers_form_edits_a_field_in_place() {
    let theme = crate::theme::theme();
    let cfg = Arc::new(model_cfg());
    let mut sheet = mcp_with_server();
    let (_, rows, _) = inner(&sheet);
    let (_, title) = find_row(&rows, "MCP server github");
    assert!(
        title.starts_with(" MCP server github   saved to ~/.lulu/config.yaml"),
        "{rows:#?}"
    );
    assert!(title.ends_with("esc back"), "{rows:#?}");
    let (_, name) = find_row(&rows, "Name");
    assert!(name.ends_with(" github"), "{rows:#?}");
    let (_, stdio) = find_row(&rows, "stdio");
    assert!(stdio.contains("● stdio"), "{rows:#?}");
    let (_, command) = find_row(&rows, "Command");
    assert!(
        command.ends_with(" npx -y @modelcontextprotocol/server-github"),
        "{rows:#?}"
    );
    let (_, env) = find_row(&rows, "Env  ");
    assert!(env.ends_with(" GITHUB_TOKEN=••••••••"), "{rows:#?}");
    assert!(!rows.join("\n").contains("ghp-secret"));
    let (_, startup) = find_row(&rows, "Startup timeout");
    assert!(startup.ends_with(" 45 seconds"), "{rows:#?}");
    let (_, tool) = find_row(&rows, "Tool timeout");
    assert!(tool.ends_with(" 30 seconds  default"), "{rows:#?}");

    // Editing: the field holds the number only, the unit follows the cursor.
    sheet.sheet_mut().set_focus("startup");
    press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Enter));
    let (buffer, rows, cursor) = inner(&sheet);
    let (y, startup) = find_row(&rows, "Startup timeout");
    assert!(startup.starts_with("  ›   Startup timeout"), "{rows:#?}");
    assert!(startup.ends_with("timeout     45  seconds"), "{rows:#?}");
    let field = style_on(&buffer, y, "45");
    assert!(field.add_modifier.contains(Modifier::UNDERLINED));
    assert_eq!(style_on(&buffer, y, "seconds").fg, Some(theme.hint));
    let x = u16::try_from(crate::ui_text::display_width(&startup) - "  seconds".len()).unwrap() + 1;
    assert_eq!(cursor, Some(Position::new(x, y)));
    let (y, delete) = find_row(&rows, "Delete this server");
    assert_eq!(delete.trim(), "Delete this server");
    assert_eq!(
        style_on(&buffer, y, "Delete this server").fg,
        Some(theme.err)
    );
    assert_eq!(
        rows[rows.len() - 3],
        " Seconds to wait for the server to start. Leave it empty to use the default, 10."
    );
    assert_eq!(
        rows[rows.len() - 2],
        " enter save the field  ·  esc cancel the edit  ·  ctrl+u clear the field"
    );
}

/// `ctrl+d`-free delete: the form's delete asks on the detail line first,
/// and `esc` keeps the server.
#[test]
fn deleting_a_server_asks_first() {
    let cfg = Arc::new(model_cfg());
    let mut sheet = mcp_with_server();
    sheet.sheet_mut().set_focus("delete");
    let action = press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Enter));
    assert!(matches!(action, PanelAction::None), "{action:?}");
    let (_, rows, _) = inner(&sheet);
    assert_eq!(
        rows[rows.len() - 3],
        " ⊘ Delete MCP server github?  Delete this server"
    );
    assert_eq!(rows[rows.len() - 2], " enter delete  ·  esc keep");
    press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Esc));
    let (_, rows, _) = inner(&sheet);
    find_row(&rows, "MCP server github");
}

/// `enter` on the question deletes the server: it leaves the global config,
/// MCP reloads, and the sheet is back on the list, without it.
#[test]
fn confirming_the_question_deletes_the_server() {
    let writer = crate::config_writer::ConfigWriter::test_sink();
    let mut cfg = Arc::new(model_cfg());
    let mut global = Arc::clone(&cfg);
    let mut sheet = mcp_with_server();
    sheet.sheet_mut().set_focus("delete");
    let enter = KeyEvent::from(KeyCode::Enter);
    SheetOwner::handle_key(&mut sheet, enter, &mut cfg, &mut global, &writer);
    let action = SheetOwner::handle_key(&mut sheet, enter, &mut cfg, &mut global, &writer);
    assert!(
        matches!(&action, PanelAction::McpReloadWithMessage(text)
            if text == "Deleted MCP server `github`."),
        "{action:?}"
    );
    let servers = global
        .capabilities
        .get("mcp")
        .and_then(|entry| entry.configurations.get("servers"))
        .and_then(serde_json::Value::as_object)
        .expect("the servers");
    assert!(!servers.contains_key("github"), "{servers:?}");
    assert!(servers.contains_key("search"), "{servers:?}");
    let ids: Vec<&str> = sheet
        .sheet()
        .rows()
        .iter()
        .map(|row| row.id.as_str())
        .collect();
    assert!(!ids.contains(&"server:github"), "{ids:?}");
    assert!(ids.contains(&"server:search"), "{ids:?}");
    let (_, rows, _) = inner(&sheet);
    let (_, title) = find_row(&rows, "MCP servers");
    assert!(title.ends_with("esc close"), "{rows:#?}");
    assert!(!rows.iter().any(|row| row.contains("github")), "{rows:#?}");
}

/// The model sheet on [`model_cfg`] in an app, its lists still loading.
fn loading_app() -> crate::app::App {
    let cfg = Arc::new(model_cfg());
    let mut app = live_app();
    app.settings.config = Arc::clone(&cfg);
    app.settings.global_config = Arc::clone(&cfg);
    app.panel = ActivePanel::Model(ModelSheet::loading(&cfg));
    app
}

/// The `OpenAI` list comes in on `app`'s open model sheet, as a fetch lands it.
fn models_arrive(app: &crate::app::App) {
    let ActivePanel::Model(sheet) = &app.panel else {
        panic!("the model sheet");
    };
    sheet.arrive(
        agent::Provider::OpenAi,
        &["nemotron-3.5-lightning", "qwen2.5-coder:14b"],
    );
}

/// A model list that comes in after `/model` opens: the next frame draws
/// it, the viewport grows for it, and a key acts on it, each on its own
/// (no other one has read the rows first).
#[test]
fn a_model_list_that_comes_in_later_is_drawn_sized_and_chosen() {
    // Drawn: the frame reads the rows it draws.
    let mut app = loading_app();
    let before = app.panel.height();
    let screen = draw_sized(WIDTH, 40, |frame, _| crate::tui::render(&mut app, frame));
    assert!(
        screen.iter().any(|row| row.contains("loading models…")),
        "{screen:#?}"
    );
    models_arrive(&app);
    let screen = draw_sized(WIDTH, 40, |frame, _| crate::tui::render(&mut app, frame));
    for text in ["qwen2.5-coder:14b", "Model settings"] {
        assert!(
            screen.iter().any(|row| row.contains(text)),
            "{text}: {screen:#?}"
        );
    }
    assert!(!screen.iter().any(|row| row.contains("loading models…")));
    assert!(app.panel.height() > before, "the sheet grew");

    // Sized: the viewport the run loop sizes grows before any frame.
    let mut app = loading_app();
    let loading = live_area_height(&mut app, WIDTH);
    models_arrive(&app);
    let loaded = live_area_height(&mut app, WIDTH);
    assert_eq!(
        loaded - loading,
        app.panel.height() - before,
        "grew by the rows"
    );
    assert!(loaded > loading);

    // Chosen: with no frame since, `↓` and `enter` reach the list that came
    // in and use its second model.
    let mut app = loading_app();
    models_arrive(&app);
    crate::events::keys::handle_key(&mut app, KeyEvent::from(KeyCode::Down));
    let action = crate::events::keys::handle_key(&mut app, KeyEvent::from(KeyCode::Enter));
    assert!(
        matches!(&action, crate::events::keys::KeyAction::Panel(PanelAction::SwapModel(model))
            if model.to_string() == "openai:qwen2.5-coder:14b"),
        "{action:?}"
    );
}

/// The model in use changes under an open sheet (another tab, `/model`
/// typed elsewhere): the next frame and the next key follow it. Here it
/// moves to Anthropic, so the `OpenAI` tab loses its `Model settings` link,
/// and `enter` on the focused link uses the model it falls back to.
#[test]
fn the_model_sheet_follows_the_model_in_use_between_frames() {
    let mut app = loading_app();
    app.panel = ActivePanel::Model(model_sheet());
    if let Some(sheet) = app.panel.sheet_mut() {
        sheet.set_focus("settings");
    }
    let screen = draw_sized(WIDTH, 40, |frame, _| crate::tui::render(&mut app, frame));
    assert!(screen.iter().any(|row| row.contains("Model settings")));
    let mut moved = model_cfg();
    moved.model = Some("anthropic:claude-sonnet-4-5".parse().expect("a model"));
    let moved = Arc::new(moved);
    app.settings.config = Arc::clone(&moved);
    app.settings.global_config = moved;

    // The key, with no frame since: the link is gone, so `enter` uses the
    // first model instead of opening the settings of a model on another tab.
    let action = crate::events::keys::handle_key(&mut app, KeyEvent::from(KeyCode::Enter));
    assert!(
        matches!(&action, crate::events::keys::KeyAction::Panel(PanelAction::SwapModel(model))
            if model.to_string() == "openai:nemotron-3.5-lightning"),
        "{action:?}"
    );
    let screen = draw_sized(WIDTH, 40, |frame, _| crate::tui::render(&mut app, frame));
    assert!(
        !screen.iter().any(|row| row.contains("Model settings")),
        "{screen:#?}"
    );
    assert!(
        !screen.iter().any(|row| row.contains("in use")),
        "{screen:#?}"
    );
}

/// An app on a 24-row terminal whose live area is already crowded: a turn
/// running, a queued message and an eight-line draft, so an open form has
/// only a row or two of its list on screen and must scroll.
fn crowded_app(cfg: Config, panel: ActivePanel) -> crate::app::App {
    let mut app = live_app();
    let cfg = Arc::new(cfg);
    app.settings.config = Arc::clone(&cfg);
    app.settings.global_config = cfg;
    app.panel = panel;
    app.start_stream();
    app.turn
        .pending_user_msgs
        .push_back(crate::app::PendingMsg {
            text: "and the docs".to_string(),
            images: Vec::new(),
        });
    set_input(&mut app, "1\n2\n3\n4\n5\n6\n7\n8");
    app
}

/// `app` drawn on an 80×24 terminal: its rows and where the cursor is.
fn draw_terminal(app: &mut crate::app::App) -> (Vec<String>, Option<Position>) {
    let area = Rect::new(0, 0, 80, 24);
    let mut buffer = Buffer::empty(area);
    let cursor = {
        let mut frame = Frame::for_test(&mut buffer);
        crate::tui::render(app, &mut frame);
        frame.cursor_position()
    };
    let rows = (0..area.height).map(|y| row_at(&buffer, y)).collect();
    (rows, cursor)
}

/// Every form scrolls on a 24-row terminal: whichever row has the focus is
/// on screen, the list scrolls to show it, and a value being edited holds
/// the cursor at the end of its text, at every scroll offset. The status
/// line stays the last row throughout.
#[test]
fn every_form_scrolls_on_a_24_row_terminal_with_the_cursor_in_its_field() {
    type Open = fn() -> (Config, ActivePanel, Vec<KeyEvent>);
    let forms: [(&str, Open); 7] = [
        ("telemetry", || {
            let cfg = model_cfg();
            let panel = ActivePanel::Telemetry(TelemetrySheet::new(&cfg));
            (cfg, panel, Vec::new())
        }),
        ("browser", || {
            let cfg = model_cfg();
            let panel =
                ActivePanel::Browser(BrowserSheet::new(capability_browser::register(), &cfg));
            (cfg, panel, Vec::new())
        }),
        ("mcp stdio server", || {
            let cfg = model_cfg();
            let mut sheet = McpSheet::new(capability_mcp::register(), &cfg);
            sheet.sheet_mut().set_focus("server:github");
            (
                cfg,
                ActivePanel::Mcp(sheet),
                vec![KeyEvent::from(KeyCode::Enter)],
            )
        }),
        ("mcp http server", || {
            let cfg = model_cfg();
            let mut sheet = McpSheet::new(capability_mcp::register(), &cfg);
            sheet.sheet_mut().set_focus("server:search");
            (
                cfg,
                ActivePanel::Mcp(sheet),
                vec![KeyEvent::from(KeyCode::Enter)],
            )
        }),
        ("model provider", || {
            let cfg = model_cfg();
            let ctrl_e = KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL);
            (cfg, ActivePanel::Model(model_sheet()), vec![ctrl_e])
        }),
        ("model settings", || {
            let cfg = model_cfg();
            let mut sheet = model_sheet();
            sheet.sheet_mut().set_focus("settings");
            let enter = KeyEvent::from(KeyCode::Enter);
            (cfg, ActivePanel::Model(sheet), vec![enter])
        }),
        ("web search settings", || {
            let cfg = model_cfg();
            let registry = Arc::new(crate::registration::capability_registry(
                capability_memory::register(),
                capability_mcp::register(),
                capability_browser::register(),
            ));
            let sheet = CapabilitiesSheet::opened_on(&cfg, registry, "web-search-exa");
            (cfg, ActivePanel::Capabilities(sheet), Vec::new())
        }),
    ];
    for (name, open) in forms {
        let (cfg, panel, keys) = open();
        let mut app = crowded_app(cfg, panel);
        for key in keys {
            crate::events::keys::handle_key(&mut app, key);
        }
        let rows: Vec<crate::panels::sheet::Row> = app
            .panel
            .sheet()
            .map(|sheet| sheet.rows().to_vec())
            .unwrap_or_default();
        assert!(rows.len() > 1, "{name}: a form");
        let mut hidden = false;
        for row in rows.iter().filter(|row| row.kind != RowKind::Locked) {
            if let Some(sheet) = app.panel.sheet_mut() {
                sheet.set_focus(&row.id);
            }
            let (screen, _) = draw_terminal(&mut app);
            let status = screen.last().cloned().unwrap_or_default();
            assert!(status.starts_with("  ● default"), "{name}: {screen:#?}");
            let focused = screen
                .iter()
                .find(|line| line.contains(" › "))
                .unwrap_or_else(|| panic!("{name}: {} not shown: {screen:#?}", row.id));
            assert!(focused.contains(&row.label), "{name}: {screen:#?}");
            hidden |= rows
                .iter()
                .any(|other| !screen.iter().any(|line| line.contains(&other.label)));
            if !matches!(row.kind, RowKind::Value { .. }) {
                continue;
            }
            // Edit the value: clear it, type `7`, and find the cursor on
            // the field, just after the `7` (or its mask).
            crate::events::keys::handle_key(&mut app, KeyEvent::from(KeyCode::Enter));
            crate::events::keys::handle_key(
                &mut app,
                KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
            );
            crate::events::keys::handle_key(&mut app, KeyEvent::from(KeyCode::Char('7')));
            let (screen, cursor) = draw_terminal(&mut app);
            let cursor = cursor.unwrap_or_else(|| panic!("{name}: no cursor on {}", row.id));
            let line = &screen[usize::from(cursor.y)];
            assert!(
                line.contains(&row.label),
                "{name}: the cursor is on `{line}`, not on {}",
                row.id
            );
            let before: String = line
                .chars()
                .nth(usize::from(cursor.x) - 1)
                .into_iter()
                .collect();
            let typed = if row.secret { "•" } else { "7" };
            assert_eq!(before, typed, "{name}: {} at {cursor:?}: `{line}`", row.id);
            crate::events::keys::handle_key(&mut app, KeyEvent::from(KeyCode::Esc));
        }
        assert!(
            hidden,
            "{name}: the form never had to scroll: too roomy a test"
        );
    }
}
