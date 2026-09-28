//! `CapabilitySettingsPanel`: edit capability-declared settings.

use std::sync::Arc;

use agent::capabilities_core::{instantiate_all, CapabilitySetting, Registry};
use agent::Config;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{layout::Rect, text::Line};

use crate::config_writer::ConfigWriter;
use crate::runtime::terminal::Frame;

use super::{
    edit_field_line, handle_arrow_navigation, split_panel, PanelAction, CLOSE, MOVE, USE_ROW,
};
use crate::format::{self, Unset};
use crate::keymap::{Action, Binding, Keymap};
use crate::theme::theme;

const LABEL_W: usize = 25;

pub(crate) struct CapabilitySettingsPanel {
    capability: String,
    settings: Vec<CapabilitySetting>,
    values: Vec<String>,
    idx: usize,
    editing: bool,
    edit_buffer: String,
}

impl std::fmt::Debug for CapabilitySettingsPanel {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let values: Vec<&str> = self
            .values
            .iter()
            .enumerate()
            .map(|(idx, value)| {
                if self
                    .settings
                    .get(idx)
                    .is_some_and(|setting| setting.sensitive() && !value.is_empty())
                {
                    "<redacted>"
                } else {
                    value.as_str()
                }
            })
            .collect();
        let edit_buffer = if self.editing
            && self
                .settings
                .get(self.idx)
                .is_some_and(|setting| setting.sensitive())
            && !self.edit_buffer.is_empty()
        {
            "<redacted>"
        } else {
            self.edit_buffer.as_str()
        };
        formatter
            .debug_struct("CapabilitySettingsPanel")
            .field("capability", &self.capability)
            .field("settings", &self.settings)
            .field("values", &values)
            .field("idx", &self.idx)
            .field("editing", &self.editing)
            .field("edit_buffer", &edit_buffer)
            .finish()
    }
}

impl CapabilitySettingsPanel {
    pub(crate) fn new(capability: &str, cfg: &Config, registry: &Registry) -> Self {
        let settings = instantiate_all(cfg, registry)
            .into_iter()
            .find(|candidate| candidate.name() == capability)
            .map_or_else(Vec::new, |candidate| candidate.settings().to_vec());
        Self::from_settings(capability, settings, cfg)
    }

    fn from_settings(capability: &str, settings: Vec<CapabilitySetting>, cfg: &Config) -> Self {
        let values = settings
            .iter()
            .map(|setting| {
                Self::retained_value(
                    *setting,
                    cfg.capability_config_value(capability, setting.key()),
                )
            })
            .collect();
        Self {
            capability: capability.to_string(),
            settings,
            values,
            idx: 0,
            editing: false,
            edit_buffer: String::new(),
        }
    }

    pub(crate) const fn is_editing(&self) -> bool {
        self.editing
    }

    /// Retain only presence for secrets. The real value stays in Config and a
    /// newly entered value is cleared from `edit_buffer` on save, so panel
    /// state and its Debug representation cannot expose credentials.
    fn retained_value(setting: CapabilitySetting, value: Option<&serde_json::Value>) -> String {
        let value = value.and_then(|value| setting.value_text(value));
        if setting.sensitive() {
            if value.is_some_and(|value| !value.is_empty()) {
                "<set>".to_string()
            } else {
                String::new()
            }
        } else {
            value.unwrap_or_default()
        }
    }

    pub(crate) fn paste(&mut self, s: &str) {
        if self.editing {
            super::paste_into_buffer(&mut self.edit_buffer, s);
        }
    }

    fn row_count(&self) -> usize {
        self.settings.len()
    }

    fn row_label(&self, idx: usize) -> String {
        self.settings
            .get(idx)
            .map_or_else(String::new, |setting| format::label(setting.label()))
    }

    fn row_value(&self, idx: usize) -> String {
        let Some(setting) = self.settings.get(idx).copied() else {
            return String::new();
        };
        let value = self.values.get(idx).map_or("", String::as_str);
        if setting.sensitive() {
            if value.is_empty() {
                Unset::NotSet.render()
            } else {
                Unset::Secret.render()
            }
        } else if value.is_empty() {
            Unset::Default(Some(&setting.default().display())).render()
        } else {
            value.to_string()
        }
    }

    fn editing_value(&self, idx: usize) -> String {
        if self
            .settings
            .get(idx)
            .is_some_and(|setting| setting.sensitive())
        {
            "*".repeat(crate::ui_text::display_width(&self.edit_buffer))
        } else {
            self.edit_buffer.clone()
        }
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config) {
        let (b, f) = split_panel(area);
        let mut lines: Vec<Line<'static>> = Vec::new();
        for i in 0..self.row_count() {
            let is_sel = i == self.idx;
            let value = if self.editing && is_sel {
                self.editing_value(i)
            } else {
                self.row_value(i)
            };
            let value_color = if self.editing && is_sel {
                theme().accent
            } else {
                theme().hint
            };
            lines.push(edit_field_line(
                &self.row_label(i),
                LABEL_W,
                is_sel,
                self.editing && is_sel,
                value,
                value_color,
                b.width as usize,
            ));
        }
        super::render_panel_lines(frame, b, lines);

        if self.editing {
            super::set_cursor_at_field_end(
                frame,
                b,
                self.idx,
                &self.editing_value(self.idx),
                LABEL_W,
            );
        }
        self.keymap().render_hint_row(frame, f);
    }

    pub(crate) fn keymap(&self) -> Keymap {
        if self.is_editing() {
            Keymap::field()
        } else if self.settings.is_empty() {
            Keymap::sheet(vec![CLOSE])
        } else {
            Keymap::sheet(vec![MOVE, Binding::new(USE_ROW, Action::Edit), CLOSE])
        }
    }

    pub(crate) fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        if self.editing {
            return match key.code {
                KeyCode::Enter => {
                    let raw = std::mem::take(&mut self.edit_buffer);
                    let capability = self.capability.clone();
                    let Some(setting) = self.settings.get(self.idx).copied() else {
                        self.editing = false;
                        return PanelAction::None;
                    };
                    let value = setting.normalize_input(&raw);
                    super::apply_config_change(cfg, global_cfg, writer, |config| {
                        if let Some(value) = value.clone() {
                            config.set_capability_config_value(&capability, setting.key(), value);
                        } else {
                            config.remove_capability_config(&capability, setting.key());
                        }
                    });
                    self.values[self.idx] = Self::retained_value(setting, value.as_ref());
                    self.editing = false;
                    PanelAction::ReloadConfig
                }
                KeyCode::Esc => {
                    self.editing = false;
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
        if key.code != KeyCode::Enter && key.code != KeyCode::Char(' ') {
            return PanelAction::None;
        }
        let Some(setting) = self.settings.get(self.idx) else {
            return PanelAction::None;
        };
        self.editing = true;
        self.edit_buffer = if setting.sensitive() {
            String::new()
        } else {
            self.values.get(self.idx).cloned().unwrap_or_default()
        };
        PanelAction::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEYED_SETTINGS: &[CapabilitySetting] = &[
        CapabilitySetting::text("api_key", "API key", "", true),
        CapabilitySetting::positive_integer("max_results", "Max results per search", 10),
    ];
    const KEYLESS_SETTINGS: &[CapabilitySetting] = &[CapabilitySetting::positive_integer(
        "max_results",
        "Max results per search",
        10,
    )];

    fn panel() -> CapabilitySettingsPanel {
        CapabilitySettingsPanel::from_settings(
            "web-search-test",
            KEYED_SETTINGS.to_vec(),
            &Config::default(),
        )
    }

    #[test]
    fn paste_is_ignored_when_not_editing() {
        let mut panel = panel();
        panel.paste("secret");
        assert!(panel.edit_buffer.is_empty());
    }

    #[test]
    fn paste_appends_into_active_field_without_saving() {
        let mut panel = panel();
        panel.editing = true;
        panel.paste("exa-");
        panel.paste("key\n");
        assert_eq!(panel.edit_buffer, "exa-key");
        assert!(panel.editing);
    }

    #[test]
    fn keyless_panel_has_only_result_limit() {
        let panel = CapabilitySettingsPanel::from_settings(
            "web-search-test",
            KEYLESS_SETTINGS.to_vec(),
            &Config::default(),
        );
        assert_eq!(panel.row_count(), 1);
        assert_eq!(panel.settings[0].key(), "max_results");
        assert_eq!(panel.row_label(0), "Max results per search");
        assert!(format::is_label(&panel.row_label(0)));
        assert!(LABEL_W >= panel.row_label(0).chars().count() + 2);
        assert_eq!(panel.row_value(0), "10  default");
    }

    #[test]
    fn typed_setting_normalizes_positive_integers_or_resets() {
        let setting = KEYLESS_SETTINGS[0];
        assert_eq!(setting.normalize_input(" 15 "), Some(serde_json::json!(15)));
        assert_eq!(setting.normalize_input("0"), None);
        assert_eq!(setting.normalize_input("many"), None);
        assert_eq!(setting.normalize_input(""), None);
    }

    #[test]
    fn sensitive_values_and_edit_buffers_are_redacted_from_panel_state_debug() {
        let mut cfg = Config::default();
        cfg.set_capability_config_str("web-search-test", "api_key", "super-secret-key");
        let mut panel = CapabilitySettingsPanel::from_settings(
            "web-search-test",
            KEYED_SETTINGS.to_vec(),
            &cfg,
        );

        assert_eq!(panel.row_value(0), "••••••••  set");
        assert!(!panel.values[0].contains("super-secret-key"));
        assert!(!format!("{panel:?}").contains("super-secret-key"));

        panel.editing = true;
        panel.edit_buffer = "new-secret-key".to_string();
        let debug = format!("{panel:?}");
        assert!(!debug.contains("new-secret-key"));
        assert!(debug.contains("<redacted>"));
    }
}
