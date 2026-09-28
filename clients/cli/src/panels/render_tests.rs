//! The configuration panels drawn into a buffer and read back as text: the
//! rows, labels and states a user sees, at the size the panel asks for.

use agent::config::DiffPalette;
use agent::Config;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

use super::{BrowserPanel, CapabilitiesPanel, LoggerPanel, McpPanel, TelemetryPanel};
use crate::runtime::terminal::Frame;
use crate::theme::{with_theme, Depth, Mode, Theme, Token};

/// Every row of `buffer` as trimmed text, empty rows dropped.
fn rows(buffer: &Buffer) -> Vec<String> {
    let area = buffer.area;
    (0..area.height)
        .map(|y| {
            (0..area.width)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .filter(|row| !row.is_empty())
        .collect()
}

fn draw(render: impl FnOnce(&mut Frame, Rect)) -> Vec<String> {
    draw_sized(100, 30, render)
}

fn draw_sized(width: u16, height: u16, render: impl FnOnce(&mut Frame, Rect)) -> Vec<String> {
    let area = Rect::new(0, 0, width, height);
    let mut buffer = Buffer::empty(area);
    let mut frame = Frame::for_test(&mut buffer);
    render(&mut frame, area);
    rows(&buffer)
}

#[test]
fn the_telemetry_panel_shows_its_switch_endpoint_and_experiment_rows() {
    let cfg = Config::default();
    let panel = TelemetryPanel::new();
    let text = draw(|frame, area| panel.render(frame, area, &cfg)).join("\n");
    assert!(
        text.contains("Enabled") || text.contains("enabled"),
        "{text}"
    );
    assert!(text.to_lowercase().contains("endpoint"), "{text}");
    assert!(text.to_lowercase().contains("experiment"), "{text}");
}

#[test]
fn the_logger_panel_lists_the_toggle_and_every_level() {
    let cfg = Config::default();
    let panel = LoggerPanel::new();
    let text = draw(|frame, area| panel.render(frame, area, &cfg))
        .join("\n")
        .to_lowercase();
    for level in ["error", "warn", "info", "debug", "trace"] {
        assert!(text.contains(level), "missing {level}: {text}");
    }
}

#[test]
fn the_capabilities_panel_says_when_the_registry_is_empty() {
    // Capabilities live in the registry `main` fills; an empty one has none,
    // and the panel must say so rather than draw an empty list.
    let cfg = Config::default();
    let panel = CapabilitiesPanel::new(&cfg, std::sync::Arc::default());
    let lines = draw(|frame, area| panel.render(frame, area, &cfg));
    assert!(
        lines.iter().any(|line| line.trim() == "(nothing to show)"),
        "{lines:?}"
    );
    assert!(
        lines
            .last()
            .is_some_and(|hints| hints.contains("esc/← close")),
        "{lines:?}"
    );
}

/// The real registry: an option of a choose-one slot (`●`/`○`) and a toggle
/// (`on`/`off`) share one marker column, so their descriptions start in the
/// same column and an option's name sits inside its group's label.
#[test]
fn the_capabilities_panel_lines_up_options_and_toggles() {
    let cfg = Config::default();
    let registry = crate::registration::capability_registry(
        capability_memory::register(),
        capability_mcp::register(),
        capability_browser::register(),
    );
    let panel = CapabilitiesPanel::new(&cfg, std::sync::Arc::new(registry));
    let rows = draw_sized(110, 80, |frame, area| panel.render(frame, area, &cfg));
    let column = |text: &str| {
        rows.iter()
            .find_map(|row| row.find(text).map(|at| row[..at].chars().count()))
            .unwrap_or_else(|| panic!("no `{text}`: {rows:#?}"))
    };
    assert_eq!(
        column("DuckDuckGo web search."),
        column("Browser automation."),
        "{rows:#?}"
    );
    assert!(
        column("Duckduckgo") > column("Web-search"),
        "an option sits inside its group: {rows:#?}"
    );
}

#[test]
fn the_browser_panel_shows_its_settings_rows_and_hints() {
    let cfg = Config::default();
    let panel = BrowserPanel::new(capability_browser::register());
    let lines = draw(|frame, area| panel.render(frame, area, &cfg));
    let text = lines.join("\n").to_lowercase();
    assert!(text.contains("headless"), "{text}");
    assert!(
        lines.last().is_some_and(|hints| hints.contains("esc")),
        "{lines:?}"
    );
}

/// Every colour `buffer` paints, foreground and background, `Reset` left out.
fn painted(buffer: &Buffer) -> Vec<Color> {
    let mut colours: Vec<Color> = buffer
        .content()
        .iter()
        .flat_map(|cell| [cell.fg, cell.bg])
        .filter(|colour| *colour != Color::Reset)
        .collect();
    colours.sort_by_key(|colour| format!("{colour:?}"));
    colours.dedup();
    colours
}

/// One screen drawn into a frame.
type Screen<'a> = Box<dyn Fn(&mut Frame, Rect) + 'a>;

/// The panels and the status bar, drawn with `theme`.
fn draw_screens(theme: Theme) -> Vec<Buffer> {
    let cfg = Config::default();
    let mut app = crate::app::App::new(
        Some("openai:gpt".parse().unwrap()),
        std::sync::Arc::new(Config::default()),
        std::sync::Arc::new(Config::default()),
        None,
        Vec::new(),
    );
    app.turn.context_window_tokens = 100;
    app.turn.context_used_tokens = 100;
    let area = Rect::new(0, 0, 120, 30);
    let screens: [Screen<'_>; 6] = [
        Box::new(|frame, area| TelemetryPanel::new().render(frame, area, &cfg)),
        Box::new(|frame, area| LoggerPanel::new().render(frame, area, &cfg)),
        Box::new(|frame, area| {
            CapabilitiesPanel::new(&cfg, std::sync::Arc::default()).render(frame, area, &cfg);
        }),
        Box::new(|frame, area| {
            BrowserPanel::new(capability_browser::register()).render(frame, area, &cfg);
        }),
        Box::new(|frame, area| {
            McpPanel::new(capability_mcp::register()).render(frame, area, &cfg);
        }),
        Box::new(|frame, area| {
            let row = Rect::new(area.x, area.y, area.width, 1);
            crate::tui::status::render_status_bar(&app, frame, row, area.width as usize);
        }),
    ];
    with_theme(theme, || {
        screens
            .iter()
            .map(|screen| {
                let mut buffer = Buffer::empty(area);
                screen(&mut Frame::for_test(&mut buffer), area);
                buffer
            })
            .collect()
    })
}

/// Dark and light, 24-bit and 256-colour: each screen paints only its
/// theme's tokens, so switching the theme re-colours all of it.
#[test]
fn the_screens_paint_only_the_tokens_of_their_theme() {
    for mode in [Mode::Dark, Mode::Light] {
        for depth in [Depth::TrueColor, Depth::Ansi256] {
            let theme = Theme::new(mode, depth, DiffPalette::Standard);
            let tokens: Vec<Color> = Token::ALL.iter().map(|token| theme.get(*token)).collect();
            for (screen, buffer) in draw_screens(theme).iter().enumerate() {
                let colours = painted(buffer);
                assert!(!colours.is_empty(), "{mode:?} {depth:?} screen {screen}");
                for colour in colours {
                    assert!(
                        tokens.contains(&colour),
                        "{mode:?} {depth:?} screen {screen}: {colour:?} is not a token"
                    );
                }
            }
        }
    }
}

#[test]
fn with_no_color_the_screens_paint_nothing() {
    let theme = Theme::new(Mode::Dark, Depth::None, DiffPalette::Standard);
    for (screen, buffer) in draw_screens(theme).iter().enumerate() {
        assert_eq!(painted(buffer), [], "screen {screen}");
        assert!(rows(buffer).iter().any(|row| !row.trim().is_empty()));
    }
}

/// Under `NO_COLOR` every token is the same colour, so a selected field must
/// still show a long stored value from its head; only a live edit shows its
/// tail (next to the caret) behind an ellipsis.
#[test]
fn with_no_color_only_a_live_edit_shows_the_tail_of_a_long_value() {
    use crossterm::event::{KeyCode, KeyEvent};
    let endpoint = format!("https://head.example/{}/tail", "x".repeat(120));
    let mut cfg = Config::default();
    cfg.telemetry.endpoint = Some(endpoint);
    let cfg = std::sync::Arc::new(cfg);
    let mut global = std::sync::Arc::clone(&cfg);
    let writer = crate::config_writer::ConfigWriter::test_sink();
    let mut panel = TelemetryPanel::new();
    let mut press = |panel: &mut TelemetryPanel, code| {
        panel.handle_key(KeyEvent::from(code), &mut cfg.clone(), &mut global, &writer);
    };
    press(&mut panel, KeyCode::Down);
    press(&mut panel, KeyCode::Down);
    let theme = Theme::new(Mode::Dark, Depth::None, DiffPalette::Standard);
    let endpoint_row = |panel: &TelemetryPanel| {
        let lines = with_theme(theme, || {
            draw(|frame, area| panel.render(frame, area, &cfg))
        });
        lines
            .into_iter()
            .find(|line| line.contains("Endpoint"))
            .unwrap()
    };
    let selected = endpoint_row(&panel);
    assert!(
        selected.contains("Endpoint          https://head.example/"),
        "{selected}"
    );
    assert!(!selected.contains("/tail"), "{selected}");
    press(&mut panel, KeyCode::Enter);
    let editing = endpoint_row(&panel);
    assert!(editing.contains("Endpoint          …"), "{editing}");
    assert!(editing.ends_with("x/tail"), "{editing}");
}

/// Settings labels read the one way (spec §8): sentence case, no colon, no
/// snake case; an unset value says `not set` or `default`, never `(unset)`.
#[test]
fn settings_rows_use_the_label_style_and_the_empty_value_words() {
    for label in super::telemetry::LABELS
        .iter()
        .chain(super::browser::LABELS.iter())
    {
        assert!(crate::format::is_label(label), "{label}");
    }
    let cfg = Config::default();
    let telemetry = draw(|frame, area| TelemetryPanel::new().render(frame, area, &cfg));
    let endpoint = telemetry
        .iter()
        .find(|row| row.contains("Endpoint"))
        .unwrap();
    assert!(
        endpoint.ends_with("Endpoint          not set"),
        "{endpoint}"
    );
    let browser = draw(|frame, area| {
        BrowserPanel::new(capability_browser::register()).render(frame, area, &cfg);
    });
    let text = browser.join("\n");
    assert!(text.contains("Window size   default"), "{text}");
    assert!(
        text.contains("Chrome path   auto-detect  default"),
        "{text}"
    );
    assert!(
        !text.contains("(unset") && !text.contains("(default"),
        "{text}"
    );
}

/// A choose-one list marks the chosen option `●`, the others `○`, and the
/// focused row `›`: one glyph, one meaning (spec §5).
#[test]
fn a_choose_one_list_marks_chosen_other_and_focused_rows() {
    let cfg = Config::default();
    let panel = super::PermissionsPanel::new("auto");
    let rows = draw(|frame, area| panel.render(frame, area, &cfg));
    let row = |mode: &str| {
        rows.iter()
            .find(|row| {
                row.trim_start_matches(['›', '●', '○', ' '])
                    .starts_with(mode)
            })
            .unwrap_or_else(|| panic!("{mode}: {rows:?}"))
            .clone()
    };
    assert!(row("auto").starts_with("› ● auto"), "{rows:?}");
    assert!(row("default").starts_with("  ○ default"), "{rows:?}");
    assert!(row("bypass").starts_with("  ○ bypass"), "{rows:?}");
    let text = rows.join("\n");
    assert!(!text.contains('❯'), "the prompt glyph is only the prompt");
}

/// The skills list says each skill's root and trust in words; no retired
/// checkbox or half-circle glyph stands in for them.
#[test]
fn the_skills_panel_says_trust_in_words() {
    let workspace = tempfile::tempdir().unwrap();
    let dir = workspace.path().join(".agents/skills/lint");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        "---\nname: lint\ndescription: Lints\n---\nBody\n",
    )
    .unwrap();
    let cfg = Config::default();
    let panel = super::SkillsPanel::new(
        &cfg,
        agent::config::DEFAULT_PROFILE,
        std::sync::Arc::from(vec![workspace.path().to_path_buf()]),
    );
    let rows = draw(|frame, area| panel.render(frame, area, &cfg));
    let row = rows.iter().find(|row| row.contains("lint")).unwrap();
    assert!(
        row.contains("project") && row.contains("untrusted"),
        "{row}"
    );
    assert!(row.starts_with("› lint"), "{row}");
    assert!(!row.contains(['☑', '☐', '◐', '●']), "{row}");
}

#[test]
fn the_mcp_panel_lists_servers_or_says_there_are_none() {
    let cfg = Config::default();
    let panel = McpPanel::new(capability_mcp::register());
    let lines = draw(|frame, area| panel.render(frame, area, &cfg));
    assert!(!lines.is_empty(), "the panel draws even without servers");
    let text = lines.join("\n").to_lowercase();
    assert!(text.contains("server") || text.contains("mcp"), "{text}");
    assert!(
        lines.last().is_some_and(|hints| hints.contains("esc")),
        "{lines:?}"
    );
}

/// Until the input's own hint row is drawn (roadmap PR 5), `/help` is where
/// the keys that changed are named: `ctrl+u` clears, `esc` never does.
#[test]
fn the_help_panels_input_section_names_the_clear_and_esc_keys() {
    let cfg = Config::default();
    // No commands: the input section is the only one.
    let panel = super::HelpPanel::new(Vec::new());
    let lines = draw(|frame, area| panel.render(frame, area, &cfg, &cfg));
    let row = |key: &str| {
        lines
            .iter()
            .find(|line| line.split_whitespace().next() == Some(key))
            .cloned()
            .unwrap_or_else(|| panic!("no {key} row: {lines:#?}"))
    };
    assert!(row("ctrl+u").contains("clear the input"), "{lines:#?}");
    assert!(row("esc").contains("stop a running turn"), "{lines:#?}");
    assert!(row("?").contains("open this help"), "{lines:#?}");
    assert!(row("ctrl+c").contains("stop a running turn"), "{lines:#?}");
}

// ── hint rows, drawn from the keymap (design spec §6, §9.2) ──

fn live_app() -> crate::app::App {
    crate::app::App::new(
        Some("openai:gpt".parse().unwrap()),
        std::sync::Arc::new(Config::default()),
        std::sync::Arc::new(Config::default()),
        None,
        Vec::new(),
    )
}

/// The live area of `app` at `width`, sized as the run loop sizes it.
fn draw_live_area(app: &mut crate::app::App, width: u16) -> Vec<String> {
    let active = crate::tui::active::active_lines(app, width as usize).len();
    let height = crate::tui::compute_chrome(
        app,
        crate::tui::input::visual_row_count(app, width),
        u16::try_from(active).unwrap_or(u16::MAX),
    )
    .total;
    draw_sized(width, height, |frame, _| crate::tui::render(app, frame))
}

fn line_text(line: &ratatui::text::Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

/// A panel's last row is its keymap's hint row, in list and in edit state.
#[test]
fn a_panels_hint_row_is_its_keymap() {
    let cfg = Config::default();
    let panel = super::PermissionsPanel::new("default");
    let lines = draw(|frame, area| panel.render(frame, area, &cfg));
    assert_eq!(
        lines.last().map(|row| row.trim()),
        Some(
            "↑↓/home/end move  ·  enter/space use for this session  ·  \
             s save as default  ·  esc/← close"
        )
    );
    assert_eq!(
        lines.last().map(|row| row.trim().to_string()),
        Some(line_text(&panel.keymap().hint_line(98)))
    );

    use crossterm::event::{KeyCode, KeyEvent};
    let shared = std::sync::Arc::new(Config::default());
    let mut global = std::sync::Arc::clone(&shared);
    let writer = crate::config_writer::ConfigWriter::test_sink();
    let mut panel = TelemetryPanel::new();
    for code in [KeyCode::Down, KeyCode::Down, KeyCode::Enter] {
        panel.handle_key(
            KeyEvent::from(code),
            &mut shared.clone(),
            &mut global,
            &writer,
        );
    }
    let lines = draw(|frame, area| panel.render(frame, area, &cfg));
    assert_eq!(
        lines.last().map(|row| row.trim()),
        Some("enter save the field  ·  esc cancel the edit")
    );
}

/// The `@` picker's keys, at full and narrow width: the way out and the
/// first key stay when the row is too wide.
#[test]
fn the_file_pickers_hint_row_is_its_keymap() {
    let mut app = live_app();
    app.composer.fp_entries = ["src/", "src/main.rs"]
        .into_iter()
        .map(|path| crate::file_picker::FileEntry {
            rel_path: path.trim_end_matches('/').to_string(),
            name: path.to_string(),
            is_dir: path.ends_with('/'),
        })
        .collect();
    let draw_picker = |width| {
        draw_sized(width, 3, |frame, area| {
            crate::tui::file_picker_overlay::render_file_picker(&app, frame, area);
        })
    };
    assert_eq!(
        draw_picker(120).last().map(String::as_str),
        Some("  ↑↓ move  ·  tab insert  ·  enter insert and keep typing  ·  esc close")
    );
    assert_eq!(
        draw_picker(50).last().map(String::as_str),
        Some("  ↑↓ move  ·  tab insert  ·  esc close")
    );
}

/// The approval's row and the live line's stop key come from the keymap:
/// while a question waits, `esc` answers it, so the live line does not
/// offer `esc stop`; once answered, it does.
#[test]
fn the_approval_row_and_the_live_line_show_what_esc_does() {
    for width in [120, 80] {
        let mut app = live_app();
        app.start_stream();
        app.turn.approval_prompt = Some(crate::app::ApprovalPrompt {
            approval_id: 1,
            tool_name: "bash".to_string(),
            args: serde_json::json!({ "command": "cargo test" }),
        });
        let rows = draw_live_area(&mut app, width);
        assert!(
            rows.iter()
                .any(|row| row == "  y allow  ·  n deny  ·  enter allow  ·  esc deny"),
            "{width}: {rows:#?}"
        );
        let working = rows.iter().find(|row| row.contains("Working")).unwrap();
        assert!(!working.contains("esc"), "{width}: {working}");

        app.turn.approval_prompt = None;
        let rows = draw_live_area(&mut app, width);
        let working = rows.iter().find(|row| row.contains("Working")).unwrap();
        assert!(working.ends_with("· esc stop)"), "{width}: {working}");
        assert!(!rows.iter().any(|row| row.contains("allow")), "{rows:#?}");
    }
}
