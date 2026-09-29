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
use agent::config::{Config, ModelRef, ModelSettings, AGENT_DEFAULT_TEMPERATURE};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{layout::Rect, text::Line};

use super::{
    edit_field_line, handle_arrow_navigation, handle_text_edit_input, set_cursor_at_field_end,
    split_panel, PanelAction, BACK, MOVE,
};
use crate::format::Unset;
use crate::keymap::{Action, Binding, Key, Keymap};
use crate::theme::theme;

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
    (Field::ContextWindow, "Context window"),
    (Field::Temperature, "Temperature"),
    (Field::MaxTokens, "Max tokens"),
    (Field::TopP, "Top p"),
    (Field::TopK, "Top k"),
    (Field::Seed, "Seed"),
    (Field::PresencePenalty, "Presence penalty"),
    (Field::FrequencyPenalty, "Frequency penalty"),
    (Field::StopSequences, "Stop sequences"),
];

#[derive(Debug)]
pub(crate) struct ModelSettingsPanel {
    /// The `provider:model` key these settings belong to.
    model: ModelRef,
    /// Working copy, loaded from / written back to the model's nested block
    /// under `providers.<provider>.models.<model>`.
    settings: ModelSettings,
    idx: usize,
    editing: bool,
    edit_buffer: String,
}

impl ModelSettingsPanel {
    pub(crate) fn new(model: ModelRef, cfg: &Config) -> Self {
        let settings = cfg.model_settings(&model);
        Self {
            model,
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

    /// Every row is an immediately-persisted editable field.
    fn row_count(&self) -> usize {
        FIELDS.len()
    }

    /// A field's stored value as text, `None` when it is unset.
    fn stored_value(&self, field: Field) -> Option<String> {
        fn text<T: ToString>(value: Option<T>) -> Option<String> {
            value.map(|value| value.to_string())
        }
        let s = &self.settings;
        match field {
            Field::ContextWindow => text(s.context_window),
            Field::Temperature => text(s.temperature),
            Field::MaxTokens => text(s.max_tokens),
            Field::TopP => text(s.top_p),
            Field::TopK => text(s.top_k),
            Field::Seed => text(s.seed),
            Field::PresencePenalty => text(s.presence_penalty),
            Field::FrequencyPenalty => text(s.frequency_penalty),
            Field::StopSequences => s
                .stop_sequences
                .as_ref()
                .filter(|stops| !stops.is_empty())
                .map(|stops| stops.join(", ")),
        }
    }

    /// The displayed value for a field: its setting, else `not set`.
    /// Temperature is the one field lulu defaults: an unset value still sends
    /// `AGENT_DEFAULT_TEMPERATURE` on the wire, so it shows `0.2  default`.
    fn display_value(&self, field: Field) -> String {
        self.stored_value(field).unwrap_or_else(|| match field {
            Field::Temperature => {
                Unset::Default(Some(&AGENT_DEFAULT_TEMPERATURE.to_string())).render()
            }
            _ => Unset::NotSet.render(),
        })
    }

    /// The text seeded into the edit buffer (empty when unset).
    fn edit_seed(&self, field: Field) -> String {
        self.stored_value(field).unwrap_or_default()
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
        let model = self.model.clone();
        let settings = self.settings.clone();
        super::apply_config_change(cfg, global_cfg, writer, |c| {
            c.set_model_settings(&model, settings.clone());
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
            let value_color = if is_editing {
                theme().accent
            } else {
                theme().hint
            };
            lines.push(edit_field_line(
                label,
                LABEL_W,
                is_sel,
                is_editing,
                value,
                value_color,
                b.width as usize,
            ));
        }

        super::render_panel_lines(frame, b, lines);

        if self.editing {
            set_cursor_at_field_end(frame, b, self.idx, &self.edit_buffer, LABEL_W);
        }
        self.keymap().render_hint_row(frame, f);
    }

    /// A sub-screen of `/model`: `esc` or `←` goes back to the provider tab
    /// (the model panel handles that step).
    pub(crate) fn keymap(&self) -> Keymap {
        if self.is_editing() {
            return Keymap::field();
        }
        Keymap::sheet(vec![MOVE, Binding::new(&[Key::ENTER], Action::Edit), BACK])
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
            self.editing = true;
            self.edit_buffer = self.edit_seed(FIELDS[self.idx].0);
        }
        PanelAction::None
    }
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
            model: ModelRef::new(agent::config::Provider::OpenAi, "m"),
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
    fn unset_fields_say_not_set_or_their_default_and_labels_are_sentence_case() {
        let mut p = panel();
        assert_eq!(p.display_value(Field::MaxTokens), "not set");
        assert_eq!(p.display_value(Field::StopSequences), "not set");
        assert_eq!(p.display_value(Field::Temperature), "0.2  default");
        assert_eq!(
            p.edit_seed(Field::Temperature),
            "",
            "the default is not seeded"
        );
        p.settings.temperature = Some(0.7);
        assert_eq!(p.display_value(Field::Temperature), "0.7");
        assert_eq!(p.edit_seed(Field::Temperature), "0.7");
        for (_, label) in FIELDS {
            assert!(crate::format::is_label(label), "{label}");
        }
    }

    #[test]
    fn integer_field_rejects_float() {
        let mut p = panel();
        assert!(!p.commit(Field::MaxTokens, "0.5"));
        assert_eq!(p.settings.max_tokens, None);
    }

    #[test]
    fn every_row_is_an_editable_field_with_no_save_action() {
        let mut p = panel();
        assert_eq!(p.row_count(), FIELDS.len());
        p.idx = FIELDS.len() - 1;

        let mut cfg = Arc::new(Config::default());
        let mut global_cfg = cfg.clone();
        let writer = ConfigWriter::test_sink();
        let action = p.handle_key(
            KeyEvent::from(KeyCode::Enter),
            &mut cfg,
            &mut global_cfg,
            &writer,
        );

        assert!(matches!(action, PanelAction::None));
        assert!(p.editing, "enter on the final row must edit, not close");
    }
}
