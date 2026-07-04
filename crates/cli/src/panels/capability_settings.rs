//! `CapabilitySettingsPanel`: edit simple per-capability settings.

use std::sync::Arc;

use crate::config_writer::ConfigWriter;
use crate::runtime::terminal::Frame;
use config::Config;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{layout::Rect, text::Line, widgets::Paragraph};

use super::{
    edit_field_line, handle_arrow_navigation, render_hints, split_panel, PanelAction, DIM_COLOR,
    PRIMARY,
};

const LABEL_W: usize = 14;
const CONFIG_MAX_RESULTS: &str = "max_results";

#[derive(Debug)]
pub(crate) struct CapabilitySettingsPanel {
    capability: String,
    api_key_key: Option<String>,
    idx: usize,
    editing: Option<EditField>,
    edit_buffer: String,
    api_key: Option<String>,
    result_limit: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditField {
    ApiKey,
    ResultLimit,
}

impl CapabilitySettingsPanel {
    pub(crate) fn web_search(
        _title: &str,
        capability: &str,
        api_key_key: Option<&str>,
        cfg: &Config,
    ) -> Self {
        let api_key = api_key_key.map(|key| {
            if cfg
                .capability_config_str(capability, key, "")
                .trim()
                .is_empty()
            {
                "(unset)".to_string()
            } else {
                "(set)".to_string()
            }
        });
        Self {
            capability: capability.to_string(),
            api_key_key: api_key_key.map(str::to_string),
            idx: 0,
            editing: None,
            edit_buffer: String::new(),
            api_key,
            result_limit: cfg.capability_config_str(capability, CONFIG_MAX_RESULTS, ""),
        }
    }

    pub(crate) fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    pub(crate) fn paste(&mut self, s: &str) {
        if self.editing.is_some() {
            super::paste_into_buffer(&mut self.edit_buffer, s);
        }
    }

    fn row_count(&self) -> usize {
        1 + usize::from(self.api_key_key.is_some())
    }

    fn row_field(&self, idx: usize) -> Option<EditField> {
        match (self.api_key_key.is_some(), idx) {
            (true, 0) => Some(EditField::ApiKey),
            (true, 1) | (false, 0) => Some(EditField::ResultLimit),
            _ => None,
        }
    }

    fn row_label(&self, idx: usize) -> &'static str {
        match self.row_field(idx) {
            Some(EditField::ApiKey) => "API key",
            Some(EditField::ResultLimit) => "Result limit",
            None => "",
        }
    }

    fn row_value(&self, idx: usize) -> String {
        match self.row_field(idx) {
            Some(EditField::ApiKey) => self.api_key.clone().unwrap_or_default(),
            Some(EditField::ResultLimit) if self.result_limit.trim().is_empty() => {
                "(default 10)".into()
            }
            Some(EditField::ResultLimit) => self.result_limit.clone(),
            None => String::new(),
        }
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config) {
        let (b, f) = split_panel(area);
        let mut lines: Vec<Line<'static>> = Vec::new();
        for i in 0..self.row_count() {
            let is_sel = i == self.idx;
            let value = if self.editing.is_some() && is_sel {
                match self.editing {
                    Some(EditField::ApiKey) => "*".repeat(self.edit_buffer.chars().count()),
                    Some(EditField::ResultLimit) => self.edit_buffer.clone(),
                    None => self.row_value(i),
                }
            } else {
                self.row_value(i)
            };
            let value_color = if self.editing.is_some() && is_sel {
                PRIMARY
            } else {
                DIM_COLOR
            };
            lines.push(edit_field_line(
                self.row_label(i),
                LABEL_W,
                is_sel,
                value,
                value_color,
            ));
        }
        frame.render_widget(Paragraph::new(lines), b);

        if self.editing.is_some() {
            super::set_cursor_at_field_end(
                frame,
                b,
                self.idx,
                self.edit_buffer.chars().count(),
                LABEL_W,
            );
            render_hints(frame, f, &[("↵", "save field"), ("esc", "cancel edit")]);
        } else {
            render_hints(
                frame,
                f,
                &[("↑↓", "navigate"), ("↵/space", "edit"), ("esc", "close")],
            );
        }
    }

    pub(crate) fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        if let Some(field) = self.editing {
            return match key.code {
                KeyCode::Enter => {
                    let raw = std::mem::take(&mut self.edit_buffer);
                    let capability = self.capability.clone();
                    match field {
                        EditField::ApiKey => {
                            let val = raw.trim().to_string();
                            let Some(key) = self.api_key_key.clone() else {
                                self.editing = None;
                                return PanelAction::None;
                            };
                            super::apply_config_change(cfg, global_cfg, writer, |c| {
                                c.set_capability_config_str(&capability, &key, &val);
                            });
                            self.api_key = Some(if val.is_empty() {
                                "(unset)".into()
                            } else {
                                "(set)".into()
                            });
                        }
                        EditField::ResultLimit => {
                            let val = normalize_result_limit(&raw);
                            super::apply_config_change(cfg, global_cfg, writer, |c| {
                                c.set_capability_config_str(&capability, CONFIG_MAX_RESULTS, &val);
                            });
                            self.result_limit = val;
                        }
                    }
                    self.editing = None;
                    PanelAction::ReloadConfig
                }
                KeyCode::Esc => {
                    self.editing = None;
                    self.edit_buffer.clear();
                    PanelAction::None
                }
                _ => {
                    super::handle_text_edit_input(key, &mut self.edit_buffer);
                    PanelAction::None
                }
            };
        }

        let row_count = self.row_count();
        if handle_arrow_navigation(key, &mut self.idx, row_count) {
            return PanelAction::None;
        }
        let pressed = key.code == KeyCode::Enter || key.code == KeyCode::Char(' ');
        if !pressed {
            return PanelAction::None;
        }
        let Some(field) = self.row_field(self.idx) else {
            return PanelAction::None;
        };
        self.editing = Some(field);
        self.edit_buffer = match field {
            EditField::ApiKey => String::new(),
            EditField::ResultLimit => self.result_limit.clone(),
        };
        PanelAction::None
    }
}

fn normalize_result_limit(raw: &str) -> String {
    match raw.trim().parse::<u64>() {
        Ok(n) if n > 0 => n.to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> CapabilitySettingsPanel {
        CapabilitySettingsPanel::web_search(
            "Exa",
            "web-search-exa",
            Some("api_key"),
            &Config::default(),
        )
    }

    #[test]
    fn paste_is_ignored_when_not_editing() {
        let mut p = panel();
        p.paste("secret");
        assert!(p.edit_buffer.is_empty());
    }

    #[test]
    fn paste_appends_into_active_field_without_saving() {
        let mut p = panel();
        p.editing = Some(EditField::ApiKey);
        p.paste("exa-");
        p.paste("key\n");
        assert_eq!(p.edit_buffer, "exa-key");
        assert!(p.editing.is_some());
    }

    #[test]
    fn ddg_panel_has_only_result_limit() {
        let p = CapabilitySettingsPanel::web_search(
            "DuckDuckGo",
            "web-search-ddg",
            None,
            &Config::default(),
        );
        assert_eq!(p.row_count(), 1);
        assert_eq!(p.row_field(0), Some(EditField::ResultLimit));
    }

    #[test]
    fn result_limit_normalizes_positive_integers_or_clears() {
        assert_eq!(normalize_result_limit(" 15 "), "15");
        assert_eq!(normalize_result_limit("0"), "");
        assert_eq!(normalize_result_limit("many"), "");
        assert_eq!(normalize_result_limit(""), "");
    }
}
