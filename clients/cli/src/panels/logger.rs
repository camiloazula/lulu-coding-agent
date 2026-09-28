//! `LoggerPanel`: configure the daily-rotating file logger.
//!
//! Two controls in one list: an enabled toggle (row 0) and the tracing
//! level (rows 1+). Changes persist to `~/.lulu/config.yaml` and are
//! applied live via `agent::telemetry::apply_logger` — no restart needed.

use std::sync::Arc;

use crate::config_writer::ConfigWriter;
use crate::runtime::terminal::Frame;
use agent::Config;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
};

use super::{
    handle_arrow_navigation, pad, render_table_list, split_panel, PanelAction, CLOSE, MOVE, USE_ROW,
};
use crate::keymap::{Action, Binding, Keymap};
use crate::theme::theme;

/// Tracing levels offered, ordered least → most verbose.
const LEVELS: &[(&str, &str)] = &[
    ("off", "No logging."),
    ("error", "Errors only."),
    ("warn", "Warnings and errors."),
    ("info", "Normal operational detail. Default."),
    ("debug", "Verbose — span open/close, internals."),
    ("trace", "Everything. Very noisy."),
];

#[derive(Debug)]
pub(crate) struct LoggerPanel {
    idx: usize,
}

impl LoggerPanel {
    pub(crate) fn new() -> Self {
        Self { idx: 0 }
    }

    /// Row count: the enabled toggle plus one row per level.
    fn row_count() -> usize {
        LEVELS.len() + 1
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config) {
        let (b, f) = split_panel(area);
        let enabled = cfg.logger.enabled();
        let current_level = cfg.logger.level();

        let n = Self::row_count();
        let sel = self.idx.min(n - 1);
        render_table_list(frame, b, n, sel, |i, is_sel| {
            if i == 0 {
                // Enabled toggle.
                let (val, val_color) = if enabled {
                    ("on", theme().accent)
                } else {
                    ("off", theme().hint)
                };
                Line::from(vec![
                    super::prefix_span(is_sel),
                    Span::styled(
                        pad("Enabled", 10),
                        Style::default()
                            .fg(if is_sel { theme().accent } else { theme().text })
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        val.to_string(),
                        Style::default().fg(val_color).add_modifier(Modifier::BOLD),
                    ),
                ])
            } else {
                // Level row.
                let (name, desc) = LEVELS[i - 1];
                let is_active = name == current_level;
                let name_color = if !enabled {
                    theme().hint
                } else if is_sel {
                    theme().accent
                } else if is_active {
                    theme().text
                } else {
                    theme().hint
                };
                Line::from(vec![
                    super::prefix_span(is_sel),
                    crate::glyph::Glyph::choice(is_active).span(),
                    Span::styled(
                        pad(name, 8),
                        Style::default().fg(name_color).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(desc.to_string(), Style::default().fg(theme().hint)),
                ])
            }
        });

        self.keymap().render_hint_row(frame, f);
    }

    pub(crate) fn keymap(&self) -> Keymap {
        Keymap::sheet(vec![MOVE, Binding::new(USE_ROW, Action::Set), CLOSE])
    }

    pub(crate) fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let n = Self::row_count();
        if handle_arrow_navigation(key, &mut self.idx, n) {
            return PanelAction::None;
        }

        let pressed = key.code == KeyCode::Enter || key.code == KeyCode::Char(' ');
        if pressed {
            super::apply_config_change_with(
                cfg,
                global_cfg,
                writer,
                |c| {
                    if self.idx == 0 {
                        c.logger.enabled = Some(!c.logger.enabled());
                    } else {
                        let (name, _) = LEVELS[self.idx.min(n - 1) - 1];
                        c.logger.level = Some(name.to_string());
                    }
                },
                // Live-swap the file layer so the change takes effect immediately.
                |c| agent::telemetry::apply_logger(&c.logger),
            );
        }
        PanelAction::None
    }
}
