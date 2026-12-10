//! The form sheets (roadmap PR 8, design spec §9.12) drawn into a buffer:
//! the model tab with its providers as groups, an MCP server's form, and every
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
    crate::app::with_cloud_providers(&mut cfg);
    // The mockups show the mode that asks.
    capability_permission::PermissionConfigExt::set_permission_mode(&mut cfg, "manual");
    cfg.providers
        .entry(agent::ProviderName::openai())
        .or_default()
        .base_url = Some("http://localhost:8000/v1".to_string());
    cfg.providers
        .entry(agent::ProviderName::openai())
        .or_default()
        .effort_levels = Some(crate::app::test_effort_levels());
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
                agent::ProviderName::openai(),
                vec![
                    "nemotron-3.5-lightning".to_string(),
                    "qwen2.5-coder:14b".to_string(),
                    "gemma3:12b".to_string(),
                ],
            ),
            (
                agent::ProviderName::anthropic(),
                vec!["claude-sonnet-4-5".to_string()],
            ),
        ],
    )
}

/// Settings › Integrations on [`model_cfg`], the row `id` focused.
pub(super) fn integrations(cfg: &Config, id: &str) -> ActivePanel {
    let registry = Arc::new(crate::registration::capability_registry(
        capability_memory::register(),
        capability_mcp::register(),
    ));
    let mut page = crate::panels::integrations::IntegrationsSheet::new(
        capability_mcp::register(),
        registry,
        Arc::from([]),
        cfg,
        cfg,
    );
    page.focus(id, cfg);
    ActivePanel::settings(page)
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
    let writer = agent::config_writer::ConfigWriter::test_sink();
    let mut global = Arc::clone(cfg);
    SheetOwner::handle_key(owner, key, &mut Arc::clone(cfg), &mut global, &writer)
}

/// `owner`'s sheet drawn `WIDTH` wide at the height it asks for: the buffer,
/// the rows inside the box (trimmed at the end), and the cursor.
fn inner(owner: &impl SheetOwner) -> (Buffer, Vec<String>, Option<Position>) {
    inner_at(owner, WIDTH)
}

/// [`inner`] `width` wide.
fn inner_at(owner: &impl SheetOwner, width: u16) -> (Buffer, Vec<String>, Option<Position>) {
    let sheet = owner.sheet();
    let area = Rect::new(0, 0, width, sheet.height());
    let mut buffer = Buffer::empty(area);
    let cursor = {
        let mut frame = Frame::for_test(&mut buffer);
        sheet.render(&mut frame, area, true);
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

/// `page` on the settings sheet (§10), as a command opens it.
pub(super) fn on_settings(page: impl Into<crate::panels::Page>) -> crate::panels::SettingsSheet {
    crate::panels::SettingsSheet::with_page(crate::panels::SettingsContext::for_test(), page.into())
}

/// The Providers tab asks `⊘ Delete Groq?` on its detail line, the name once
/// (the question already names the row), and with no provider the list is
/// just the action, focused, saying why on the detail line.
#[test]
fn the_providers_tab_asks_before_deleting_and_says_when_it_is_empty() {
    let cfg = Arc::new(model_cfg());
    let mut page = crate::panels::ProvidersSheet::new(&cfg);
    page.sheet_mut().set_focus("provider:openai");
    let mut settings = on_settings(page);
    press(
        &mut settings,
        &cfg,
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
    );
    let (_, rows, _) = inner(&settings);
    let (_, ask) = find_row(&rows, "Delete openai?");
    // The name is not repeated; what stays true is said instead.
    assert_eq!(
        ask.trim_end(),
        " ⊘ Delete openai?  Still resolves: cloud default, no saved key.",
    );
    assert!(rows
        .iter()
        .any(|row| row.contains("enter delete  ·  esc keep")));

    let empty = Arc::new(Config::default());
    let settings = on_settings(crate::panels::ProvidersSheet::new(&empty));
    let (_, rows, _) = inner(&settings);
    let (_, action) = find_row(&rows, "Add provider");
    assert!(action.contains('›'), "the action has the cursor: {rows:#?}");
    assert!(
        rows.iter()
            .any(|row| row.contains("No providers yet. Add one to get started.")),
        "{rows:#?}"
    );
    assert!(
        !rows.iter().any(|row| row.contains("ctrl+d")),
        "nothing to delete: {rows:#?}"
    );
}

/// The delete question says what deleting does not undo, in full at 80
/// columns, from the list and from a provider's form: `anthropic` and `openai`
/// still resolve with no section; a provider the user's config and this
/// project's both declare is back next start; a plain provider says nothing
/// but its name. A provider only the project declares is not asked about.
#[test]
fn the_delete_question_says_what_stays() {
    let mut cfg = model_cfg();
    let section = |in_project_config| agent::ProviderConfig {
        protocol: Some(agent::BackendProtocol::OpenAi),
        base_url: Some("http://localhost:8001/v1".to_string()),
        in_project_config,
        ..Default::default()
    };
    for (name, in_project) in [("Local Ollama", true), ("Mine", false), ("Theirs", true)] {
        cfg.providers
            .insert(agent::ProviderName::new(name).unwrap(), section(in_project));
    }
    cfg.providers
        .get_mut(&agent::ProviderName::anthropic())
        .unwrap()
        .in_project_config = true;
    // The user's own config has all but `Theirs`.
    let mut global = cfg.clone();
    global
        .providers
        .remove(&agent::ProviderName::new("Theirs").unwrap());
    let (cfg, global) = (Arc::new(cfg), Arc::new(global));
    let writer = agent::config_writer::ConfigWriter::test_sink();
    let ctrl_d = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let key = |settings: &mut crate::panels::SettingsSheet, key| {
        SheetOwner::handle_key(
            settings,
            key,
            &mut Arc::clone(&cfg),
            &mut Arc::clone(&global),
            &writer,
        )
    };
    // The question as the list asks it, at 80 columns.
    let ask = |provider: &str| {
        let mut page = crate::panels::ProvidersSheet::new(&cfg);
        page.sheet_mut().set_focus(&format!("provider:{provider}"));
        let mut settings = on_settings(page);
        key(&mut settings, ctrl_d);
        let (_, rows, _) = inner_at(&settings, 80);
        find_row(&rows, "⊘").1
    };
    assert_eq!(
        ask("Local Ollama").trim_end(),
        " ⊘ Delete Local Ollama?  Back next start: this project declares it."
    );
    assert_eq!(
        ask("openai").trim_end(),
        " ⊘ Delete openai?  Still resolves: cloud default, no saved key."
    );
    assert_eq!(
        ask("anthropic").trim_end(),
        " ⊘ Delete anthropic?  Still resolves: this project declares it too."
    );
    assert_eq!(ask("Mine").trim_end(), " ⊘ Delete Mine?");

    // The form's own `Delete this provider` says the same, in the room it has.
    let form_ask = |provider: &str| {
        let mut page = crate::panels::ProvidersSheet::new(&cfg);
        page.sheet_mut().set_focus(&format!("provider:{provider}"));
        let mut settings = on_settings(page);
        key(&mut settings, KeyEvent::from(KeyCode::Enter));
        settings.sheet_mut().set_focus("delete");
        key(&mut settings, KeyEvent::from(KeyCode::Enter));
        let (_, rows, _) = inner_at(&settings, 80);
        find_row(&rows, "⊘").1
    };
    assert_eq!(
        form_ask("Local Ollama").trim_end(),
        " ⊘ Delete provider Local Ollama?  Back next start: this project declares it."
    );
    assert_eq!(
        form_ask("openai").trim_end(),
        " ⊘ Delete provider openai?  Still resolves: cloud default, no saved key."
    );

    // A provider only the project declares is refused, not asked about.
    let mut page = crate::panels::ProvidersSheet::new(&cfg);
    page.sheet_mut().set_focus("provider:Theirs");
    let mut settings = on_settings(page);
    let PanelAction::Message(text) = key(&mut settings, ctrl_d) else {
        panic!("a refusal");
    };
    assert_eq!(
        text,
        "Theirs comes from this project's config; remove it there."
    );
    let (_, rows, _) = inner_at(&settings, 80);
    assert!(!rows.iter().any(|row| row.contains('⊘')), "{rows:#?}");
}

/// The model mockup, on the settings sheet: the settings tabs with Model
/// underlined, the filter, each provider a group of its models as one
/// choose-one list with the one in use, the link to its settings, the
/// provider on the detail line, and the list's keys.
#[test]
fn the_model_tab_groups_the_models_by_provider() {
    let theme = crate::theme::theme();
    let (buffer, rows, _) = inner(&on_settings(model_sheet()));
    let (_, title) = find_row(&rows, "Settings");
    assert!(
        title.starts_with(" Settings   saved to ~/.lulu/config.yaml"),
        "{rows:#?}"
    );
    assert!(title.ends_with("esc close"), "{rows:#?}");
    let (y, tabs) = find_row(&rows, "Permissions");
    assert_eq!(
        tabs,
        " Model   Providers   Permissions   Security   Effort   Profile   Capabilities   Integrations   …"
    );
    let active = style_on(&buffer, y, "Model");
    assert_eq!(active.fg, Some(theme.accent));
    assert!(active
        .add_modifier
        .contains(Modifier::BOLD | Modifier::UNDERLINED));
    assert_eq!(style_on(&buffer, y, "Integrations").fg, Some(theme.muted));
    // §9.12's rhythm: a blank row, the filter and its rule, a blank row,
    // then each provider's group, a blank row between them.
    let below = |at: u16| rows[usize::from(y + at)].as_str();
    assert_eq!(below(1), "");
    assert_eq!(below(2), " filter  type to narrow the list");
    assert!(below(3).trim_start().starts_with('─'), "{rows:#?}");
    assert_eq!(below(4), "");
    assert_eq!(below(5), " anthropic");
    assert_eq!(below(6), "    ○ claude-sonnet-4-5");
    assert_eq!(below(7), "");
    assert_eq!(below(8), " openai");
    assert_eq!(
        style_on(&buffer, y + 8, "openai").fg,
        Some(theme.hint),
        "a group heading"
    );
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
        rows[rows.len() - 4],
        format!(" Provider  base URL http://localhost:8000/v1 · no API key · {strict} tool calls")
    );
    assert_eq!(
        rows[rows.len() - 2],
        " ↑↓ move  ·  ←→ section  ·  enter use  ·  ctrl+e edit provider  ·  esc close"
    );
}

/// A provider whose list failed says why on its `Provider` row, in `err`;
/// `ctrl+e` there opens its details, a sub-screen with the key masked,
/// behind the trail `Settings › Providers`.
#[test]
fn a_failed_list_says_why_and_ctrl_e_opens_the_provider() {
    let theme = crate::theme::theme();
    let cfg = Arc::new(model_cfg());
    let mut model = model_sheet();
    model.fail(
        &agent::ProviderName::openai(),
        "Model server unreachable.",
        &cfg,
    );
    let mut sheet = on_settings(model);
    let (buffer, rows, _) = inner(&sheet);
    let (y, row) = find_row(&rows, "Model server unreachable.");
    assert!(row.starts_with("      Provider"), "{rows:#?}");
    assert!(row.ends_with("Model server unreachable. ▸"), "{rows:#?}");
    assert_eq!(style_on(&buffer, y, "Model server").fg, Some(theme.err));
    assert!(!rows.iter().any(|row| row.contains("Model settings")));

    sheet.sheet_mut().set_focus("provider:openai");
    press(
        &mut sheet,
        &cfg,
        KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL),
    );
    sheet.sheet_mut().set_focus("api-key");
    let (_, rows, _) = inner(&sheet);
    let (_, title) = find_row(&rows, "esc back");
    assert!(
        title.starts_with(" Settings  ›  Providers  ›  openai   saved to"),
        "{rows:#?}"
    );
    assert!(title.ends_with("esc back"), "{rows:#?}");
    assert_eq!(
        sheet.sheet().tabs().1,
        crate::panels::SettingsTab::Model as usize,
        "the Model tab stays the highlighted one"
    );
    let (_, key) = find_row(&rows, "API key");
    assert!(key.starts_with("  › API key"), "{rows:#?}");
    assert!(key.ends_with("not set"), "{rows:#?}");
    let (_, url) = find_row(&rows, "Base URL");
    assert!(url.ends_with("http://localhost:8000/v1"), "{rows:#?}");
    find_row(&rows, "Strict tool calls");
    assert_eq!(
        rows[rows.len() - 2],
        " ↑↓ move  ·  ←→ section  ·  enter edit  ·  esc back"
    );

    // The key is typed masked, the cursor after the mask.
    press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Enter));
    for ch in "sk-1".chars() {
        press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Char(ch)));
    }
    let (buffer, rows, cursor) = inner(&sheet);
    let (y, key) = find_row(&rows, "API key");
    assert!(key.ends_with("API key               ••••"), "{rows:#?}");
    assert!(!rows.join("\n").contains("sk-1"));
    let x = u16::try_from(crate::ui_text::display_width(&key)).unwrap() + 1;
    assert_eq!(cursor, Some(Position::new(x, y)));
    assert_eq!(buffer[(x - 1, y)].symbol(), "•");
}

/// The provider's pickers opened from the Model tab keep the trail under
/// `Providers`: `Settings › Providers › openai › Engine`.
#[test]
fn a_picker_opened_from_the_model_tab_names_providers_in_its_trail() {
    let cfg = Arc::new(model_cfg());
    let mut sheet = on_settings(model_sheet());
    // The cursor starts on the model in use: its provider's form.
    press(
        &mut sheet,
        &cfg,
        KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL),
    );
    sheet.sheet_mut().set_focus("engine");
    press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Enter));
    assert_eq!(sheet.sheet().title(), "Engine");
    assert_eq!(sheet.sheet().trail(), ["Settings", "Providers", "openai"]);
    let (_, rows, _) = inner(&sheet);
    let (_, title) = find_row(&rows, "Engine   saved to");
    assert!(
        title.starts_with(" Settings  ›  Providers  ›  openai  ›  Engine   saved to"),
        "{rows:#?}"
    );
}

/// Six providers of ten models on a screen: drawn, the list shows `… N more`
/// below the first rows, and every step of the cursor (↑↓) leaves the focused
/// row on screen, headings and all.
#[test]
fn many_providers_scroll_with_the_cursor_on_screen() {
    let mut cfg = Config::default();
    let mut listed = Vec::new();
    for at in 1..=6 {
        let provider = agent::ProviderName::new(format!("P{at}")).unwrap();
        cfg.providers.insert(
            provider.clone(),
            agent::config::schema::ProviderConfig {
                protocol: Some(agent::BackendProtocol::OpenAi),
                base_url: Some(format!("http://127.0.0.1:{}/v1", 9000 + at)),
                ..Default::default()
            },
        );
        listed.push((
            provider,
            (1..=10)
                .map(|model| format!("m{at}-{model}"))
                .collect::<Vec<_>>(),
        ));
    }
    let cfg = Arc::new(cfg);
    let mut sheet = on_settings(ModelSheet::with_loaded_models(&cfg, &listed));
    let (_, rows, _) = inner(&sheet);
    assert!(rows.iter().any(|row| row.contains("more")), "{rows:#?}");
    for step in 0..60 {
        let (_, rows, _) = inner(&sheet);
        let focused = sheet
            .sheet()
            .focused()
            .map(|row| row.label.clone())
            .unwrap();
        assert!(
            rows.iter()
                .any(|row| row.contains(&format!("› ○ {focused}"))
                    || row.contains(&format!("› ● {focused}"))),
            "step {step}: `{focused}` is not on screen: {rows:#?}"
        );
        press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Down));
    }
    // And back up: the first rows say what is above.
    for _ in 0..60 {
        press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Up));
    }
    let (_, rows, _) = inner(&sheet);
    assert!(!rows.iter().any(|row| row.contains("above")), "{rows:#?}");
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
        rows[rows.len() - 4],
        " Seconds to wait for the server to start. Leave it empty to use the default, 10."
    );
    assert_eq!(
        rows[rows.len() - 2],
        " enter save the field  ·  esc cancel the edit  ·  ctrl+u clear the field"
    );
}

/// An HTTP server's form: the bearer token is its own row, set as the mask
/// and typed as dots (the token never on screen, the detail line says how it
/// is kept), and the variable is labelled as one.
#[test]
fn an_http_servers_form_draws_the_bearer_token_masked() {
    let mut cfg = model_cfg();
    cfg.capabilities
        .get_mut("mcp")
        .and_then(|entry| entry.configurations.get_mut("servers"))
        .and_then(|servers| servers.get_mut("search"))
        .and_then(|server| server.as_object_mut())
        .expect("the search server")
        .insert("bearer_token".to_string(), "coco_do_not_draw".into());
    let cfg = Arc::new(cfg);
    let mut sheet = McpSheet::new(capability_mcp::register(), &cfg);
    sheet.sheet_mut().set_focus("server:search");
    press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Enter));
    sheet.sheet_mut().set_focus("token");
    let (_, rows, _) = inner(&sheet);
    let (_, token) = find_row(&rows, "Bearer token  ");
    assert!(token.ends_with(" ••••••••"), "{rows:#?}");
    find_row(&rows, "Bearer token from env");
    assert!(
        rows.iter().any(|row| row.contains(
            "The token itself, without Bearer. Shows as ••••••••, kept as saved; empty removes it."
        )),
        "{rows:#?}"
    );

    press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Enter));
    for ch in "coco_typed".chars() {
        press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Char(ch)));
    }
    let (_, rows, _) = inner(&sheet);
    let screen = rows.join("\n");
    assert!(!screen.contains("coco_typed"), "{screen}");
    assert!(!screen.contains("coco_do_not_draw"), "{screen}");
    let (_, editing) = find_row(&rows, "Bearer token  ");
    assert!(editing.ends_with("••••••••••"), "{rows:#?}");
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
        rows[rows.len() - 4],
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
    let writer = agent::config_writer::ConfigWriter::test_sink();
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
    app.panel = ActivePanel::settings(ModelSheet::loading(&cfg));
    app
}

/// The `OpenAI` list comes in on `app`'s open model sheet, as a fetch lands it.
fn models_arrive(app: &crate::app::App) {
    let Some(crate::panels::Page::Model(sheet)) = app.panel.page() else {
        panic!("the model sheet");
    };
    sheet.arrive(
        &agent::ProviderName::openai(),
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
    let before = app.panel.height(None);
    let loading = |screen: &[String]| {
        screen
            .iter()
            .filter(|row| row.contains("loading models…"))
            .count()
    };
    let screen = draw_sized(WIDTH, 40, |frame, _| crate::tui::render(&mut app, frame));
    assert_eq!(loading(&screen), 2, "both providers: {screen:#?}");
    models_arrive(&app);
    let screen = draw_sized(WIDTH, 40, |frame, _| crate::tui::render(&mut app, frame));
    for text in ["qwen2.5-coder:14b", "Model settings"] {
        assert!(
            screen.iter().any(|row| row.contains(text)),
            "{text}: {screen:#?}"
        );
    }
    assert_eq!(loading(&screen), 1, "Anthropic's list is still loading");
    assert!(app.panel.height(None) > before, "the sheet grew");

    // Sized: the viewport the run loop sizes grows before any frame.
    let mut app = loading_app();
    let loading = live_area_height(&mut app, WIDTH);
    models_arrive(&app);
    let loaded = live_area_height(&mut app, WIDTH);
    assert_eq!(
        loaded - loading,
        app.panel.height(None) - before,
        "grew by the rows"
    );
    assert!(loaded > loading);

    // Chosen: with no frame since, `↓` and `enter` reach the list that came
    // in (under Anthropic's row, still loading) and use its second model.
    let mut app = loading_app();
    models_arrive(&app);
    crate::events::keys::handle_key(&mut app, KeyEvent::from(KeyCode::Down));
    crate::events::keys::handle_key(&mut app, KeyEvent::from(KeyCode::Down));
    let action = crate::events::keys::handle_key(&mut app, KeyEvent::from(KeyCode::Enter));
    assert!(
        matches!(&action, crate::events::keys::KeyAction::Panel(PanelAction::SwapModel(model))
            if model.to_string() == "openai:qwen2.5-coder:14b"),
        "{action:?}"
    );
}

/// The model in use changes under an open sheet (`/model` typed from a
/// queued message, a reload): the next frame and the next key follow it.
/// Here it moves to Anthropic, so the `Model settings` link moves to that
/// group, and `enter` on it opens the settings of the model now in use.
#[test]
fn the_model_sheet_follows_the_model_in_use_between_frames() {
    let mut app = loading_app();
    app.panel = ActivePanel::settings(model_sheet());
    if let Some(sheet) = app.panel.sheet_mut() {
        sheet.set_focus("settings");
    }
    let screen = draw_sized(WIDTH, 40, |frame, _| crate::tui::render(&mut app, frame));
    let link = screen
        .iter()
        .find(|row| row.contains("Model settings"))
        .expect("the link");
    assert!(link.contains("nemotron-3.5-lightning ▸"), "{screen:#?}");
    let mut moved = model_cfg();
    moved.model = Some("anthropic:claude-sonnet-4-5".parse().expect("a model"));
    let moved = Arc::new(moved);
    app.settings.config = Arc::clone(&moved);
    app.settings.global_config = moved;

    // The key, with no frame since: the link now names the Anthropic model,
    // and `enter` opens that model's settings, not the old one's.
    let action = crate::events::keys::handle_key(&mut app, KeyEvent::from(KeyCode::Enter));
    assert!(
        matches!(&action, crate::events::keys::KeyAction::None),
        "{action:?}"
    );
    let screen = draw_sized(WIDTH, 40, |frame, _| crate::tui::render(&mut app, frame));
    assert!(
        screen
            .iter()
            .any(|row| row.contains("Settings  ›  Model  ›  claude-sonnet-4-5 settings")),
        "{screen:#?}"
    );
    crate::events::keys::handle_key(&mut app, KeyEvent::from(KeyCode::Esc));
    let screen = draw_sized(WIDTH, 40, |frame, _| crate::tui::render(&mut app, frame));
    let in_use = screen
        .iter()
        .find(|row| row.contains("in use"))
        .expect("the model in use");
    assert!(in_use.contains("● claude-sonnet-4-5"), "{screen:#?}");
    assert!(
        !screen
            .iter()
            .any(|row| row.contains("● nemotron-3.5-lightning")),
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
/// the cursor at the end of its text, at every scroll offset. The form is in
/// the input box throughout, whose bottom border stays the last row.
#[test]
fn every_form_scrolls_on_a_24_row_terminal_with_the_cursor_in_its_field() {
    type Open = fn() -> (Config, ActivePanel, Vec<KeyEvent>);
    let forms: [(&str, Open); 5] = [
        ("telemetry", || {
            let cfg = model_cfg();
            let panel = ActivePanel::settings(telemetry_sheet(&cfg));
            (cfg, panel, Vec::new())
        }),
        ("mcp stdio server", || {
            let cfg = model_cfg();
            let enter = KeyEvent::from(KeyCode::Enter);
            // The server list opens on its first server, `github`.
            (cfg.clone(), integrations(&cfg, "mcp"), vec![enter, enter])
        }),
        ("mcp http server", || {
            let cfg = model_cfg();
            let enter = KeyEvent::from(KeyCode::Enter);
            let down = KeyEvent::from(KeyCode::Down);
            (
                cfg.clone(),
                integrations(&cfg, "mcp"),
                vec![enter, down, enter],
            )
        }),
        ("model provider", || {
            let cfg = model_cfg();
            let ctrl_e = KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL);
            (cfg, ActivePanel::settings(model_sheet()), vec![ctrl_e])
        }),
        ("model settings", || {
            let cfg = model_cfg();
            let mut sheet = model_sheet();
            sheet.sheet_mut().set_focus("settings");
            let enter = KeyEvent::from(KeyCode::Enter);
            (cfg, ActivePanel::settings(sheet), vec![enter])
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
            // The form sits in the input box, in the status line's place:
            // the input's text, the rule, the form, and the box's bottom
            // border, the last row; no status line while it is open.
            assert!(
                screen.iter().any(|line| line.starts_with("│ ❯")),
                "{name}: {screen:#?}"
            );
            assert!(
                screen.iter().any(|line| line.starts_with('├')),
                "{name}: {screen:#?}"
            );
            assert!(
                screen.last().is_some_and(|line| line.starts_with('╰')),
                "{name}: {screen:#?}"
            );
            assert!(
                !screen.iter().any(|line| line.contains("‖ Manual")),
                "{name}: {screen:#?}"
            );
            // The focused row's lead, not a sub-screen's trail.
            let focused = screen
                .iter()
                .find(|line| line.starts_with("│  › "))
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
