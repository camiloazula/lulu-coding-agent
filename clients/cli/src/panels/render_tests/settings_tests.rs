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
        panel.render(&mut frame, area, true);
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

/// The settings mockup, on a 120×40 terminal (the sheet takes its 60%, 24
/// rows), row for row in its rhythm: `Settings` and the tab's scope on the
/// title row with `esc close`; a blank row; the seven tabs with
/// Capabilities underlined in `accent`; a blank row; the filter and the
/// rule under it, in `line`; a blank row; the capabilities under their
/// groups, one blank row between groups (web search one toggle, focused as
/// in the mockup), scrolled past the first groups and saying so with
/// `… 8 above`; a blank row; the detail line; a blank row; the keys,
/// `←→ section` and `enter turn on or off` among them. Dark and light
/// alike.
#[test]
fn the_settings_mockup_is_the_capabilities_tab() {
    const WIDE: u16 = 120;
    for mode in [Mode::Dark, Mode::Light] {
        let theme = Theme::new(mode, Depth::TrueColor, DiffPalette::Standard);
        with_theme(theme, || {
            let cfg = Config::default();
            let mut page = CapabilitiesSheet::new(&cfg, registry());
            page.sheet_mut().set_focus("slot:web-search");
            let panel = ActivePanel::settings(page);
            let height = panel.height(Some(40));
            assert_eq!(height, 24, "60% of 40 rows");
            let area = Rect::new(0, 0, WIDE, height);
            let mut buffer = Buffer::empty(area);
            panel.render(&mut Frame::for_test(&mut buffer), area, true);
            let rows: Vec<String> = (0..height)
                .map(|y| inside(&row_at(&buffer, y)).trim_end().to_string())
                .collect();
            // Content is 116 cells: a value ends a cell before its edge, a
            // title's key at it.
            let content = usize::from(WIDE) - 4;
            let spread = |left: &str, right: &str, end: usize| {
                let used = left.chars().count() + right.chars().count();
                format!("{left}{}{right}", " ".repeat(end - used))
            };
            let row = |focused: bool, label: &str, description: &str, value: &str| {
                let lead = if focused { " › " } else { "   " };
                spread(&format!(" {lead}{label:<19}{description}"), value, content)
            };
            let expected = [
                spread(
                    " Settings   saved to ~/.lulu/config.yaml",
                    "esc close",
                    content + 1,
                ),
                String::new(),
                " Model   Providers   Permissions   Effort   Profile   Capabilities   Integrations   Logs"
                    .to_string(),
                String::new(),
                " filter  type to narrow the list".to_string(),
                format!(" {}", "─".repeat(content)),
                String::new(),
                // The list scrolls, and says so (§9.12): the cue takes the
                // page's first row, where the `Tools` heading stood.
                "    … 9 above".to_string(),
                row(
                    false,
                    "tool search",
                    "Loads tools when the model needs them",
                    "on",
                ),
                row(
                    false,
                    "skills",
                    "Agent skills from your skill folders",
                    "on",
                ),
                row(false, "mcp", "Tools from MCP servers", "on"),
                row(
                    false,
                    "vision",
                    "Reads images through a vision model",
                    "locked",
                ),
                row(
                    false,
                    "plugins",
                    "Skills, MCP servers and hooks from plugin folders",
                    "on",
                ),
                String::new(),
                " Search and web".to_string(),
                row(
                    true,
                    "web search",
                    "One backend at a time, chosen in Integrations",
                    "on",
                ),
                row(false, "web fetch", "Reads pages the model links to", "on"),
                row(false, "browser", "Drives a real browser", "on"),
                String::new(),
                " Changes apply from the next turn.".to_string(),
                String::new(),
                " ↑↓ move  ·  ←→ section  ·  enter turn on or off  ·  esc close".to_string(),
            ];
            assert_eq!(rows[1..rows.len() - 1], expected, "{mode:?}: {rows:#?}");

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
            // The rule in `line`, the scroll cue and the group headings in
            // `hint`.
            for x in 2..WIDE - 2 {
                assert_eq!(style_at(&buffer, x, 6).fg, Some(theme.line), "({x}, 6)");
            }
            assert_eq!(style_at(&buffer, 5, 8).fg, Some(theme.hint), "{mode:?}");
            assert_eq!(style_at(&buffer, 2, 15).fg, Some(theme.hint), "{mode:?}");
            // The sheet on the terminal's own background.
            assert_eq!(style_at(&buffer, 2, 2).bg, Some(Color::Reset));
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
                " Model   Providers   Permissions   Effort   Profile   Capabilities   Integrations   Logs"
            );
            let tab = style_at(&buffer, 2 + rows[3].find("Integrations").unwrap() as u16, 3);
            assert!(tab.add_modifier.contains(Modifier::UNDERLINED));
            assert!(rows.iter().any(|row| row.contains("GITHUB_TOKEN=••••••••")));
        });
    }
}

/// `/websearch`: Settings › Integrations with the web search section
/// focused on the provider in use. One choose-one row per provider, `●`
/// before the chosen one and `○` before the others in the mark column the
/// links line up with; the key's state on the right in `hint`; the hint
/// row offers `enter use` and `ctrl+e edit provider`. Dark and light alike.
#[test]
fn the_web_search_section_lists_each_provider_with_its_key() {
    for mode in [Mode::Dark, Mode::Light] {
        let theme = Theme::new(mode, Depth::TrueColor, DiffPalette::Standard);
        with_theme(theme, || {
            let mut cfg = Config::default();
            cfg.set_capability_config_str("web-search-exa", "api_key", "exa-key");
            let panel = integrations(&cfg, agent::capability_rows::WEB_SEARCH);
            let (buffer, rows) = drawn(&panel);
            assert!(
                rows[1].starts_with(" Settings   saved to ~/.lulu/config.yaml"),
                "{rows:#?}"
            );
            let at = |text: &str| {
                rows.iter()
                    .position(|row| row.contains(text))
                    .unwrap_or_else(|| panic!("no `{text}`: {rows:#?}"))
            };
            assert_eq!(rows[at("Web search")].trim(), "Web search", "a heading");
            let ddg = &rows[at("DuckDuckGo")];
            assert!(ddg.starts_with("  › ● DuckDuckGo"), "{rows:#?}");
            assert!(ddg.ends_with("no key needed"), "{rows:#?}");
            let exa = &rows[at("○ Exa")];
            assert!(exa.starts_with("    ○ Exa"), "{rows:#?}");
            assert!(exa.ends_with("••••••••  set"), "{rows:#?}");
            assert!(rows[at("○ Tavily")].ends_with("not set"), "{rows:#?}");
            // The links' labels line up with the providers' after the mark.
            let column = |text: &str| {
                let row = &rows[at(text)];
                row[..row.find(text).unwrap()].chars().count()
            };
            assert_eq!(column("MCP servers"), column("DuckDuckGo"), "{rows:#?}");
            assert_eq!(column("Browser"), column("Exa"), "{rows:#?}");
            let hints = &rows[rows.len() - 2];
            assert!(hints.contains("enter use"), "{hints}");
            assert!(hints.contains("ctrl+e edit provider"), "{hints}");
            assert!(hints.ends_with("esc close"), "{hints}");
            // The key's state in `hint`, the chosen mark and label in their
            // tokens.
            let y = u16::try_from(at("○ Tavily")).unwrap();
            let x = 2 + u16::try_from(column("not set")).unwrap();
            assert_eq!(style_at(&buffer, x, y).fg, Some(theme.hint), "{mode:?}");
            let y = u16::try_from(at("DuckDuckGo")).unwrap();
            let x = 2 + u16::try_from(column("DuckDuckGo")).unwrap();
            assert_eq!(style_at(&buffer, x, y).fg, Some(theme.text), "{mode:?}");
            assert_eq!(style_at(&buffer, x, y).bg, Some(theme.raised), "{mode:?}");
        });
    }
}

/// `ctrl+e` on a provider: its settings as a sub-screen, the trail
/// `Settings › Integrations › Exa`, the key first, `esc back`. Dark and
/// light alike.
#[test]
fn ctrl_e_opens_a_providers_settings_under_its_trail() {
    for mode in [Mode::Dark, Mode::Light] {
        let theme = Theme::new(mode, Depth::TrueColor, DiffPalette::Standard);
        with_theme(theme, || {
            let cfg = Arc::new(Config::default());
            let mut app =
                crate::app::App::new(None, Arc::clone(&cfg), Arc::clone(&cfg), None, Vec::new());
            app.panel = integrations(&cfg, "web-search-exa");
            let ctrl_e = KeyEvent::new(KeyCode::Char('e'), crossterm::event::KeyModifiers::CONTROL);
            crate::events::keys::handle_key(&mut app, ctrl_e);
            let (buffer, rows) = drawn(&app.panel);
            assert!(
                rows[1].starts_with(
                    " Settings  ›  Integrations  ›  Exa   saved to ~/.lulu/config.yaml"
                ),
                "{rows:#?}"
            );
            assert!(rows[1].ends_with("esc back"), "{rows:#?}");
            let key = rows
                .iter()
                .find(|row| row.contains("API key"))
                .unwrap_or_else(|| panic!("{rows:#?}"));
            assert!(key.starts_with("  › API key"), "{rows:#?}");
            assert!(key.ends_with("not set"), "{rows:#?}");
            assert!(rows
                .iter()
                .any(|row| row.contains("Max results per search")));
            assert!(
                !rows.iter().any(|row| row.contains("DuckDuckGo")),
                "{rows:#?}"
            );
            let arrow = 2 + rows[1].find('›').unwrap() as u16;
            assert_eq!(style_at(&buffer, arrow, 1).fg, Some(theme.hint), "{mode:?}");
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
    let writer = agent::config_writer::ConfigWriter::test_sink();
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
        panel.render(&mut frame, area, true);
    }
    let title = inside(&row_at(&buffer, 1)).trim_end().to_string();
    assert_eq!(title, " Browser");
}

/// The Effort tab drawn at 100 columns: a Thinking group (`on` and `off`,
/// one chosen `●`) above the Effort levels (one chosen), or a locked Thinking row
/// where the engine has no independent switch.
#[test]
fn the_effort_tab_draws_a_thinking_group_above_the_levels() {
    let cfg = Config::default();
    let drawn_with = |thinking: Option<&str>| {
        let mut context = SettingsContext::for_test();
        context.thinking = thinking.map(str::to_string);
        let settings = SettingsSheet::open(
            context,
            crate::panels::SettingsTab::Effort,
            None,
            &cfg,
            &cfg,
        );
        drawn(&ActivePanel::Settings(Box::new(settings)))
            .1
            .join("\n")
    };

    let with_switch = drawn_with(Some("off"));
    let thinking_at = with_switch.find("Thinking").expect("a Thinking group");
    let effort_at = with_switch.rfind("Effort").expect("an Effort group");
    assert!(thinking_at < effort_at, "{with_switch}");
    for row in ["on", "off"] {
        assert!(with_switch.contains(row), "{with_switch}");
    }
    // `off` is chosen for thinking; `medium` (the test context's) for effort.
    let in_use: Vec<&str> = with_switch
        .lines()
        .filter(|line| line.contains("●"))
        .collect();
    assert_eq!(in_use.len(), 2, "{with_switch}");
    assert!(in_use[0].contains("off"), "{with_switch}");
    assert!(in_use[1].contains("medium"), "{with_switch}");

    let locked = drawn_with(None);
    assert!(locked.contains("no independent switch"), "{locked}");
    assert!(locked.contains("locked"), "{locked}");
    assert_eq!(
        locked.lines().filter(|line| line.contains("●")).count(),
        1,
        "only the effort level is chosen: {locked}"
    );
}
