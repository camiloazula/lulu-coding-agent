//! `ProviderEditPanel`: edit API key, base URL, and model for a specific provider.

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

/// Padded label column width for this panel's edit-field rows.
const LABEL_W: usize = 14;

#[derive(Debug)]
pub(crate) struct ProviderEditPanel {
    name: String,
    idx: usize,
    /// Editing buffer for the currently-focused field (when in edit mode).
    editing: Option<EditField>,
    edit_buffer: String,
    api_key: String, // "(set)" / "(unset)" only shown — never the value
    base_url: String,
    /// Effective "constrain tool calls" state (the `OpenAI` strict-tools
    /// toggle). Only shown/editable for the `openai` provider.
    constrain_tools: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum EditField {
    ApiKey,
    BaseUrl,
}

impl ProviderEditPanel {
    pub(crate) fn new(name: String, cfg: &Config) -> Self {
        let has_api_key = cfg.api_key(&name).is_some();
        let base_url = cfg.provider_base_url(&name).unwrap_or_default();
        // Effective strict-tools state mirrors `resolve_model`: an explicit
        // `constrain_tools` flag wins, else the default is on for the cloud
        // endpoint (no custom base_url) and off for a custom/local one.
        let constrain_tools = cfg.constrain_tools(&name).unwrap_or(base_url.is_empty());
        Self {
            name,
            idx: 0,
            editing: None,
            edit_buffer: String::new(),
            api_key: if has_api_key { "(set)" } else { "(unset)" }.into(),
            base_url,
            constrain_tools,
        }
    }

    /// The "Tools" mode toggle (`strict` / `native`) is only meaningful on the
    /// `OpenAI` provider (strict-tools schema mode); the Anthropic protocol has
    /// no equivalent.
    fn shows_constrain(&self) -> bool {
        self.name == "openai"
    }

    fn rows(&self) -> Vec<&'static str> {
        if self.shows_constrain() {
            vec!["API key", "Base URL", "Tools", "Save changes"]
        } else {
            vec!["API key", "Base URL", "Save changes"]
        }
    }

    /// True while a field is being text-edited — consulted by `ActivePanel`
    /// so Esc cancels the edit instead of closing the panel.
    pub(crate) fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    /// Insert a clipboard paste into the field being edited (no-op otherwise).
    pub(crate) fn paste(&mut self, s: &str) {
        if self.editing.is_some() {
            super::paste_into_buffer(&mut self.edit_buffer, s);
        }
    }

    /// The provider this editor targets — the model panel uses it to re-fetch
    /// that provider's models after a settings save.
    pub(crate) fn provider_name(&self) -> &str {
        &self.name
    }

    fn current_value(&self, idx: usize) -> String {
        match idx {
            0 => self.api_key.clone(),
            1 => self.base_url.clone(),
            2 if self.shows_constrain() => {
                // `strict` = schema-enforced tool args; `native` = the model's
                // own unconstrained tool-calling.
                if self.constrain_tools {
                    "strict"
                } else {
                    "native"
                }
                .to_string()
            }
            _ => String::new(),
        }
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config) {
        let (b, f) = split_panel(area);

        let labels = self.rows();
        let mut lines: Vec<Line<'static>> = Vec::new();
        for (i, label) in labels.iter().enumerate() {
            let is_sel = i == self.idx;
            let is_editing = self.editing.is_some() && is_sel;

            let value: String = if is_editing {
                if self.editing == Some(EditField::ApiKey) {
                    // Mask while typing.
                    "*".repeat(self.edit_buffer.chars().count())
                } else {
                    self.edit_buffer.clone()
                }
            } else {
                self.current_value(i)
            };

            let value_color = if is_editing { PRIMARY } else { DIM_COLOR };
            lines.push(edit_field_line(label, LABEL_W, is_sel, value, value_color));
        }
        frame.render_widget(Paragraph::new(lines), b);

        // Park the real terminal cursor at the end of the edited field.
        if self.editing.is_some() {
            super::set_cursor_at_field_end(
                frame,
                b,
                self.idx,
                self.edit_buffer.chars().count(),
                LABEL_W,
            );
        }

        if self.editing.is_some() {
            render_hints(frame, f, &[("↵", "save field"), ("esc", "cancel edit")]);
        } else {
            render_hints(
                frame,
                f,
                &[("↑↓", "navigate"), ("↵", "edit / save"), ("esc/←", "back")],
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
        // ── editing mode ────────────────────────────────────────────────────
        if let Some(field) = self.editing {
            return match key.code {
                KeyCode::Enter => {
                    let val = std::mem::take(&mut self.edit_buffer);
                    let mut config_changed = false;
                    match field {
                        EditField::ApiKey => {
                            if !val.is_empty() {
                                let name = self.name.clone();
                                super::apply_config_change(cfg, global_cfg, writer, |c| {
                                    c.providers.entry(name.clone()).or_default().api_key =
                                        Some(val.clone().into());
                                });
                                self.api_key = "(set)".into();
                                config_changed = true;
                            }
                        }
                        EditField::BaseUrl => {
                            self.base_url.clone_from(&val);
                            let name = self.name.clone();
                            super::apply_config_change(cfg, global_cfg, writer, |c| {
                                let provider = c.providers.entry(name.clone()).or_default();
                                provider.base_url = (!val.is_empty()).then_some(val.clone());
                            });
                            config_changed = true;
                        }
                    }
                    self.editing = None;
                    // Push the new credentials into the running engine so
                    // the user doesn't have to restart to clear a 401.
                    if config_changed {
                        PanelAction::ReloadConfig
                    } else {
                        PanelAction::None
                    }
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

        // ── navigation mode ─────────────────────────────────────────────────
        let row_count = self.rows().len();
        if handle_arrow_navigation(key, &mut self.idx, row_count) {
            return PanelAction::None;
        }
        if key.code == KeyCode::Enter {
            // "Save changes" is always the last row (index varies with whether
            // the constraint row is shown).
            if self.idx == row_count - 1 {
                return PanelAction::CloseWithMessage(format!("Provider {} saved.", self.name));
            }
            match self.idx {
                0 => {
                    self.editing = Some(EditField::ApiKey);
                    self.edit_buffer.clear();
                }
                1 => {
                    self.editing = Some(EditField::BaseUrl);
                    self.edit_buffer = self.base_url.clone();
                }
                2 if self.shows_constrain() => {
                    // Toggle constrained tool calls and persist an explicit
                    // value; the engine rebuilds the provider on reload.
                    self.constrain_tools = !self.constrain_tools;
                    let name = self.name.clone();
                    let on = self.constrain_tools;
                    super::apply_config_change(cfg, global_cfg, writer, |c| {
                        c.providers.entry(name.clone()).or_default().constrain_tools = Some(on);
                    });
                    return PanelAction::ReloadConfig;
                }
                _ => {}
            }
        }
        PanelAction::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> ProviderEditPanel {
        ProviderEditPanel {
            name: "openai".into(),
            idx: 0,
            editing: None,
            edit_buffer: String::new(),
            api_key: "(unset)".into(),
            base_url: String::new(),
            constrain_tools: true,
        }
    }

    #[test]
    fn paste_is_ignored_when_not_editing() {
        // In navigation mode a stray paste must not silently mutate a field.
        let mut p = panel();
        p.paste("sk-secret");
        assert!(p.edit_buffer.is_empty());
    }

    #[test]
    fn paste_appends_into_active_field_without_saving() {
        let mut p = panel();
        p.editing = Some(EditField::ApiKey);
        p.paste("sk-abc");
        p.paste("def\n"); // trailing newline is stripped, not treated as save
        assert_eq!(p.edit_buffer, "sk-abcdef");
        assert!(p.editing.is_some(), "paste must not end the edit");
    }
}
