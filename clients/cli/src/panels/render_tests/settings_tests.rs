//! `/settings` (roadmap PR 9, design spec §10) drawn into a buffer: the
//! settings mockup (the Capabilities tab), the form mockup's trail
//! (`Settings › Integrations › MCP server github`), in dark and light.

use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::Modifier;

use super::form_sheet_tests::{integrations, model_cfg};
use super::*;
use crate::panels::sheet::SheetOwner;
use crate::panels::{ActivePanel, SettingsContext, SettingsSheet};

const WIDTH: u16 = 100;

/// The settings sheet's rows inside its box, drawn at the height it asks
/// for, and the buffer.
fn drawn(panel: &ActivePanel) -> (Buffer, Vec<String>) {
    let area = Rect::new(0, 0, WIDTH, panel.height(None));
    let mut buffer = Buffer::empty(area);
    {
        let mut frame = Frame::for_test(&mut buffer);
        panel.render(&mut frame, area);
    }
    let rows = rows(&buffer)
        .iter()
        .map(|row| inside(row).trim_end().to_string())
        .collect();
    (buffer, rows)
}

fn registry() -> Arc<agent::Registry> {
    Arc::new(crate::registration::capability_registry(
        capability_memory::register(),
        capability_mcp::register(),
        capability_browser::register(),
    ))
}

/// The settings mockup: `Settings` and the tab's scope on the title row with
/// `esc close`, a blank row, the seven tabs with Capabilities underlined in
/// `accent`, the filter, the capabilities (the web-search slot a link
/// showing its backend), the detail line and the keys, `←→ section` among
/// them. Dark and light alike.
#[test]
fn the_settings_mockup_is_the_capabilities_tab() {
    for mode in [Mode::Dark, Mode::Light] {
        let theme = Theme::new(mode, Depth::TrueColor, DiffPalette::Standard);
        with_theme(theme, || {
            let cfg = Config::default();
            let mut page = CapabilitiesSheet::new(&cfg, registry());
            page.sheet_mut().set_focus("slot:Web search");
            let panel = ActivePanel::settings(page);
            let (buffer, rows) = drawn(&panel);
            assert!(
                rows[1].starts_with(" Settings   saved to ~/.lulu/config.yaml"),
                "{rows:#?}"
            );
            assert!(rows[1].ends_with("esc close"), "{rows:#?}");
            assert_eq!(rows[2], "", "{rows:#?}");
            assert_eq!(
                rows[3],
                " Model   Permissions   Effort   Profile   Capabilities   Integrations   Logs"
            );
            let tab = style_at(
                &buffer,
                1 + 2 + rows[3].find("Capabilities").unwrap() as u16,
                3,
            );
            assert_eq!(tab.fg, Some(theme.accent), "{mode:?}");
            assert!(tab
                .add_modifier
                .contains(Modifier::BOLD | Modifier::UNDERLINED));
            let other = style_at(&buffer, 3, 3);
            assert_eq!(other.fg, Some(theme.muted), "{mode:?}");
            assert_eq!(rows[4], " filter   type to narrow the list");
            let web = rows
                .iter()
                .find(|row| row.contains("Web search"))
                .expect("the web-search slot");
            assert!(web.starts_with("  › Web search"), "{rows:#?}");
            assert!(web.ends_with("DuckDuckGo ▸"), "{rows:#?}");
            assert_eq!(
                rows[rows.len() - 2],
                " ↑↓ move  ·  ←→ section  ·  enter open  ·  esc close"
            );
            // The sheet on `surface`, the focused row on `raised`.
            assert_eq!(style_at(&buffer, 2, 2).bg, Some(theme.surface));
        });
    }
}

/// The form mockup's title row: a sub-screen keeps the settings tabs and
/// states its trail, `Settings` in bold, `›  Integrations  ›` in `hint`,
/// then its own title in bold; `esc back`.
#[test]
fn the_form_mockup_states_its_trail() {
    for mode in [Mode::Dark, Mode::Light] {
        let theme = Theme::new(mode, Depth::TrueColor, DiffPalette::Standard);
        with_theme(theme, || {
            let cfg = Arc::new(model_cfg());
            let mut app =
                crate::app::App::new(None, Arc::clone(&cfg), Arc::clone(&cfg), None, Vec::new());
            app.panel = integrations(&cfg, "mcp");
            let enter = KeyEvent::from(KeyCode::Enter);
            crate::events::keys::handle_key(&mut app, enter);
            crate::events::keys::handle_key(&mut app, enter);
            let (buffer, rows) = drawn(&app.panel);
            let title = &rows[1];
            assert!(
                title.starts_with(
                    " Settings  ›  Integrations  ›  MCP server github   saved to ~/.lulu/config.yaml"
                ),
                "{rows:#?}"
            );
            assert!(title.ends_with("esc back"), "{rows:#?}");
            let bold = |x: u16| style_at(&buffer, x, 1);
            assert_eq!(bold(3).fg, Some(theme.text));
            assert!(bold(3).add_modifier.contains(Modifier::BOLD));
            let arrow = 2 + title.find('›').unwrap() as u16;
            assert_eq!(bold(arrow).fg, Some(theme.hint), "{mode:?}");
            let own = 2 + title.find("MCP server").unwrap() as u16;
            assert!(bold(own).add_modifier.contains(Modifier::BOLD));
            assert_eq!(
                rows[3],
                " Model   Permissions   Effort   Profile   Capabilities   Integrations   Logs"
            );
            let tab = style_at(&buffer, 2 + rows[3].find("Integrations").unwrap() as u16, 3);
            assert!(tab.add_modifier.contains(Modifier::UNDERLINED));
            assert!(rows.iter().any(|row| row.contains("GITHUB_TOKEN=••••••••")));
        });
    }
}

/// Too narrow for the trail, the title row keeps the sub-screen's own
/// title: never a trail cut in the middle.
#[test]
fn a_narrow_title_row_drops_the_trail() {
    let cfg = Config::default();
    let settings = SettingsSheet::open(
        SettingsContext::for_test(),
        crate::panels::SettingsTab::Integrations,
        Some("browser"),
        &cfg,
        &cfg,
    );
    let mut panel = ActivePanel::Settings(Box::new(settings));
    let writer = crate::config_writer::ConfigWriter::test_sink();
    let mut shared = Arc::new(cfg.clone());
    let mut global = Arc::new(cfg);
    panel.handle_key(
        KeyEvent::from(KeyCode::Enter),
        &mut shared,
        &mut global,
        &writer,
    );
    let area = Rect::new(0, 0, 30, panel.height(None));
    let mut buffer = Buffer::empty(area);
    {
        let mut frame = Frame::for_test(&mut buffer);
        panel.render(&mut frame, area);
    }
    let title = inside(&row_at(&buffer, 1)).trim_end().to_string();
    assert_eq!(title, " Browser");
}
