//! The panels, the live area and the transcript drawn into a buffer and read
//! back as text: the rows, labels and states a user sees, at the size the
//! panel asks for.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use agent::config::DiffPalette;
use agent::field::Edit;
use agent::Config;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

use super::sheet::SheetOwner;
use super::{CapabilitiesSheet, LogsSheet, McpSheet};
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

/// A sheet row without the box's side borders: what lies between the `│`s.
fn inside(row: &str) -> String {
    let row = row.strip_prefix('│').unwrap_or(row);
    row.strip_suffix('│').unwrap_or(row).to_string()
}

/// Settings › Logs on its telemetry rows, as `/telemetry` opens it.
fn telemetry_sheet(cfg: &Config) -> LogsSheet {
    let mut logs = LogsSheet::new(cfg);
    logs.sheet_mut()
        .set_focus(agent::settings_fields::logs::TELEMETRY_ENABLED.id);
    logs
}

/// The terminal's screen (`size`) after the run loop's tail: the rows
/// `printed` into scrollback, oldest first, with the live area (`live`, and
/// the cursor it leaves) right under them. The live area floats under the
/// last printed row until the rows fill the screen; then it sits at the
/// bottom and the oldest rows scroll off the top, as a terminal's own
/// scrollback does. The golden screens and `just screenshots` both draw this.
pub(crate) fn compose(
    printed: &[ratatui::text::Line<'static>],
    live: &Buffer,
    cursor: Option<ratatui::layout::Position>,
    size: ratatui::layout::Size,
) -> (Buffer, Option<ratatui::layout::Position>) {
    let rows = live.area.height.min(size.height);
    let room = size.height - rows;
    let top = u16::try_from(printed.len()).unwrap_or(u16::MAX).min(room);
    let first = printed.len() - usize::from(top);
    let mut screen = Buffer::empty(Rect::new(0, 0, size.width, size.height));
    for (y, row) in (0..).zip(&printed[first..]) {
        screen.set_line(0, y, row, size.width);
    }
    for y in 0..rows {
        for x in 0..size.width.min(live.area.width) {
            screen[(x, top + y)] = live[(x, y)].clone();
        }
    }
    let cursor = cursor.map(|at| ratatui::layout::Position::new(at.x, at.y + top));
    (screen, cursor)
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
    let panel = telemetry_sheet(&cfg);
    let text = draw(|frame, area| panel.sheet().render(frame, area, true)).join("\n");
    assert!(text.contains("Export spans"), "{text}");
    assert!(text.to_lowercase().contains("endpoint"), "{text}");
    assert!(text.to_lowercase().contains("experiment"), "{text}");
}

#[test]
fn the_logs_sheet_lists_the_switch_and_every_level() {
    let panel = LogsSheet::new(&Config::default());
    let text = draw(|frame, area| panel.sheet().render(frame, area, true))
        .join("\n")
        .to_lowercase();
    for level in ["error", "warn", "info", "debug", "trace"] {
        assert!(text.contains(level), "missing {level}: {text}");
    }
    assert!(
        text.contains("│  ›   logging  "),
        "opens on the switch: {text}"
    );
    assert!(text.contains("\n│ level  "), "the levels' group: {text}");
}

#[test]
fn the_capabilities_panel_says_when_the_registry_is_empty() {
    // Capabilities live in the registry `main` fills; an empty one has none,
    // and the panel must say so rather than draw an empty list.
    let cfg = Config::default();
    let panel = CapabilitiesSheet::new(&cfg, std::sync::Arc::default());
    let lines = draw(|frame, area| panel.sheet().render(frame, area, true));
    assert!(
        lines
            .iter()
            .any(|line| inside(line).trim() == "nothing to show"),
        "{lines:?}"
    );
    assert!(
        lines.iter().any(|line| inside(line).trim() == "esc close"),
        "{lines:?}"
    );
}

/// The real registry: lulu ships no web search, so the Capabilities tab has
/// no web search row and no provider's name (the choices are plugins, on
/// Integrations, `settings_tests.rs`).
#[test]
fn the_capabilities_panel_has_no_web_search_row() {
    let cfg = Config::default();
    let registry = crate::registration::capability_registry(
        capability_memory::register(),
        capability_mcp::register(),
    );
    let panel = CapabilitiesSheet::new(&cfg, std::sync::Arc::new(registry));
    let rows = draw_sized(110, 40, |frame, area| {
        panel.sheet().render(frame, area, true);
    });
    assert!(
        rows.iter().any(|row| row.contains("web fetch")),
        "{rows:#?}"
    );
    for absent in [
        "web search",
        "DuckDuckGo",
        "Exa",
        "Tavily",
        "LangSearch",
        "●",
        "○",
    ] {
        assert!(!rows.iter().any(|row| row.contains(absent)), "{rows:#?}");
    }
}

/// The Capabilities tab as the settings mockup groups it: `Core`,
/// `Context`, `Tools`, `Search and web`, one blank row between them, each
/// capability under its own short name and one-line description
/// (`Capability::display_name`, `description`, `group`), never a name made
/// from its crate id (`Io local`, `Mcp`); web search one toggle, and the
/// `locked` rows as they were.
#[test]
fn the_capabilities_tab_groups_capabilities_under_their_own_names() {
    let registry = crate::registration::capability_registry(
        capability_memory::register(),
        capability_mcp::register(),
    );
    let panel = CapabilitiesSheet::new(&Config::default(), std::sync::Arc::new(registry));
    let rows = draw_sized(110, 40, |frame, area| {
        panel.sheet().render(frame, area, true);
    });
    let inner: Vec<String> = rows
        .iter()
        .map(|row| inside(row).trim_end().to_string())
        .collect();
    // The label column is the widest label (`workspace context`) and two
    // cells; the value ends a cell before the content's edge (106 cells).
    let row = |focused: bool, label: &str, description: &str, value: &str| {
        let lead = if focused { " › " } else { "   " };
        let left = format!(" {lead}{label:<19}{description}");
        let used = left.chars().count() + value.chars().count();
        format!("{left}{}{value}", " ".repeat(106 - used))
    };
    let heading = |name: &str| format!(" {name}");
    let expected = [
        heading("Core"),
        // io and memory are locked, and their settings open (`▸`): the
        // sandbox's switches and the memory backend.
        row(true, "io", "Files and shell", "locked ▸"),
        row(false, "permission", "Approval gate", "locked"),
        row(false, "sanitizer", "Cleans tool output and answers", "on"),
        row(
            false,
            "redaction",
            "Scrubs secrets from tool output",
            "locked",
        ),
        row(
            false,
            "grounding",
            "Checks answers against what the tools saw",
            "locked",
        ),
        String::new(),
        heading("Context"),
        row(
            false,
            "compaction",
            "Summarises older turns near the context limit",
            "on",
        ),
        row(
            false,
            "workspace context",
            "Date, session, folder, branch, guides per request",
            "on ▸",
        ),
        row(
            false,
            "memory",
            "Sessions, transcripts and recall",
            "locked ▸",
        ),
        String::new(),
        heading("Tools"),
        row(false, "code", "Structural code search", "on"),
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
        heading("Search and web"),
        row(false, "web fetch", "Reads pages the model links to", "on"),
    ];
    // The title, a blank row, the filter and its rule, a blank row.
    assert_eq!(inner[3], " filter  type to narrow the list", "{inner:#?}");
    assert_eq!(inner[5], "", "{inner:#?}");
    assert_eq!(inner[6..6 + expected.len()], expected, "{inner:#?}");
    for id_name in ["Io local", "Io", "Mcp", "Web fetch direct", "Tool-search"] {
        assert!(
            !inner
                .iter()
                .any(|row| row.contains(&format!(" {id_name} "))),
            "{id_name}: {inner:#?}"
        );
    }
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

/// The panels, the status bar and the live area, drawn with `theme`.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn draw_screens(theme: Theme) -> Vec<Buffer> {
    let cfg = Config::default();
    let mut app = crate::app::App::new(
        Some("openai:gpt".parse().unwrap()),
        std::sync::Arc::new(crate::app::manual_test_config()),
        std::sync::Arc::new(crate::app::manual_test_config()),
        None,
        Vec::new(),
    );
    app.turn.context_window_tokens = 100;
    app.turn.context_used_tokens = 100;
    // The live area with a command and a path typed into the input box.
    let typing = std::cell::RefCell::new(live_app());
    set_input(&mut typing.borrow_mut(), "/model x @src/main.rs");
    let area = Rect::new(0, 0, 120, 30);
    let registry = std::sync::Arc::new(crate::registration::capability_registry(
        capability_memory::register(),
        capability_mcp::register(),
    ));
    let session = agent::capabilities_core::SessionMeta {
        id: "3fa2c1".to_string(),
        timestamp: "2026-09-28T14:03:11Z".to_string(),
        model: "openai:gpt".to_string(),
        cwd: "/work".to_string(),
        turns: 3,
        title: Some("Turns end early".to_string()),
        archived: false,
        pinned: None,
    };
    let report = agent::StatusReport {
        workspace: vec![agent::StatusRow::new("git", "main")],
        model: Vec::new(),
        limits: Vec::new(),
        openai: Vec::new(),
        capabilities: Vec::new(),
        checks: Vec::new(),
        warnings: vec!["No API key.".to_string()],
    };
    let breakdown = agent::ContextBreakdown {
        window_tokens: 100_000,
        used_tokens: 50_000,
        segments: Vec::new(),
        plan: agent::capabilities_core::budget::WindowPlan::new(100_000),
        detail: agent::ContextDetail::default(),
    };
    // The question card: an edit's approval with its diff, and a
    // confirmation.
    let workspace = tempfile::TempDir::new().unwrap();
    std::fs::write(workspace.path().join("a.rs"), "fn a() {\n    1\n}\n").unwrap();
    let approving = std::cell::RefCell::new(live_app());
    approving.borrow_mut().turn.approval_prompt = Some(crate::app::ApprovalPrompt::new(
        1,
        "edit".to_string(),
        serde_json::json!({ "path": "a.rs", "old_str": "    1\n", "new_str": "    2\n" }),
        Some("edit".to_string()),
        workspace.path(),
    ));
    let confirming = std::cell::RefCell::new(live_app());
    confirming.borrow_mut().confirmation = Some(crate::app::Confirmation {
        question: "Delete session 3fa2c1".to_string(),
        detail: "Turns end early".to_string(),
        action: crate::app::question::Confirmed::DeleteSession("3fa2c1".to_string()),
    });
    // The `/` palette over `/mo`, the `ctrl+k` palette, and the file picker.
    let slash = std::cell::RefCell::new(live_app());
    set_input(&mut slash.borrow_mut(), "/mo");
    let mut everything = live_app();
    everything.open_palette(std::slice::from_ref(&session));
    let picking = std::cell::RefCell::new(live_app());
    {
        let mut picking = picking.borrow_mut();
        set_input(&mut picking, "@src/");
        picking.composer.picker = agent::file_picker::Picker::listing(
            "src/",
            [("src/tui", true), ("src/main.rs", false)]
                .into_iter()
                .map(|(path, is_dir)| agent::file_picker::FileEntry {
                    rel_path: path.to_string(),
                    name: path.trim_start_matches("src/").to_string(),
                    is_dir,
                    len: 0,
                })
                .collect(),
        );
    }
    // The detail view on the mockup's edit, and searching it.
    let detail = std::cell::RefCell::new(detail_tests::detail_app());
    let searching = std::cell::RefCell::new(detail_tests::detail_app());
    {
        let mut searching = searching.borrow_mut();
        searching.open_detail_search();
        for ch in "timeout".chars() {
            searching.type_detail_search(Edit::Insert(ch));
        }
    }
    let screens: [Screen<'_>; 23] = [
        Box::new(|frame, _| crate::tui::detail::render(&mut detail.borrow_mut(), frame)),
        Box::new(|frame, _| crate::tui::detail::render(&mut searching.borrow_mut(), frame)),
        Box::new(|frame, _| crate::tui::render(&mut slash.borrow_mut(), frame)),
        Box::new(|frame, area| everything.panel.render(frame, area, true)),
        Box::new(|frame, _| crate::tui::render(&mut picking.borrow_mut(), frame)),
        Box::new(|frame, area| {
            let lines = crate::runtime::welcome::Welcome::sample().lines(usize::from(area.width));
            frame.render_widget(ratatui::widgets::Paragraph::new(lines), area);
        }),
        Box::new(|frame, area| telemetry_sheet(&cfg).sheet().render(frame, area, true)),
        Box::new(|frame, area| LogsSheet::new(&cfg).sheet().render(frame, area, true)),
        Box::new(|frame, area| {
            CapabilitiesSheet::new(&cfg, std::sync::Arc::default())
                .sheet()
                .render(frame, area, true);
        }),
        // The list sheets, and a sub-screen editing a value.
        Box::new(|frame, area| {
            let mut sheet =
                CapabilitiesSheet::opened(&cfg, std::sync::Arc::clone(&registry), "io-local");
            sheet.sheet_mut().set_focus("set:io-local/sandbox");
            sheet
                .sheet_mut()
                .handle_key(crossterm::event::KeyEvent::from(
                    crossterm::event::KeyCode::Enter,
                ));
            sheet.sheet().render(frame, area, true);
        }),
        Box::new(|frame, area| {
            let mut sheet = super::SessionsSheet::new(vec![session.clone()]);
            sheet
                .sheet_mut()
                .handle_key(crossterm::event::KeyEvent::new(
                    crossterm::event::KeyCode::Char('d'),
                    crossterm::event::KeyModifiers::CONTROL,
                ));
            sheet.sheet().render(frame, area, true);
        }),
        Box::new(|frame, area| {
            super::StatusSheet::new(report.clone())
                .sheet()
                .render(frame, area, true);
        }),
        Box::new(|frame, area| {
            super::ContextSheet::new("openai:gpt".to_string(), &breakdown)
                .sheet()
                .render(frame, area, true);
        }),
        Box::new(|frame, area| {
            super::KeysSheet::new(&[]).sheet().render(frame, area, true);
        }),
        Box::new(|frame, area| {
            let workspace = std::env::temp_dir();
            super::SkillsSheet::new(
                &cfg,
                agent::config::DEFAULT_PROFILE,
                std::sync::Arc::from(vec![workspace]),
            )
            .sheet()
            .render(frame, area, true);
        }),
        Box::new(|frame, area| {
            McpSheet::new(capability_mcp::register(), &cfg)
                .sheet()
                .render(frame, area, true);
        }),
        // The form sheets: an MCP server's form editing a field, the model
        // list (a failed provider's list in `err`) and its provider details.
        Box::new(|frame, area| {
            let mut mcp = form_sheet_tests::mcp_with_server();
            mcp.sheet_mut().set_focus("startup");
            mcp.sheet_mut().handle_key(crossterm::event::KeyEvent::from(
                crossterm::event::KeyCode::Enter,
            ));
            mcp.sheet().render(frame, area, true);
        }),
        Box::new(|frame, area| {
            form_sheet_tests::model_sheet()
                .sheet()
                .render(frame, area, true);
        }),
        Box::new(|frame, area| {
            let mut model = form_sheet_tests::model_sheet();
            model.fail(
                &agent::ProviderName::openai(),
                "No API key: ctrl+e to add one.",
                &form_sheet_tests::model_cfg(),
            );
            model.sheet().render(frame, area, true);
        }),
        Box::new(|frame, area| {
            let row = Rect::new(area.x, area.y, area.width, 1);
            crate::tui::status::render_status_bar(&app, frame, row);
        }),
        Box::new(|frame, _| crate::tui::render(&mut typing.borrow_mut(), frame)),
        Box::new(|frame, _| crate::tui::render(&mut approving.borrow_mut(), frame)),
        Box::new(|frame, _| crate::tui::render(&mut confirming.borrow_mut(), frame)),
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
    let writer = agent::config_writer::ConfigWriter::test_sink();
    let mut panel = telemetry_sheet(&cfg);
    let mut press = |panel: &mut LogsSheet, code| {
        SheetOwner::handle_key(
            panel,
            KeyEvent::from(code),
            &mut cfg.clone(),
            &mut global,
            &writer,
        );
    };
    press(&mut panel, KeyCode::Down);
    press(&mut panel, KeyCode::Down);
    let theme = Theme::new(Mode::Dark, Depth::None, DiffPalette::Standard);
    let endpoint_row = |panel: &LogsSheet| {
        let lines = with_theme(theme, || {
            draw(|frame, area| panel.sheet().render(frame, area, true))
        });
        lines
            .into_iter()
            .map(|line| inside(&line))
            .find(|line| line.contains("Endpoint"))
            .unwrap()
    };
    // The label stays whole; the value shows its head and loses its end.
    let selected = endpoint_row(&panel);
    assert!(
        selected.starts_with("  ›   Endpoint           https://head.example/xxx"),
        "{selected}"
    );
    assert!(selected.ends_with("x…  "), "{selected}");
    assert!(!selected.contains("/tail"), "{selected}");
    press(&mut panel, KeyCode::Enter);
    let editing = endpoint_row(&panel);
    assert!(
        editing.starts_with("  ›   Endpoint          …"),
        "{editing}"
    );
    assert!(editing.trim_end().ends_with("x/tail"), "{editing}");
}

/// Settings labels read the one way (spec §8): sentence case, no colon, no
/// snake case; an unset value says `not set` or `default`, never `(unset)`.
#[test]
fn settings_rows_use_the_label_style_and_the_empty_value_words() {
    let cfg = Config::default();
    // Every setting and action row the sheet draws. A choice's options
    // are values (the log levels `off`, `debug`), not labels.
    let telemetry = telemetry_sheet(&cfg);
    for row in telemetry
        .sheet()
        .rows()
        .iter()
        .filter(|row| !matches!(row.kind, super::sheet::RowKind::Choice { .. }))
    {
        assert!(crate::format::is_label(&row.label), "{}", row.label);
    }
    let value_of = |rows: &[String], label: &str| {
        rows.iter()
            .map(|row| inside(row))
            .find(|row| row.contains(label))
            .map_or_else(
                || panic!("no {label}: {rows:#?}"),
                |row| row.trim_end().to_string(),
            )
    };
    let telemetry = draw(|frame, area| telemetry_sheet(&cfg).sheet().render(frame, area, true));
    assert!(value_of(&telemetry, "Endpoint").ends_with(" not set"));
    let text = telemetry.join("\n");
    assert!(
        !text.contains("(unset") && !text.contains("(default"),
        "{text}"
    );
}

/// A choose-one list marks the chosen option `●`, the others `○`, and the
/// focused row `›`: one glyph, one meaning (spec §5).
#[test]
fn a_choose_one_list_marks_chosen_other_and_focused_rows() {
    let panel = super::PermissionsSheet::new(capability_permission::Mode::Auto);
    let rows = draw(|frame, area| panel.sheet().render(frame, area, true));
    let row = |mode: &str| {
        rows.iter()
            .map(|row| inside(row))
            .find(|row| {
                row.trim_start_matches(['›', '●', '○', ' '])
                    .starts_with(mode)
            })
            .unwrap_or_else(|| panic!("{mode}: {rows:?}"))
    };
    assert!(row("Auto").starts_with("  › ● Auto"), "{rows:?}");
    assert!(row("Manual").starts_with("    ○ Manual"), "{rows:?}");
    assert!(row("Bypass").starts_with("    ○ Bypass"), "{rows:?}");
    let text = rows.join("\n");
    assert!(!text.contains('❯'), "the prompt glyph is only the prompt");
}

/// Without servers the MCP sheet lists only its actions.
#[test]
fn the_mcp_panel_lists_servers_or_says_there_are_none() {
    let cfg = Config::default();
    let panel = McpSheet::new(capability_mcp::register(), &cfg);
    let height = panel.sheet().height();
    let lines = draw_sized(100, height, |frame, area| {
        panel.sheet().render(frame, area, true);
    });
    let rows: Vec<String> = lines
        .iter()
        .map(|line| inside(line).trim().to_string())
        .collect();
    assert!(
        rows[1].starts_with("MCP servers   saved to ~/.lulu/config.yaml"),
        "{rows:#?}"
    );
    let first = rows.iter().position(|row| row == "› Add stdio server");
    assert_eq!(
        first.map(|at| &rows[at..at + 4]),
        Some(
            &[
                "› Add stdio server".to_string(),
                "Add HTTP server".to_string(),
                "Reload MCP config".to_string(),
                "Disconnect all MCP".to_string(),
            ][..]
        ),
        "{rows:#?}"
    );
    assert_eq!(
        rows[rows.len() - 2],
        "↑↓ move  ·  enter run  ·  esc close",
        "{rows:#?}"
    );
}

// ── hint rows, drawn from the keymap (design spec §6, §9.2) ──

fn live_app() -> crate::app::App {
    crate::app::App::new(
        Some("openai:gpt".parse().unwrap()),
        std::sync::Arc::new(crate::app::manual_test_config()),
        std::sync::Arc::new(crate::app::manual_test_config()),
        None,
        Vec::new(),
    )
}

/// The live area of `app` at `width`, sized as the run loop sizes it.
fn draw_live_area(app: &mut crate::app::App, width: u16) -> Vec<String> {
    rows(&live_area_buffer(app, width))
}

/// The live area's buffer, `width` wide and as tall as the run loop sizes it.
fn live_area_buffer(app: &mut crate::app::App, width: u16) -> Buffer {
    live_area(app, width).0
}

/// The live area's buffer and where it leaves the terminal's cursor (`None`:
/// hidden).
fn live_area(app: &mut crate::app::App, width: u16) -> (Buffer, Option<ratatui::layout::Position>) {
    let height = live_area_height(app, width);
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
    let cursor = {
        let mut frame = Frame::for_test(&mut buffer);
        crate::tui::render(app, &mut frame);
        frame.cursor_position()
    };
    (buffer, cursor)
}

/// The rows the run loop sizes the live area of `app` to at `width`.
fn live_area_height(app: &mut crate::app::App, width: u16) -> u16 {
    crate::events::viewport::desired_chrome_height(app, width)
}

fn line_text(line: &ratatui::text::Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

/// A sheet shows its keymap: the way out on the title row, every key on
/// its hint row, the last row inside the box; a form editing a field shows
/// the field editor's keys (§9.12).
#[test]
fn a_panels_hint_row_is_its_keymap() {
    let cfg = Config::default();
    let panel = super::PermissionsSheet::new(capability_permission::Mode::Manual);
    let lines = draw(|frame, area| panel.sheet().render(frame, area, true));
    let keymap = panel.sheet().keymap();
    let hints = inside(&lines[lines.len() - 2]);
    assert_eq!(hints.trim(), "↑↓ move  ·  enter use  ·  esc close");
    assert_eq!(
        hints.trim(),
        line_text(&crate::keymap::hint_line(keymap.bindings(), 96))
    );
    // A choice is saved as the default: the title row says where, and
    // carries the way out.
    let title = inside(&lines[1]);
    assert!(
        title.starts_with(" Permissions   saved to ~/.lulu/config.yaml"),
        "{title}"
    );
    assert!(title.ends_with("esc close "), "{title}");

    use crossterm::event::{KeyCode, KeyEvent};
    let shared = std::sync::Arc::new(crate::app::manual_test_config());
    let mut global = std::sync::Arc::clone(&shared);
    let writer = agent::config_writer::ConfigWriter::test_sink();
    let mut panel = telemetry_sheet(&cfg);
    for code in [KeyCode::Down, KeyCode::Down, KeyCode::Enter] {
        SheetOwner::handle_key(
            &mut panel,
            KeyEvent::from(code),
            &mut shared.clone(),
            &mut global,
            &writer,
        );
    }
    let lines = draw(|frame, area| panel.sheet().render(frame, area, true));
    assert_eq!(
        inside(&lines[lines.len() - 2]).trim(),
        "enter save the field  ·  esc cancel the edit  ·  ctrl+u clear the field"
    );
}

/// The `@` picker's keys, at full and narrow width, on the sheet's hint
/// row (its last row inside the box): the way out and the first key stay
/// when the row is too wide.
#[test]
fn the_file_pickers_hint_row_is_its_keymap() {
    let mut app = live_app();
    app.composer.picker = agent::file_picker::Picker::listing(
        "",
        ["src/", "src/main.rs"]
            .into_iter()
            .map(|path| agent::file_picker::FileEntry {
                rel_path: path.trim_end_matches('/').to_string(),
                name: path.to_string(),
                is_dir: path.ends_with('/'),
                len: 0,
            })
            .collect(),
    );
    let draw_picker = |width| {
        let height = crate::tui::file_picker_overlay::file_picker_height(&app);
        let lines = draw_sized(width, height, |frame, area| {
            crate::tui::file_picker_overlay::render_file_picker(&app, frame, area, true);
        });
        inside(&lines[lines.len() - 2]).trim().to_string()
    };
    assert_eq!(
        draw_picker(120),
        "↑↓ move  ·  tab insert  ·  enter insert and keep typing  ·  ctrl+c clear  ·  \
         esc close"
    );
    assert_eq!(draw_picker(50), "↑↓ move  ·  tab insert  ·  esc close");
}

/// The approval's row and the live line's stop key come from the keymap:
/// while a question waits, `esc` answers it, so the live line does not
/// offer `esc stop`; once answered, it does.
#[test]
fn the_approval_row_and_the_live_line_show_what_esc_does() {
    for width in [120, 80] {
        let mut app = live_app();
        app.start_stream();
        // The call waits on the card: the live line says it runs.
        app.turn.phase = crate::app::Phase::Running;
        app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
            1,
            "bash",
            serde_json::json!({ "command": "cargo test" }),
        ));
        let rows = draw_live_area(&mut app, width);
        assert!(
            rows.iter()
                .any(|row| row == "  ↑↓ move  ·  enter choose  ·  esc deny"),
            "{width}: {rows:#?}"
        );
        let working = rows.iter().find(|row| row.contains("Running")).unwrap();
        assert!(!working.contains("esc"), "{width}: {working}");

        app.turn.approval_prompt = None;
        let rows = draw_live_area(&mut app, width);
        let working = rows.iter().find(|row| row.contains("Running")).unwrap();
        assert!(working.ends_with("· esc stop"), "{width}: {working}");
        assert!(!rows.iter().any(|row| row.contains("allow")), "{rows:#?}");
    }
}

// ── the status line and the live line (design spec §9.3, §7) ──

/// `cfg` with a key for the `openai` provider unless it sends to an address
/// of its own, so the model's provider works whatever the machine's
/// environment holds and the status row marks none (§9.3).
pub(crate) fn with_openai_key(mut cfg: Config) -> Config {
    let openai = agent::ProviderName::openai();
    if cfg.provider_base_url(&openai).is_none() {
        cfg.set_resolved_key(&openai, Some("sk-test".to_string().into()));
    }
    cfg
}

/// A session on a named model with 42% of its context used.
fn status_app() -> crate::app::App {
    let cfg = with_openai_key(crate::app::manual_test_config());
    let mut app = crate::app::App::new(
        Some("openai:nemotron-3.5-lightning".parse().unwrap()),
        std::sync::Arc::new(cfg.clone()),
        std::sync::Arc::new(cfg),
        None,
        Vec::new(),
    );
    app.turn.context_window_tokens = 100_000;
    app.turn.context_used_tokens = 42_000;
    app
}

/// Row `y` of `buffer` as text, trailing blanks dropped.
fn row_at(buffer: &Buffer, y: u16) -> String {
    (0..buffer.area.width)
        .map(|x| buffer[(x, y)].symbol().to_string())
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// The row of the status line: the last one inside the input box (§9.3),
/// above its bottom border, which is the first one under the input's prompt.
/// A sheet, the palette or the file picker takes the status line's place in
/// the box, so with one open this is the last row of its list; a short
/// terminal gives up the rule.
fn status_y(buffer: &Buffer) -> u16 {
    let prompt = (0..buffer.area.height)
        .rev()
        .find(|y| row_at(buffer, *y).starts_with("│ ❯"))
        .unwrap_or(0);
    (prompt..buffer.area.height)
        .find(|y| row_at(buffer, *y).starts_with('╰'))
        .map_or(buffer.area.height - 1, |bottom| bottom.saturating_sub(1))
}

/// The status line as text, the box's sides blank: the facts start in
/// column 2 and the meter ends two columns before the edge, as on screen.
fn status_row(buffer: &Buffer) -> String {
    blank_sides(&row_at(buffer, status_y(buffer)))
}

/// A box row with its two side borders blanked and its end trimmed.
fn blank_sides(row: &str) -> String {
    let row = row
        .strip_prefix('│')
        .map_or(row.to_string(), |rest| format!(" {rest}"));
    row.strip_suffix('│')
        .map_or(row.clone(), |rest| format!("{rest} "))
        .trim_end()
        .to_string()
}

/// The foreground of the first cell on the status line that shows `symbol`.
fn status_fg(buffer: &Buffer, symbol: &str) -> Option<Color> {
    let y = status_y(buffer);
    (0..buffer.area.width)
        .map(|x| &buffer[(x, y)])
        .find(|cell| cell.symbol() == symbol)
        .and_then(|cell| cell.style().fg)
}

/// At 120, 80 and 50 columns the status line is the row under the rule in
/// the input box: the facts its tier keeps on the left starting in column 2,
/// the slot and the meter on the right, ending two columns before the edge.
#[test]
fn the_status_line_draws_each_width_tier() {
    let mut app = status_app();
    let meter = "◑ 42%";
    for (width, facts, slot) in [
        (
            120,
            "‖ Manual   openai │ nemotron-3.5-lightning   ✻ Low   ♙ Agents",
            "? keys  ",
        ),
        (
            80,
            "‖ Manual   openai │ nemotron-3.5-lightning   ✻ Low",
            "? keys  ",
        ),
        (50, "‖ Manual   nemotron", ""),
    ] {
        let status = status_row(&live_area_buffer(&mut app, width));
        let right = format!("{slot}{meter}");
        let gap = usize::from(width) - 4 - facts.chars().count() - right.chars().count();
        assert_eq!(
            status,
            format!("  {facts}{}{right}", " ".repeat(gap)),
            "at {width}"
        );
    }
}

/// A new session's empty input offers `? keys` in the status line's slot, as
/// any other session's does, and nothing is drawn under the box: the box's
/// bottom border is the last row. (At 50 columns the minimal status line has
/// no slot.)
#[test]
fn a_new_sessions_status_line_offers_the_keys_and_nothing_is_under_the_box() {
    for width in [120, 80] {
        let mut app = status_app();
        let buffer = live_area_buffer(&mut app, width);
        let status = status_row(&buffer);
        assert!(status.ends_with("? keys  ◑ 42%"), "{width}: {status}");
        let all = rows(&buffer);
        assert!(
            all.last().is_some_and(|row| row.starts_with('╰')),
            "{width}: {all:#?}"
        );
        assert!(
            !all.iter().any(|row| row.contains("shift+tab mode")),
            "{width}: {all:#?}"
        );
    }
    let mut app = status_app();
    let status = status_row(&live_area_buffer(&mut app, 50));
    assert!(
        status.ends_with("◑ 42%") && !status.contains("keys"),
        "{status}"
    );
}

/// With a sheet, the palette or the file picker open, it takes the status
/// line's place in the input box (between the rule and the bottom border),
/// and nothing is under the box; the status line comes back when it closes.
/// A question is drawn over the box, which keeps its status line.
#[test]
fn an_open_list_takes_the_status_lines_place_in_the_box() {
    type Step = fn(&mut crate::app::App);
    // What it is, a word it shows, whether it is a list, how to open and
    // close it.
    let openings: [(&str, &str, bool, Step, Step); 5] = [
        (
            "sheet",
            "esc close",
            true,
            |app| {
                app.panel = super::ActivePanel::settings(super::PermissionsSheet::new(
                    capability_permission::Mode::Manual,
                ));
            },
            |app| app.panel = super::ActivePanel::None,
        ),
        (
            "palette",
            "/model",
            true,
            |app| {
                app.composer.input_buf = "/mo".to_string();
                app.composer.cursor_pos = 3;
            },
            |app| {
                app.composer.input_buf.clear();
                app.composer.cursor_pos = 0;
            },
        ),
        (
            "picker",
            "esc close",
            true,
            |app| {
                app.composer.picker = agent::file_picker::Picker::listing(
                    "",
                    vec![agent::file_picker::FileEntry {
                        rel_path: "src/main.rs".to_string(),
                        name: "src/main.rs".to_string(),
                        is_dir: false,
                        len: 0,
                    }],
                );
            },
            |app| app.composer.picker = agent::file_picker::Picker::default(),
        ),
        (
            "question",
            "esc deny",
            false,
            |app| {
                app.start_stream();
                app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
                    1,
                    "bash",
                    serde_json::json!({ "command": "cargo test" }),
                ));
            },
            |app| app.turn.approval_prompt = None,
        ),
        (
            "confirmation",
            "esc keep",
            false,
            |app| {
                app.confirmation = Some(crate::app::Confirmation {
                    question: "Delete session 3fa2c1".to_string(),
                    detail: String::new(),
                    action: crate::app::question::Confirmed::DeleteSession("3fa2c1".to_string()),
                });
            },
            |app| app.confirmation = None,
        ),
    ];
    let is_status = |status: &str| status.starts_with("  ‖ Manual   ") && status.ends_with("42%");
    for (what, shows, is_list, open, close) in openings {
        for width in [120, 80, 50] {
            let mut app = status_app();
            open(&mut app);
            let buffer = live_area_buffer(&mut app, width);
            let all = rows(&buffer);
            let text = all.join("\n");
            assert!(text.contains(shows), "{what} at {width}: {text}");
            // Nothing is under the box, whatever is open.
            assert!(
                all.last().is_some_and(|row| row.starts_with('╰')),
                "{what} at {width}: {text}"
            );
            let last = status_row(&buffer);
            let y = status_y(&buffer);
            assert!(
                row_at(&buffer, y + 1).starts_with('╰'),
                "{what} at {width}: {text}"
            );
            if is_list {
                // The list is between the rule and the bottom border, in the
                // status line's place.
                assert!(!is_status(&last), "{what} at {width}: {text}");
                assert!(
                    all.iter().any(|row| row.starts_with('├')),
                    "{what} at {width}: {text}"
                );
                assert!(
                    !all.iter().any(|row| row.starts_with("│ ‖ Manual")),
                    "{what} at {width}: {text}"
                );
                close(&mut app);
                let buffer = live_area_buffer(&mut app, width);
                assert!(
                    is_status(&status_row(&buffer)),
                    "{what} at {width}: {}",
                    rows(&buffer).join("\n")
                );
            } else {
                // A question is over the box, which keeps its status line:
                // the question carries its own keys, so the slot is empty.
                assert!(
                    is_status(&last) && !last.contains("keys"),
                    "{what} at {width}: {text}"
                );
                assert!(
                    row_at(&buffer, y - 1).starts_with('├'),
                    "{what} at {width}: {text}"
                );
            }
        }
    }
}

/// On a terminal too short for the chrome, the open sheet gives up rows (and
/// the rule goes) so the input's text stays on screen: the box is the input
/// row, the sheet's filter, a row and its keys, and the bottom border, with
/// no status line and nothing under the box.
#[test]
fn a_short_terminal_keeps_the_input_above_a_sheet_inside_the_box() {
    let mut app = status_app();
    app.panel = super::ActivePanel::settings(super::PermissionsSheet::new(
        capability_permission::Mode::Manual,
    ));
    let rows = draw_sized(80, 6, |frame, _| crate::tui::render(&mut app, frame));
    assert!(rows[0].starts_with('╭'), "{rows:#?}");
    assert!(rows[1].starts_with("│ ❯"), "{rows:#?}");
    assert!(rows[2].starts_with("│ filter"), "{rows:#?}");
    assert!(rows[4].contains("esc close"), "{rows:#?}");
    assert!(rows[5].starts_with('╰'), "{rows:#?}");
    assert!(
        !rows.iter().any(|row| row.contains("‖ Manual   ")),
        "no status line while the sheet is open: {rows:#?}"
    );
    // The status line is back once the sheet closes.
    app.panel = super::ActivePanel::None;
    let rows = draw_sized(80, 6, |frame, _| crate::tui::render(&mut app, frame));
    assert!(
        rows.iter().any(|row| row.starts_with("│ ‖ Manual")),
        "{rows:#?}"
    );
}

/// A new session's input is the box and nothing else: its text, a rule and
/// its status line, and the first key typed changes none of that. One row
/// short, the rule gives up its row before the input or the status line.
#[test]
fn a_new_sessions_chrome_is_the_box_and_a_short_terminal_drops_its_rule_first() {
    let mut app = status_app();
    let whole = |rows: &[String]| {
        assert!(rows[0].starts_with('╭'), "{rows:#?}");
        assert!(rows[1].starts_with("│ ❯"), "{rows:#?}");
        assert!(rows[2].starts_with('├'), "{rows:#?}");
        assert!(rows[3].starts_with("│ ‖ Manual"), "{rows:#?}");
        assert!(rows[4].starts_with('╰'), "{rows:#?}");
        assert_eq!(rows.len(), 5, "{rows:#?}");
    };
    let before = draw_live_area(&mut app, 120);
    whole(&before);
    set_input(&mut app, "h");
    let after = draw_live_area(&mut app, 120);
    whole(&after);

    let mut app = status_app();
    let height = live_area_height(&mut app, 80) - 1;
    let rows = draw_sized(80, height, |frame, _| crate::tui::render(&mut app, frame));
    assert!(rows[0].starts_with('╭'), "{rows:#?}");
    assert!(rows[1].starts_with("│ ❯"), "{rows:#?}");
    assert!(rows[2].starts_with("│ ‖ Manual"), "{rows:#?}");
    assert!(rows[2].contains("? keys  ◑ 42%"), "{rows:#?}");
    assert!(rows[3].starts_with('╰'), "{rows:#?}");
    assert_eq!(rows.len(), 4, "{rows:#?}");
}

/// The status line's mode is its glyph and its word, every cell of both in
/// the mode's own token (`‖ Manual`, `ϟ Auto`, `» Bypass`), at 120, 80 and
/// 50 columns; the meter turns `warn` at 80%: in dark and light.
#[test]
fn each_mode_draws_in_its_own_token_and_a_full_context_shows_warn() {
    for theme in [
        Theme::default(),
        Theme::new(Mode::Light, Depth::TrueColor, DiffPalette::Standard),
    ] {
        with_theme(theme, || {
            let mut app = status_app();
            app.session_id = Some("s-1".to_string());
            for (mode, glyph, token) in [
                ("Manual", "‖", theme.mode_manual),
                ("Auto", "ϟ", theme.mode_auto),
                ("Bypass", "»", theme.mode_bypass),
            ] {
                app.session_setting_changed("s-1", "mode", mode);
                for width in [120, 80, 50] {
                    let buffer = live_area_buffer(&mut app, width);
                    let row = status_row(&buffer);
                    assert!(row.starts_with(&format!("  {glyph} {mode}   ")), "{row}");
                    let y = status_y(&buffer);
                    for x in 2..4 + u16::try_from(mode.len()).unwrap() {
                        assert_eq!(buffer[(x, y)].fg, token, "{mode} at {width}, column {x}");
                    }
                }
            }
            let buffer = live_area_buffer(&mut app, 120);
            assert_eq!(status_fg(&buffer, "◑"), Some(theme.accent));
            app.turn.context_used_tokens = 80_000;
            let buffer = live_area_buffer(&mut app, 120);
            assert!(status_row(&buffer).ends_with("◕ 80%"));
            assert_eq!(status_fg(&buffer, "◕"), Some(theme.warn));
        });
    }
}

/// Under `NO_COLOR` nothing is painted, and the three modes still read
/// apart by their glyphs alone, at every width.
#[test]
fn without_colour_each_mode_keeps_its_own_glyph() {
    let theme = Theme::new(Mode::Dark, Depth::None, DiffPalette::Standard);
    with_theme(theme, || {
        let mut app = status_app();
        app.session_id = Some("s-1".to_string());
        for width in [120, 80, 50] {
            let mut glyphs = Vec::new();
            for mode in ["manual", "auto", "bypass"] {
                app.session_setting_changed("s-1", "mode", mode);
                let buffer = live_area_buffer(&mut app, width);
                let y = status_y(&buffer);
                let icon = &buffer[(2, y)];
                assert_eq!(icon.fg, Color::Reset, "{mode} at {width}");
                glyphs.push(icon.symbol().to_string());
            }
            assert_eq!(glyphs, ["‖", "ϟ", "»"], "at {width}");
        }
    });
}

/// While a turn runs, the live line sits above the input:
/// `⠋ Writing  0s · 3.1k tokens · esc stop`, the word in bold `accent`.
#[test]
fn the_live_line_shows_time_tokens_and_the_stop_key() {
    let mut app = status_app();
    app.start_stream();
    app.turn.stream_out_tokens = 3_150;
    app.turn.phase = crate::app::Phase::Writing;
    app.rest_the_light();
    for width in [120, 80, 50] {
        let buffer = live_area_buffer(&mut app, width);
        let y = (0..buffer.area.height)
            .find(|y| row_at(&buffer, *y).contains("Writing"))
            .unwrap_or_else(|| panic!("{:#?}", rows(&buffer)));
        let live = row_at(&buffer, y);
        assert!(live.contains(" Writing  "), "{width}: {live}");
        assert!(
            live.ends_with("s · 3.1k tokens · esc stop"),
            "{width}: {live}"
        );
        let label = (0..width)
            .map(|x| &buffer[(x, y)])
            .find(|cell| cell.symbol() == "W")
            .unwrap();
        assert_eq!(label.style().fg, Some(crate::theme::theme().accent));
        assert!(label
            .style()
            .add_modifier
            .contains(ratatui::style::Modifier::BOLD));
        assert!(status_row(&buffer).starts_with("  ‖ Manual"));
    }
}

/// The cells of `word` on the live line, by column.
fn word_cells(buffer: &Buffer, word: &str) -> Vec<ratatui::buffer::Cell> {
    let want: Vec<String> = word.chars().map(String::from).collect();
    for y in 0..buffer.area.height {
        let row: Vec<&ratatui::buffer::Cell> =
            (0..buffer.area.width).map(|x| &buffer[(x, y)]).collect();
        if let Some(x) = (0..row.len()).find(|x| {
            row[*x..].len() >= want.len()
                && row[*x..*x + want.len()]
                    .iter()
                    .zip(&want)
                    .all(|(cell, ch)| cell.symbol() == ch)
        }) {
            return row[x..x + want.len()]
                .iter()
                .map(|cell| (*cell).clone())
                .collect();
        }
    }
    panic!("no {word:?}:\n{:#?}", rows(buffer));
}

/// A light crosses the live line's word while lulu works (§7): mid-sweep
/// some of its cells are `glint`, every one bold. While an approval waits on
/// you the word is still, all `accent`.
#[test]
fn the_light_crosses_the_word_and_stops_while_you_are_asked() {
    let theme = crate::theme::theme();
    assert_ne!(theme.glint, theme.accent, "the light is its own colour");
    let mut app = status_app();
    app.start_stream();
    app.turn.phase = crate::app::Phase::Running;
    // Three frames into a sweep: lit for the next six frames however long
    // the draw takes.
    app.turn.phase_at = std::time::Instant::now()
        .checked_sub(std::time::Duration::from_millis(3 * crate::tui::FRAME_MS))
        .unwrap();
    let cells = word_cells(&live_area_buffer(&mut app, 120), "Running");
    assert!(cells.iter().all(|cell| cell
        .style()
        .add_modifier
        .contains(ratatui::style::Modifier::BOLD)));
    assert!(
        cells.iter().any(|cell| cell.fg == theme.glint),
        "{:?}",
        cells.iter().map(|cell| cell.fg).collect::<Vec<_>>()
    );

    app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
        1,
        "bash",
        serde_json::json!({ "command": "cargo test" }),
    ));
    let cells = word_cells(&live_area_buffer(&mut app, 120), "Running");
    assert!(
        cells.iter().all(|cell| cell.fg == theme.accent),
        "still while you are asked"
    );
}

// ── the input box (design spec §9.1) ──

/// Put `text` in the input with the caret at its end, as typing it would.
fn set_input(app: &mut crate::app::App, text: &str) {
    app.composer.input_buf = text.to_string();
    app.composer.cursor_pos = text.chars().count();
}

/// The row of the input box's top border, and the box's rows: the border,
/// the text rows, and the bottom border. The rule and the status line
/// between the text and the bottom border are left out (`status_row`).
fn input_box(buffer: &Buffer) -> (u16, Vec<String>) {
    let height = buffer.area.height;
    let top = (0..height)
        .find(|y| row_at(buffer, *y).starts_with('╭'))
        .unwrap_or_else(|| panic!("no input box: {:#?}", rows(buffer)));
    let bottom = (top..height)
        .find(|y| row_at(buffer, *y).starts_with('╰'))
        .unwrap_or_else(|| panic!("no bottom border: {:#?}", rows(buffer)));
    let text_end = (top..bottom)
        .find(|y| row_at(buffer, *y).starts_with('├'))
        .unwrap_or(bottom);
    let mut box_rows: Vec<String> = (top..text_end).map(|y| row_at(buffer, y)).collect();
    box_rows.push(row_at(buffer, bottom));
    (top, box_rows)
}

/// A text row of a box `width` wide: the border, one column of padding,
/// `text`, and the padding and border on the right.
fn boxed(text: &str, width: u16) -> String {
    let fill = usize::from(width) - 4 - crate::ui_text::display_width(text);
    format!("│ {text}{} │", " ".repeat(fill))
}

fn border(width: u16, left: char, right: char) -> String {
    format!("{left}{}{right}", "─".repeat(usize::from(width) - 2))
}

fn style_at(buffer: &Buffer, x: u16, y: u16) -> ratatui::style::Style {
    buffer[(x, y)].style()
}

/// A cell's foreground and whether it is bold.
fn look(buffer: &Buffer, x: u16, y: u16) -> (Option<Color>, bool) {
    let style = style_at(buffer, x, y);
    (
        style.fg,
        style.add_modifier.contains(ratatui::style::Modifier::BOLD),
    )
}

fn position(x: u16, y: u16) -> ratatui::layout::Position {
    ratatui::layout::Position::new(x, y)
}

/// Empty and idle, in dark and light: a rounded box in `hint` (the input
/// has the keyboard), the prompt in `accent`, the caret in the cell before
/// the placeholder, then a rule and the status line inside the box, which
/// is the last row; an open sheet takes the status line's place in it, and
/// the box stays in `hint`.
#[test]
fn the_empty_input_is_a_rounded_box_with_its_placeholder() {
    for theme in [
        Theme::default(),
        Theme::new(Mode::Light, Depth::TrueColor, DiffPalette::Standard),
    ] {
        with_theme(theme, || {
            let mut app = status_app();
            let (buffer, cursor) = live_area(&mut app, 80);
            let (top, rows) = input_box(&buffer);
            assert_eq!(
                rows,
                vec![
                    border(80, '╭', '╮'),
                    boxed("❯  Ask Lulu anything", 80),
                    border(80, '╰', '╯'),
                ]
            );
            assert_eq!(style_at(&buffer, 0, top).fg, Some(theme.hint));
            assert_eq!(style_at(&buffer, 79, top + 4).fg, Some(theme.hint));
            assert_eq!(style_at(&buffer, 2, top + 1).fg, Some(theme.accent));
            assert_eq!(style_at(&buffer, 5, top + 1).fg, Some(theme.hint));
            assert_eq!(cursor, Some(position(4, top + 1)));
            // The rule is the box's own, in its border colour, and joins its
            // sides; the status line sits under it.
            assert_eq!(row_at(&buffer, top + 2), border(80, '├', '┤'));
            for x in [0, 40, 79] {
                assert_eq!(style_at(&buffer, x, top + 2).fg, Some(theme.hint), "{x}");
            }
            assert_eq!(status_y(&buffer), top + 3);
            // The slot offers `? keys`, and nothing is under the box.
            assert!(status_row(&buffer).ends_with("? keys  ◑ 42%"));
            assert_eq!(row_at(&buffer, top + 4), border(80, '╰', '╯'));
            assert_eq!(top + 4, buffer.area.height - 1, "the box is the last row");

            // A sheet takes the keyboard inside the box, in the status
            // line's place: the box, its rule included, stays in `hint`, and
            // the sheet carries its own keys row instead of the input's.
            app.panel = super::ActivePanel::settings(super::PermissionsSheet::new(
                capability_permission::Mode::Manual,
            ));
            let (buffer, _) = live_area(&mut app, 80);
            let (top, rows) = input_box(&buffer);
            assert_eq!(rows[1], boxed("❯", 80));
            assert_eq!(row_at(&buffer, top + 2), border(80, '├', '┤'));
            assert_eq!(style_at(&buffer, 0, top).fg, Some(theme.hint));
            for x in [0, 40, 79] {
                assert_eq!(style_at(&buffer, x, top + 2).fg, Some(theme.hint), "{x}");
            }
            assert_eq!(style_at(&buffer, 2, top + 1).fg, Some(theme.hint));
            assert!(!status_row(&buffer).contains("42%"), "no status line");
            let bottom = buffer.area.height - 1;
            assert_eq!(row_at(&buffer, bottom), border(80, '╰', '╯'));
            assert_eq!(style_at(&buffer, 0, bottom).fg, Some(theme.hint));
        });
    }
}

/// Typing: the text in `text`, a known `/command` at the start in accent
/// bold, an `@path` in `tag_path`, the caret after the last character, and
/// nothing under the box and no slot on the status line: typing says nothing.
#[test]
fn typing_shows_a_known_command_and_an_at_path_in_their_colours() {
    let theme = crate::theme::theme();
    let mut app = status_app();
    set_input(&mut app, "/model x @src/main.rs now");
    let (buffer, cursor) = live_area(&mut app, 80);
    let (top, rows) = input_box(&buffer);
    let y = top + 1;
    assert_eq!(rows[1], boxed("❯ /model x @src/main.rs now", 80));
    let path = (Some(theme.tag_path), false);
    let text = (Some(theme.text), false);
    for x in 4..10 {
        assert_eq!(
            look(&buffer, x, y),
            (Some(theme.accent), true),
            "/model at {x}"
        );
    }
    assert_eq!(look(&buffer, 11, y), text, "x");
    for x in 13..25 {
        assert_eq!(look(&buffer, x, y), path, "@src/main.rs at {x}");
    }
    assert_eq!(look(&buffer, 26, y), text, "now");
    assert_eq!(cursor, Some(position(4 + 25, y)));
    assert_eq!(top + 4, buffer.area.height - 1, "the box is the last row");
    assert!(!status_row(&buffer).contains("keys"), "no slot");

    // A command that is not known yet, and an address, stay plain.
    set_input(&mut app, "/mod mail a@b.c");
    let (buffer, _) = live_area(&mut app, 80);
    let (top, _) = input_box(&buffer);
    for x in [4, 15] {
        assert_eq!(look(&buffer, x, top + 1), text, "at {x}");
    }
}

/// Continuation rows, from `shift+enter` or a soft wrap, indent under the
/// text; past 8 rows the box stops growing and shows the caret's rows.
#[test]
fn a_multi_line_input_indents_its_continuation_rows() {
    let mut app = status_app();
    set_input(&mut app, "first line\nsecond line that wraps past the edge");
    let (buffer, cursor) = live_area(&mut app, 30);
    let (top, rows) = input_box(&buffer);
    assert_eq!(
        rows,
        vec![
            border(30, '╭', '╮'),
            boxed("❯ first line", 30),
            boxed("  second line that wraps p", 30),
            boxed("  ast the edge", 30),
            border(30, '╰', '╯'),
        ]
    );
    assert_eq!(cursor, Some(position(4 + 12, top + 3)));

    let lines: Vec<String> = (1..=10).map(|n| n.to_string()).collect();
    set_input(&mut app, &lines.join("\n"));
    let (buffer, cursor) = live_area(&mut app, 30);
    let (top, rows) = input_box(&buffer);
    assert_eq!(rows.len(), 8 + 2, "{rows:#?}");
    assert_eq!(rows[1], boxed("  3", 30));
    assert_eq!(rows[8], boxed("  10", 30));
    assert_eq!(cursor, Some(position(4 + 2, top + 8)));
}

/// While a question is open the input is disabled: its own placeholder, the
/// box in `line` and its text in `hint`, no caret, and no keys of its
/// own (the question's keys are above). Typed text stays, in `hint`.
#[test]
fn a_question_disables_the_input() {
    for theme in [
        Theme::default(),
        Theme::new(Mode::Light, Depth::TrueColor, DiffPalette::Standard),
    ] {
        with_theme(theme, || {
            let mut app = status_app();
            app.start_stream();
            app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
                1,
                "bash",
                serde_json::json!({ "command": "cargo test" }),
            ));
            let (buffer, cursor) = live_area(&mut app, 80);
            let (top, rows) = input_box(&buffer);
            assert_eq!(
                rows[1],
                boxed("❯ Answer the question above to continue", 80)
            );
            assert_eq!(style_at(&buffer, 0, top).fg, Some(theme.line));
            for x in [2, 4] {
                assert_eq!(style_at(&buffer, x, top + 1).fg, Some(theme.hint));
            }
            assert_eq!(cursor, None);
            // The rule and the status line are in the box, in `line` too.
            assert_eq!(style_at(&buffer, 0, top + 2).fg, Some(theme.line));
            assert_eq!(status_y(&buffer), top + 3);
            assert_eq!(top + 4, buffer.area.height - 1, "the box is the last row");

            set_input(&mut app, "/model later");
            let (buffer, _) = live_area(&mut app, 80);
            let (top, rows) = input_box(&buffer);
            assert_eq!(rows[1], boxed("❯ /model later", 80));
            assert_eq!(style_at(&buffer, 4, top + 1).fg, Some(theme.hint));
        });
    }
}

/// While a turn runs, `enter` queues (the keys sheet says so), the text leaves
/// the input for a `↳ <text>` row above the box (§5, §7: no `queued:`), and
/// the input is ready for the next message. Past five, `… N more` in hint.
#[test]
fn a_message_sent_during_a_turn_is_queued_above_the_input() {
    use crossterm::event::{KeyCode, KeyEvent};
    let mut app = status_app();
    app.start_stream();
    set_input(&mut app, "also mention it in --help");
    let (buffer, _) = live_area(&mut app, 100);
    let (top, _) = input_box(&buffer);
    assert_eq!(top + 4, buffer.area.height - 1, "nothing under the box");

    // `enter` hands the text over; the run loop parks it while the turn runs.
    let crate::events::keys::KeyAction::Submit(text) =
        crate::events::keys::handle_key(&mut app, KeyEvent::from(KeyCode::Enter))
    else {
        panic!("enter did not send");
    };
    app.turn
        .pending_user_msgs
        .push_back(crate::app::PendingMsg {
            text,
            images: Vec::new(),
        });
    let (buffer, cursor) = live_area(&mut app, 100);
    let (top, rows) = input_box(&buffer);
    assert_eq!(row_at(&buffer, top - 2), "  ↳ also mention it in --help");
    assert_eq!(rows[1], boxed("❯  Ask Lulu anything", 100));
    assert_eq!(cursor, Some(position(4, top + 1)));
    assert_eq!(top + 4, buffer.area.height - 1, "the box is the last row");
    // The glyph and the text are `hint`.
    let hint = crate::theme::theme().hint;
    assert_eq!(buffer[(2, top - 2)].fg, hint);
    assert_eq!(buffer[(4, top - 2)].fg, hint);

    for n in 2..=7 {
        app.turn
            .pending_user_msgs
            .push_back(crate::app::PendingMsg {
                text: format!("message {n}"),
                images: Vec::new(),
            });
    }
    let (buffer, _) = live_area(&mut app, 100);
    let (top, _) = input_box(&buffer);
    assert_eq!(row_at(&buffer, top - 2), "  … 2 more");
    assert_eq!(row_at(&buffer, top - 3), "  ↳ message 5");
}

mod sheet_tests;

mod list_sheet_tests;

mod form_sheet_tests;

mod settings_tests;

mod palette_tests;

mod question_tests;

mod transcript_tests;

mod detail_tests;

mod narrow_tests;

mod screens_tests;

mod focus_tests;

mod welcome_tests;

/// The live line says `Working` only (§7): after the answer has rendered
/// and before the agent is idle, it still says so, never `Finalizing`.
#[tokio::test]
async fn the_live_line_only_ever_says_working() {
    let mut app = status_app();
    app.start_stream();
    // The answer has rendered; the agent is not idle yet.
    crate::events::agent_events::handle_agent_event(
        &mut app,
        agent::AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
    )
    .await;
    assert!(app.turn.is_streaming);
    let (buffer, _) = live_area(&mut app, 100);
    let drawn = rows(&buffer).join("\n");
    assert!(drawn.contains(" Working"), "{drawn}");
    assert!(!drawn.contains("Finalizing"), "{drawn}");
}

/// A hook that runs past 300 ms gives the live line its own word (§7): the
/// plugin's `status_message`, in bold `accent` like any phase word, and the
/// turn's own word comes back when the hook ends. The agent sends the word
/// (`AgentEvent::HookRunning`, from a slow fixture hook in the plugins
/// crate's tests); the TUI formats nothing.
#[tokio::test]
async fn a_slow_hooks_status_message_is_the_live_lines_word_until_it_ends() {
    use crate::events::agent_events::handle_agent_event;
    let mut app = status_app();
    app.start_stream();
    let args = serde_json::json!({ "command": "ls" });
    handle_agent_event(
        &mut app,
        agent::AgentEvent::ToolStart {
            name: "bash".to_string(),
            label: agent::capabilities_core::tool_label("bash", &args),
            args,
            call_id: "c1".to_string(),
        },
    )
    .await;
    assert!(draw_live_area(&mut app, 100)
        .join("\n")
        .contains(" Running  "));

    for (label, word) in [
        ("Checking the call", "Checking the call"),
        ("careful · before_tool", "careful · before_tool"),
    ] {
        handle_agent_event(
            &mut app,
            agent::AgentEvent::HookRunning {
                label: Some(label.to_string()),
            },
        )
        .await;
        app.rest_the_light();
        let buffer = live_area_buffer(&mut app, 100);
        let drawn = rows(&buffer).join("\n");
        assert!(drawn.contains(&format!(" {word}  ")), "{drawn}");
        assert!(!drawn.contains(" Running  "), "{drawn}");
        let first = word.chars().next().unwrap().to_string();
        let cell = word_cells(&buffer, word).remove(0);
        assert_eq!(cell.symbol(), first);
        assert_eq!(cell.style().fg, Some(crate::theme::theme().accent));
        assert!(cell
            .style()
            .add_modifier
            .contains(ratatui::style::Modifier::BOLD));

        handle_agent_event(&mut app, agent::AgentEvent::HookRunning { label: None }).await;
        let drawn = draw_live_area(&mut app, 100).join("\n");
        assert!(
            drawn.contains(" Running  "),
            "back to the turn's word: {drawn}"
        );
        assert!(!drawn.contains(word), "{drawn}");
    }
}

/// A queued row keeps the colours of what was typed (§7): the words in
/// `hint`, a chip in its own colour, and a row cut to the width ends in a
/// `…` that is the row's, not the chip's.
#[test]
fn a_queued_row_colours_its_chips() {
    let mut app = status_app();
    app.start_stream();
    app.turn
        .pending_user_msgs
        .push_back(crate::app::PendingMsg {
            text: "fix [Pasted text #1 · 212 lines] please".to_string(),
            images: Vec::new(),
        });
    let (buffer, _) = live_area(&mut app, 100);
    let (top, _) = input_box(&buffer);
    assert_eq!(
        row_at(&buffer, top - 2),
        "  ↳ fix [Pasted text #1 · 212 lines] please"
    );
    let t = crate::theme::theme();
    assert_eq!(buffer[(4, top - 2)].fg, t.hint, "the words");
    assert_eq!(buffer[(8, top - 2)].fg, t.chip_paste, "the chip's `[`");
    assert_eq!(buffer[(35, top - 2)].fg, t.chip_paste, "the chip's `]`");
    assert_eq!(buffer[(37, top - 2)].fg, t.hint, "the words after it");

    let (buffer, _) = live_area(&mut app, 30);
    let (top, _) = input_box(&buffer);
    let row = row_at(&buffer, top - 2);
    assert!(row.ends_with('…'), "{row:?}");
    let last = u16::try_from(row.chars().count() - 1).unwrap();
    assert_eq!(
        buffer[(last, top - 2)].fg,
        t.hint,
        "the ellipsis is the row's"
    );
}

/// Typing a `!cmd`: red to the end of the line, the `!` and the command word
/// bold; a chip is coloured only while the composer holds it (§9.1).
#[test]
fn typing_shows_a_shell_command_in_red_and_a_held_chip_in_its_colour() {
    let theme = crate::theme::theme();
    let mut app = status_app();
    set_input(&mut app, "!cargo test -p lulu");
    let (buffer, _) = live_area(&mut app, 80);
    let (top, rows) = input_box(&buffer);
    let y = top + 1;
    assert_eq!(rows[1], boxed("❯ !cargo test -p lulu", 80));
    for x in 4..10 {
        assert_eq!(
            look(&buffer, x, y),
            (Some(theme.err), true),
            "!cargo at {x}"
        );
    }
    for x in 11..23 {
        assert_eq!(look(&buffer, x, y), (Some(theme.err), false), "args at {x}");
    }

    let mut app = status_app();
    app.composer.attachments.push(crate::app::Attachment {
        id: 1,
        part: agent::Part::Image {
            media_type: "image/png".into(),
            data: "AAAA".into(),
        },
    });
    app.composer.next_attachment_id = 2;
    set_input(&mut app, "[Image #1] [Image #2]");
    let (buffer, _) = live_area(&mut app, 80);
    let (top, _) = input_box(&buffer);
    let y = top + 1;
    for x in 4..14 {
        assert_eq!(
            look(&buffer, x, y),
            (Some(theme.chip_image), false),
            "the held image chip at {x}"
        );
    }
    for x in 15..25 {
        assert_eq!(
            look(&buffer, x, y),
            (Some(theme.text), false),
            "a chip of no attachment at {x}"
        );
    }
}
