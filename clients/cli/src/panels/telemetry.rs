//! `TelemetryPanel`: configure OpenTelemetry span export.
//!
//! Four controls: an enabled toggle, a payload-capture toggle, an editable
//! OTLP endpoint, and an editable experiment id (sent as the
//! `x-mlflow-experiment-id` header — `MLflow`'s OTLP endpoint replies 403
//! without it). Unlike the logger there is no level — span export is
//! all-or-nothing. Changes persist to `~/.lulu/config.yaml` and apply live
//! (`agent::telemetry::apply_telemetry`, `agent::providers::set_trace_payloads`).

use std::sync::Arc;

use crate::config_writer::ConfigWriter;
use crate::runtime::terminal::Frame;
use agent::Config;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{layout::Rect, style::Color, text::Line};

use super::{
    bool_display, edit_field_line, handle_arrow_navigation, split_panel, text_value, PanelAction,
    CLOSE, MOVE, USE_ROW,
};
use crate::format::Unset;
use crate::keymap::{Action, Binding, Keymap};
use crate::theme::theme;

/// Padded label column width for this panel's edit-field rows.
const LABEL_W: usize = 18;
/// What `enter` or `space` does to a row: toggle a switch, or edit a text row.
const ROW_ACTION: Action = Action::ToggleOrEdit;
/// The row labels, in row order.
pub(super) const LABELS: [&str; 4] = ["Enabled", "Capture payloads", "Endpoint", "Experiment ID"];

const ROW_ENABLED: usize = 0;
const ROW_PAYLOADS: usize = 1;
const ROW_ENDPOINT: usize = 2;
const ROW_EXPERIMENT: usize = 3;
const ROW_COUNT: usize = 4;

#[derive(Debug)]
pub(crate) struct TelemetryPanel {
    idx: usize,
    /// `Some` while a text row (endpoint / experiment id) is being edited.
    /// The row being edited is whichever `idx` was selected on entry.
    edit_buffer: Option<String>,
}

impl TelemetryPanel {
    pub(crate) fn new() -> Self {
        Self {
            idx: 0,
            edit_buffer: None,
        }
    }

    /// True while a text row is being edited — consulted by `ActivePanel`
    /// so Esc cancels the edit instead of closing the panel.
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
        let t = &cfg.telemetry;
        let labels = LABELS;

        let mut lines: Vec<Line<'static>> = Vec::new();
        for (i, label) in labels.iter().enumerate() {
            let is_sel = i == self.idx;
            let buf = self.edit_buffer.as_ref().filter(|_| is_sel);

            let (value, value_color): (String, Color) = match i {
                ROW_ENABLED => bool_display(t.enabled()),
                ROW_PAYLOADS => bool_display(t.capture_payloads()),
                ROW_ENDPOINT => text_value(t.endpoint(), buf, &Unset::NotSet.render()),
                ROW_EXPERIMENT => text_value(t.experiment_id(), buf, &Unset::NotSet.render()),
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
        super::render_panel_lines(frame, b, lines);

        // Park the real terminal cursor at the end of the edited value.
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
        // ── text-row edit mode (endpoint / experiment id) ───────────────────
        if let Some(buf) = self.edit_buffer.as_mut() {
            match key.code {
                KeyCode::Enter => {
                    let val = std::mem::take(buf).trim().to_string();
                    let row = self.idx;
                    self.edit_buffer = None;
                    if row != ROW_ENDPOINT && row != ROW_EXPERIMENT {
                        return PanelAction::None;
                    }
                    super::apply_config_change_with(
                        cfg,
                        global_cfg,
                        writer,
                        |c| {
                            if row == ROW_ENDPOINT {
                                c.telemetry.endpoint = Some(val.clone());
                            } else {
                                c.telemetry.experiment_id = Some(val.clone());
                            }
                        },
                        |c| agent::telemetry::apply_telemetry(&c.telemetry),
                    );
                }
                KeyCode::Esc => {
                    // Reachable because ActivePanel delegates Esc while
                    // `is_editing()` is true.
                    self.edit_buffer = None;
                }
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
            ROW_ENABLED => {
                super::apply_config_change_with(
                    cfg,
                    global_cfg,
                    writer,
                    |c| c.telemetry.enabled = Some(!c.telemetry.enabled()),
                    |c| agent::telemetry::apply_telemetry(&c.telemetry),
                );
            }
            ROW_PAYLOADS => {
                super::apply_config_change_with(
                    cfg,
                    global_cfg,
                    writer,
                    |c| c.telemetry.capture_payloads = Some(!c.telemetry.capture_payloads()),
                    |c| agent::providers::set_trace_payloads(c.telemetry.capture_payloads()),
                );
            }
            ROW_ENDPOINT => {
                self.edit_buffer = Some(cfg.telemetry.endpoint().to_string());
            }
            ROW_EXPERIMENT => {
                self.edit_buffer = Some(cfg.telemetry.experiment_id().to_string());
            }
            _ => {}
        }
        PanelAction::None
    }
}
