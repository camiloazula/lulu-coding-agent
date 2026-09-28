//! `BrowserPanel`: configure the `browser` capability (chromiumoxide → Chrome).
//!
//! Three controls — a headless toggle, an editable window size (`WxH`), and an
//! editable Chrome executable path — plus a read-only run-state line. Settings
//! persist to `capabilities.browser.configurations` and apply live via
//! [`capability_browser::BrowserCapability::configure_from`] (read at the next browser launch, so a
//! change while Chrome is already up takes effect after a restart).

use std::sync::Arc;

use crate::config_writer::ConfigWriter;
use crate::runtime::terminal::Frame;
use agent::Config;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

use super::{
    apply_config_change_with, bool_display, edit_field_line, handle_arrow_navigation, pad,
    split_panel, text_value, PanelAction, CLOSE, MOVE, USE_ROW,
};
use crate::format::Unset;
use crate::keymap::{Action, Binding, Keymap};
use crate::theme::theme;

/// Padded label column width for this panel's edit-field rows.
const LABEL_W: usize = 14;
/// What `enter` or `space` does to a row: toggle headless, edit a text row,
/// or run Restart or Stop.
const ROW_ACTION: Action = Action::ToggleEditOrRun;
/// The setting rows' labels, in row order.
pub(super) const LABELS: [&str; 3] = ["Headless", "Window size", "Chrome path"];

const ROW_HEADLESS: usize = 0;
const ROW_WINDOW: usize = 1;
const ROW_CHROME: usize = 2;
const ROW_RESTART: usize = 3;
const ROW_STOP: usize = 4;
const ROW_COUNT: usize = 5;

#[derive(Debug)]
pub(crate) struct BrowserPanel {
    idx: usize,
    browser: Arc<capability_browser::BrowserCapability>,
    /// `Some` while a text row (window / chrome) is being edited.
    edit_buffer: Option<String>,
}

impl BrowserPanel {
    pub(crate) fn new(browser: Arc<capability_browser::BrowserCapability>) -> Self {
        Self {
            idx: 0,
            browser,
            edit_buffer: None,
        }
    }

    /// True while a text row is being edited — so `ActivePanel` lets Esc cancel
    /// the edit instead of closing the panel.
    pub(crate) fn is_editing(&self) -> bool {
        self.edit_buffer.is_some()
    }

    /// Insert a clipboard paste into the field being edited (no-op otherwise).
    pub(crate) fn paste(&mut self, s: &str) {
        if let Some(buf) = self.edit_buffer.as_mut() {
            super::paste_into_buffer(buf, s);
        }
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config) {
        let (b, f) = split_panel(area);
        let headless = cfg.capability_config_str("browser", "headless", "true") != "false";
        let window = cfg.capability_config_str("browser", "window", "");
        let chrome = cfg.capability_config_str("browser", "chrome", "");

        let labels = LABELS;
        let mut lines: Vec<Line<'static>> = Vec::new();
        for (i, label) in labels.iter().enumerate() {
            let is_sel = i == self.idx;
            let buf = self.edit_buffer.as_ref().filter(|_| is_sel);
            let (value, value_color): (String, Color) = match i {
                ROW_HEADLESS => bool_display(headless),
                ROW_WINDOW => text_value(&window, buf, &Unset::Default(None).render()),
                ROW_CHROME => {
                    text_value(&chrome, buf, &Unset::Default(Some("auto-detect")).render())
                }
                _ => (String::new(), theme().hint),
            };
            lines.push(edit_field_line(
                label,
                LABEL_W,
                is_sel,
                buf.is_some(),
                value,
                value_color,
                b.width as usize,
            ));
        }
        // Action rows: Restart (or Start when stopped) + Stop.
        let running = self.browser.is_running();
        let restart_label = if running {
            "Restart browser"
        } else {
            "Start browser"
        };
        for (row, label) in [(ROW_RESTART, restart_label), (ROW_STOP, "Stop browser")] {
            let is_sel = row == self.idx;
            let color = if is_sel { theme().accent } else { theme().text };
            lines.push(Line::from(vec![
                super::prefix_span(is_sel),
                Span::styled(
                    label.to_string(),
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                ),
            ]));
        }
        // Read-only run-state line (not navigable).
        let status = if running { "running" } else { "not started" };
        lines.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(pad("Status", LABEL_W), Style::default().fg(theme().hint)),
            Span::styled(status.to_string(), Style::default().fg(theme().hint)),
        ]));
        super::render_panel_lines(frame, b, lines);

        // Park the terminal cursor at the end of the edited value.
        if let Some(buf) = &self.edit_buffer {
            super::set_cursor_at_field_end(frame, b, self.idx, buf, LABEL_W);
        }

        self.keymap().render_hint_row(frame, f);
    }

    pub(crate) fn keymap(&self) -> Keymap {
        if self.is_editing() {
            return Keymap::field();
        }
        Keymap::sheet(vec![MOVE, Binding::new(USE_ROW, ROW_ACTION), CLOSE])
    }

    pub(crate) fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        // ── text-row edit mode (window / chrome) ────────────────────────────
        if let Some(buf) = self.edit_buffer.as_mut() {
            match key.code {
                KeyCode::Enter => {
                    let raw = std::mem::take(buf).trim().to_string();
                    let row = self.idx;
                    self.edit_buffer = None;
                    let (field, stored) = match row {
                        ROW_WINDOW => ("window", normalize_window(&raw)),
                        ROW_CHROME => ("chrome", raw),
                        _ => return PanelAction::None,
                    };
                    let browser = self.browser.clone();
                    apply_config_change_with(
                        cfg,
                        global_cfg,
                        writer,
                        |c| c.set_capability_config_str("browser", field, &stored),
                        move |config| browser.configure_from(config),
                    );
                }
                KeyCode::Esc => self.edit_buffer = None,
                _ => {
                    super::handle_text_edit_input(key, buf);
                }
            }
            return PanelAction::None;
        }

        // ── navigation mode ─────────────────────────────────────────────────
        if handle_arrow_navigation(key, &mut self.idx, ROW_COUNT) {
            return PanelAction::None;
        }
        let pressed = key.code == KeyCode::Enter || key.code == KeyCode::Char(' ');
        if !pressed {
            return PanelAction::None;
        }
        match self.idx {
            ROW_HEADLESS => {
                let on = cfg.capability_config_str("browser", "headless", "true") != "false";
                let next = if on { "false" } else { "true" };
                let browser = self.browser.clone();
                apply_config_change_with(
                    cfg,
                    global_cfg,
                    writer,
                    |c| c.set_capability_config_str("browser", "headless", next),
                    move |config| browser.configure_from(config),
                );
                PanelAction::None
            }
            ROW_WINDOW => {
                self.edit_buffer = Some(cfg.capability_config_str("browser", "window", ""));
                PanelAction::None
            }
            ROW_CHROME => {
                self.edit_buffer = Some(cfg.capability_config_str("browser", "chrome", ""));
                PanelAction::None
            }
            // The CLI awaits the async close/relaunch and keeps the panel open so
            // the Status row updates.
            ROW_RESTART => PanelAction::BrowserRestart,
            ROW_STOP => PanelAction::BrowserStop,
            _ => PanelAction::None,
        }
    }
}

/// Normalize a window-size buffer to canonical `WxH` (or empty for default).
/// Anything that isn't `<digits>x<digits>` becomes empty, so `configure_from`
/// reads it as the default — a lenient "clear" for typos / `default` / blank.
fn normalize_window(buf: &str) -> String {
    let b = buf.trim().to_lowercase();
    if let Some((w, h)) = b.split_once('x') {
        if let (Ok(w), Ok(h)) = (w.trim().parse::<u32>(), h.trim().parse::<u32>()) {
            return format!("{w}x{h}");
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::normalize_window;

    #[test]
    fn normalize_window_canonicalizes_or_clears() {
        assert_eq!(normalize_window("1280x800"), "1280x800");
        assert_eq!(normalize_window(" 1024 X 768 "), "1024x768");
        assert_eq!(normalize_window("default"), "");
        assert_eq!(normalize_window(""), "");
        assert_eq!(normalize_window("junk"), "");
    }
}
