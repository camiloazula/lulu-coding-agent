//! The configuration panels drawn into a buffer and read back as text: the
//! rows, labels and states a user sees, at the size the panel asks for.

use config::Config;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::{BrowserPanel, CapabilitiesPanel, LoggerPanel, McpPanel, TelemetryPanel};
use crate::runtime::terminal::Frame;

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
    let area = Rect::new(0, 0, 100, 30);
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
            .is_some_and(|hints| hints.contains("esc close")),
        "{lines:?}"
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
