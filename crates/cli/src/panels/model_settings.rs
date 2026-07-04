//! `ModelSettingsPanel`: edit the per `provider:model` sampling settings
//! (temperature, `max_tokens`, `top_p`, …) for the active model.
//!
//! These live under `providers.<provider>.models.<model>` (read via
//! `Config::model_settings`, written via `Config::set_model_settings`) — the
//! single source of truth read by `resolve_model`. Unlike thinking (a live
//! capability), the
//! provider bakes settings in at construction, so each change persists and
//! returns [`PanelAction::ReloadConfig`] to rebuild the bundle (mirrors how the
//! provider-edit panel applies `api_key`/`base_url`).

use std::sync::Arc;

use crate::config_writer::ConfigWriter;
use crate::runtime::terminal::Frame;
use config::{Config, ModelSettings, AGENT_DEFAULT_TEMPERATURE};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use super::{
    edit_field_line, handle_arrow_navigation, handle_text_edit_input, render_hints,
    set_cursor_at_field_end, split_panel, PanelAction, DIM_COLOR, PRIMARY, SECONDARY,
};

/// Padded label column width for this panel's edit-field rows.
const LABEL_W: usize = 18;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Field {
    ContextWindow,
    Temperature,
    MaxTokens,
    TopP,
    TopK,
    Seed,
    PresencePenalty,
    FrequencyPenalty,
    StopSequences,
}

/// Editable fields, in display order, with the label shown.
const FIELDS: &[(Field, &str)] = &[
    (Field::ContextWindow, "context_window"),
    (Field::Temperature, "temperature"),
    (Field::MaxTokens, "max_tokens"),
    (Field::TopP, "top_p"),
    (Field::TopK, "top_k"),
    (Field::Seed, "seed"),
    (Field::PresencePenalty, "presence_penalty"),
    (Field::FrequencyPenalty, "frequency_penalty"),
    (Field::StopSequences, "stop_sequences"),
];

#[derive(Debug)]
pub(crate) struct ModelSettingsPanel {
    /// The `provider:model` key these settings belong to.
    model_id: String,
    /// Working copy, loaded from / written back to the model's nested block
    /// under `providers.<provider>.models.<model>`.
    settings: ModelSettings,
    idx: usize,
    editing: bool,
    edit_buffer: String,
}

impl ModelSettingsPanel {
    pub(crate) fn new(model_id: String, cfg: &Config) -> Self {
        let settings = cfg.model_settings(&model_id);
        Self {
            model_id,
            settings,
            idx: 0,
            editing: false,
            edit_buffer: String::new(),
        }
    }

    /// True while a field is being text-edited — so Esc cancels the edit
    /// instead of closing the panel.
    pub(crate) fn is_editing(&self) -> bool {
        self.editing
    }

    /// Insert a clipboard paste into the field being edited (no-op otherwise).
    pub(crate) fn paste(&mut self, s: &str) {
        if self.editing {
            super::paste_into_buffer(&mut self.edit_buffer, s);
        }
    }

    /// Total rows = the editable fields plus a trailing "Done" row.
    fn row_count(&self) -> usize {
        FIELDS.len() + 1
    }

    /// The displayed value for a field — its current setting, or `(unset)`.
    fn display_value(&self, field: Field) -> String {
        let s = &self.settings;
        match field {
            Field::ContextWindow => fmt_opt(s.context_window),
            // Temperature is the one field lulu defaults: an unset value still
            // sends `AGENT_DEFAULT_TEMPERATURE` on the wire, so show the
            // effective value rather than a bare "(unset)".
            Field::Temperature => match s.temperature {
                Some(v) => v.to_string(),
                None => format!("(unset → {AGENT_DEFAULT_TEMPERATURE})"),
            },
            Field::MaxTokens => fmt_opt(s.max_tokens),
            Field::TopP => fmt_opt(s.top_p),
            Field::TopK => fmt_opt(s.top_k),
            Field::Seed => fmt_opt(s.seed),
            Field::PresencePenalty => fmt_opt(s.presence_penalty),
            Field::FrequencyPenalty => fmt_opt(s.frequency_penalty),
            Field::StopSequences => match &s.stop_sequences {
                Some(v) if !v.is_empty() => v.join(", "),
                _ => "(unset)".to_string(),
            },
        }
    }

    /// The text seeded into the edit buffer (empty when unset).
    fn edit_seed(&self, field: Field) -> String {
        let v = self.display_value(field);
        // Both "(unset)" and the temperature's "(unset → 0.2)" hint mean "no
        // stored value" — start the edit buffer empty rather than seeding the
        // hint text.
        if v.starts_with("(unset") {
            String::new()
        } else {
            v
        }
    }

    /// Apply a parsed value to a field. Returns true if the settings changed
    /// (empty input clears to `None`; an unparseable value leaves it untouched).
    fn commit(&mut self, field: Field, buf: &str) -> bool {
        let t = buf.trim();
        let s = &mut self.settings;
        match field {
            Field::ContextWindow => set_parsed(&mut s.context_window, t),
            Field::Temperature => set_f64(&mut s.temperature, t),
            Field::TopP => set_f64(&mut s.top_p, t),
            Field::PresencePenalty => set_f64(&mut s.presence_penalty, t),
            Field::FrequencyPenalty => set_f64(&mut s.frequency_penalty, t),
            Field::MaxTokens => set_parsed(&mut s.max_tokens, t),
            Field::TopK => set_parsed(&mut s.top_k, t),
            Field::Seed => set_parsed(&mut s.seed, t),
            Field::StopSequences => set_stops(&mut s.stop_sequences, t),
        }
    }

    /// Persist the working settings under `providers.<p>.models.<model>`
    /// (the accessor removes the entry when empty, to keep the file clean).
    fn persist(&self, cfg: &mut Arc<Config>, global_cfg: &mut Arc<Config>, writer: &ConfigWriter) {
        let model_id = self.model_id.clone();
        let settings = self.settings.clone();
        super::apply_config_change(cfg, global_cfg, writer, |c| {
            c.set_model_settings(&model_id, settings.clone());
        });
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config) {
        let (b, f) = split_panel(area);
        let mut lines: Vec<Line<'static>> = Vec::new();

        for (i, (field, label)) in FIELDS.iter().enumerate() {
            let is_sel = i == self.idx;
            let is_editing = self.editing && is_sel;
            let value = if is_editing {
                self.edit_buffer.clone()
            } else {
                self.display_value(*field)
            };
            let value_color = if is_editing { PRIMARY } else { DIM_COLOR };
            lines.push(edit_field_line(label, LABEL_W, is_sel, value, value_color));
        }

        // Trailing "Save changes" row (settings already persist per field; this
        // is the consistent back-to-list affordance, matching the provider editor).
        let done_sel = self.idx == FIELDS.len();
        lines.push(Line::from(vec![
            super::prefix_span(done_sel),
            Span::styled(
                "Save changes".to_string(),
                Style::default()
                    .fg(if done_sel { PRIMARY } else { SECONDARY })
                    .add_modifier(Modifier::BOLD),
            ),
        ]));

        frame.render_widget(Paragraph::new(lines), b);

        if self.editing {
            set_cursor_at_field_end(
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
                &[
                    ("↑↓", "navigate"),
                    ("↵", "edit / save"),
                    ("esc/←", "back"),
                    ("⌫", "clear field"),
                ],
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
        if self.editing {
            return match key.code {
                KeyCode::Enter => {
                    let buf = std::mem::take(&mut self.edit_buffer);
                    self.editing = false;
                    let field = FIELDS[self.idx].0;
                    if self.commit(field, &buf) {
                        self.persist(cfg, global_cfg, writer);
                        // Settings are baked in at resolve time, so rebuild the
                        // bundle for the change to take effect.
                        PanelAction::ReloadConfig
                    } else {
                        PanelAction::None
                    }
                }
                KeyCode::Esc => {
                    self.editing = false;
                    self.edit_buffer.clear();
                    PanelAction::None
                }
                _ => {
                    handle_text_edit_input(key, &mut self.edit_buffer);
                    PanelAction::None
                }
            };
        }

        // ── navigation mode ─────────────────────────────────────────────────
        let rows = self.row_count();
        if handle_arrow_navigation(key, &mut self.idx, rows) {
            return PanelAction::None;
        }
        if key.code == KeyCode::Enter {
            if self.idx == FIELDS.len() {
                return PanelAction::CloseWithMessage(format!(
                    "Saved model settings for {}.",
                    self.model_id
                ));
            }
            self.editing = true;
            self.edit_buffer = self.edit_seed(FIELDS[self.idx].0);
        }
        PanelAction::None
    }
}

/// Format an optional value for display, or `(unset)` when `None`.
fn fmt_opt<T: ToString>(v: Option<T>) -> String {
    v.map_or_else(|| "(unset)".to_string(), |x| x.to_string())
}

/// Set a float slot from text: empty clears, a finite parse sets, otherwise
/// leave untouched. Returns whether the slot changed.
fn set_f64(slot: &mut Option<f64>, t: &str) -> bool {
    if t.is_empty() {
        *slot = None;
        return true;
    }
    match t.parse::<f64>() {
        Ok(v) if v.is_finite() => {
            *slot = Some(v);
            true
        }
        _ => false,
    }
}

/// Set an integer slot from text via `FromStr`: empty clears to `None`, a
/// successful parse sets, an unparseable value leaves it untouched. Returns
/// whether the slot changed. Shared by the `usize` / `u32` / `i64` fields
/// (`set_f64` stays separate for its `is_finite` guard).
fn set_parsed<T: std::str::FromStr>(slot: &mut Option<T>, t: &str) -> bool {
    if t.is_empty() {
        *slot = None;
        return true;
    }
    match t.parse::<T>() {
        Ok(v) => {
            *slot = Some(v);
            true
        }
        Err(_) => false,
    }
}

/// Set the stop-sequences slot from comma-separated text. Empty (or all-blank)
/// clears it; otherwise each non-blank, trimmed segment becomes an entry.
fn set_stops(slot: &mut Option<Vec<String>>, t: &str) -> bool {
    let seqs: Vec<String> = t
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    *slot = if seqs.is_empty() { None } else { Some(seqs) };
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> ModelSettingsPanel {
        ModelSettingsPanel {
            model_id: "openai:m".into(),
            settings: ModelSettings::default(),
            idx: 0,
            editing: false,
            edit_buffer: String::new(),
        }
    }

    #[test]
    fn commit_parses_sets_and_clears() {
        let mut p = panel();
        assert!(p.commit(Field::Temperature, "0.2"));
        assert_eq!(p.settings.temperature, Some(0.2));
        assert!(p.commit(Field::MaxTokens, "2048"));
        assert_eq!(p.settings.max_tokens, Some(2048));
        // Empty clears to None.
        assert!(p.commit(Field::Temperature, ""));
        assert_eq!(p.settings.temperature, None);
        // Unparseable leaves the value untouched and reports "no change".
        p.settings.top_k = Some(40);
        assert!(!p.commit(Field::TopK, "abc"));
        assert_eq!(p.settings.top_k, Some(40));
    }

    #[test]
    fn stop_sequences_round_trip_and_clear() {
        let mut p = panel();
        assert!(p.commit(Field::StopSequences, "END, STOP ,, done"));
        assert_eq!(
            p.settings.stop_sequences,
            Some(vec!["END".into(), "STOP".into(), "done".into()])
        );
        assert_eq!(p.display_value(Field::StopSequences), "END, STOP, done");
        assert!(p.commit(Field::StopSequences, "   "));
        assert_eq!(p.settings.stop_sequences, None);
    }

    #[test]
    fn integer_field_rejects_float() {
        let mut p = panel();
        assert!(!p.commit(Field::MaxTokens, "0.5"));
        assert_eq!(p.settings.max_tokens, None);
    }
}
