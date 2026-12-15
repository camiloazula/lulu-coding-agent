//! The form sheets (design spec §9.12) drawn into a buffer:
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
        capability_mcp::McpCapability::shared(),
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
    let mut sheet = McpSheet::new(capability_mcp::McpCapability::shared(), &cfg);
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

mod fields;
mod tabs;
