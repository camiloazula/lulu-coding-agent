//! Panels drawn: telemetry, logs, capabilities and MCP, and the screens' theme tokens.

use super::*;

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

/// Dark and light, 24-bit and 256-colour: each screen paints only its
/// theme's tokens, so switching the theme re-colours all of it.
#[test]
fn the_screens_paint_only_the_tokens_of_their_theme() {
    for mode in [Background::Dark, Background::Light] {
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
    let theme = Theme::new(Background::Dark, Depth::None, DiffPalette::Standard);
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
        SheetOwner::take_key(
            panel,
            KeyEvent::from(code),
            &mut cfg.clone(),
            &mut global,
            &writer,
        );
    };
    press(&mut panel, KeyCode::Down);
    press(&mut panel, KeyCode::Down);
    let theme = Theme::new(Background::Dark, Depth::None, DiffPalette::Standard);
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

/// Without servers the MCP sheet lists only its actions.
#[test]
fn the_mcp_panel_lists_servers_or_says_there_are_none() {
    let cfg = Config::default();
    let panel = McpSheet::new(capability_mcp::McpCapability::shared(), &cfg);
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
        .filter(|row| !matches!(row.kind, super::super::sheet::RowKind::Choice { .. }))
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
    let panel = super::super::PermissionsSheet::new(capability_permission::Mode::Auto);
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
