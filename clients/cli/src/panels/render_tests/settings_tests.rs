//! `/settings` (design spec §10) drawn into a buffer: the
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
    for mode in [Background::Dark, Background::Light] {
        let theme = Theme::new(mode, Depth::TrueColor, DiffPalette::Standard);
        with_theme(theme, || {
            let cfg = Config::default();
            let mut page = CapabilitiesSheet::new(&cfg, registry());
            page.sheet_mut().set_focus("cap:web-fetch-direct");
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
                " Model   Providers   Permissions   Security   Effort   Profile   Capabilities   Integrations   Logs"
                    .to_string(),
                String::new(),
                " filter  type to narrow the list".to_string(),
                format!(" {}", "─".repeat(content)),
                String::new(),
                // The list scrolls, and says so (§9.12): the cue takes the
                // page's first row, where the `Tools` heading stood.
                "    … 8 above".to_string(),
                " Tools".to_string(),
                row(
                    false,
                    "code",
                    "Structural code search",
                    "on",
                ),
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
                row(true, "web fetch", "Reads pages the model links to", "on"),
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
            assert_eq!(style_at(&buffer, 2, 9).fg, Some(theme.hint), "{mode:?}");
            assert_eq!(style_at(&buffer, 2, 17).fg, Some(theme.hint), "{mode:?}");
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
    for mode in [Background::Dark, Background::Light] {
        let theme = Theme::new(mode, Depth::TrueColor, DiffPalette::Standard);
        with_theme(theme, || {
            let cfg = Arc::new(model_cfg());
            let mut app =
                crate::app::App::new(None, Arc::clone(&cfg), Arc::clone(&cfg), None, Vec::new());
            app.panel = integrations(&cfg, "mcp");
            let enter = KeyEvent::from(KeyCode::Enter);
            crate::events::key_events::press_key(&mut app, enter);
            crate::events::key_events::press_key(&mut app, enter);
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
                " …   Providers   Permissions   Security   Effort   Profile   Capabilities   Integrations   Logs"
            );
            let tab = style_at(&buffer, 2 + rows[3].find("Integrations").unwrap() as u16, 3);
            assert!(tab.add_modifier.contains(Modifier::UNDERLINED));
            assert!(rows.iter().any(|row| row.contains("GITHUB_TOKEN=••••••••")));
        });
    }
}

/// `/websearch` with no search plugin installed: Settings › Integrations with
/// the web search section focused on its one row, which says there is none
/// in `hint` on the right, and the detail line below it names the command
/// that adds one. Lulu ships no provider of its own. Dark and light alike.
#[test]
fn the_web_search_section_says_when_no_plugin_is_installed() {
    for mode in [Background::Dark, Background::Light] {
        let theme = Theme::new(mode, Depth::TrueColor, DiffPalette::Standard);
        with_theme(theme, || {
            let cfg = Config::default();
            let panel = integrations(&cfg, crate::panels::integrations::WEB_SEARCH);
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
            let none = &rows[at("Search plugins")];
            assert!(none.starts_with("  › Search plugins"), "{rows:#?}");
            assert!(none.ends_with("none installed"), "{rows:#?}");
            // The links' labels line up with the section's after the mark.
            let column = |text: &str| {
                let row = &rows[at(text)];
                row[..row.find(text).unwrap()].chars().count()
            };
            assert_eq!(column("MCP servers"), column("Search plugins"), "{rows:#?}");
            assert!(
                rows.iter()
                    .any(|row| row.contains("`lulu plugin add lulu-tavily`")),
                "the detail line names the command: {rows:#?}"
            );
            // The fact in `hint`.
            let y = u16::try_from(at("Search plugins")).unwrap();
            let x = 2 + u16::try_from(column("none installed")).unwrap();
            assert_eq!(style_at(&buffer, x, y).fg, Some(theme.hint), "{mode:?}");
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
        Some("mcp"),
        &cfg,
        &cfg,
    );
    let mut panel = ActivePanel::Settings(Box::new(settings));
    let writer = agent::config_writer::ConfigWriter::test_sink();
    let mut shared = Arc::new(cfg.clone());
    let mut global = Arc::new(cfg);
    panel.send_key(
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
    assert_eq!(title, " MCP servers");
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

/// The Security tab is longer than its list, and the list scrolls to the row
/// the cursor is on, so every row the cursor can stop on is the way to the
/// rows after it. Walked from the sandbox switch to the end at several list
/// heights (12 rows among them), the focused row is always on screen, the
/// walk passes the guards and the protected places, and it reaches both of
/// the Keys group's choices.
#[test]
fn the_cursor_walks_the_security_tab_to_its_keys_with_each_row_on_screen() {
    use crate::panels::security::SecuritySheet;

    let cfg = Config::default();
    // The list is the height less the title, filter, rule, detail, hints and
    // the blanks between them: 22 rows leave it 12.
    for height in [16u16, 22, 30] {
        let mut page = SecuritySheet::new(
            &cfg,
            registry(),
            Arc::from([]),
            capability_permission::Mode::Auto,
        );
        let mut walked: Vec<String> = Vec::new();
        for _ in 0..100 {
            let focused = page.sheet().focused().expect("a focused row").clone();
            let area = Rect::new(0, 0, WIDTH, height);
            let mut buffer = Buffer::empty(area);
            {
                let mut frame = Frame::for_test(&mut buffer);
                page.sheet().render(&mut frame, area, true);
            }
            let on_screen = rows(&buffer).iter().any(|row| {
                inside(row).trim_start().starts_with('›') && row.contains(&focused.label)
            });
            assert!(
                on_screen,
                "{} is focused and not on screen at {height} rows:\n{}",
                focused.id,
                rows(&buffer).join("\n")
            );
            walked.push(focused.id.clone());
            page.sheet_mut().apply_key(KeyEvent::from(KeyCode::Down));
            if page.sheet().focused().map(|row| &row.id) == Some(&focused.id) {
                break;
            }
        }
        for reached in ["guard:shell", "guard:denied", "keys:keyring", "keys:env"] {
            assert!(
                walked.iter().any(|id| id == reached),
                "{reached} not reached at {height} rows: {walked:?}"
            );
        }
        assert_eq!(
            walked.last().map(String::as_str),
            Some("fact:keyring-service")
        );
    }
}
