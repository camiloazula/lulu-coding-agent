//! The model settings sub-screen of the model sheet: the sampling settings
//! (temperature, max tokens, top p, …) of one `provider:model`.
//!
//! They live under `providers.<provider>.models.<model>` (read with
//! `Config::model_settings`, written with `Config::set_model_settings`), the
//! one place `resolve_model` reads. The provider bakes them in when it is
//! built, so each change is saved and answers [`PanelAction::ReloadConfig`]
//! to rebuild the bundle.

use std::sync::Arc;

use agent::config::{Config, ModelRef, ModelSettings, AGENT_DEFAULT_TEMPERATURE};

use super::super::sheet::Row;
use super::super::PanelAction;
use crate::format::Unset;
use agent::config_writer::ConfigWriter;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    ContextWindow,
    ReasoningBudget,
    Temperature,
    MaxTokens,
    TopP,
    TopK,
    Seed,
    PresencePenalty,
    FrequencyPenalty,
    StopSequences,
}

impl Field {
    const ALL: [Self; 10] = [
        Self::ContextWindow,
        Self::ReasoningBudget,
        Self::Temperature,
        Self::MaxTokens,
        Self::TopP,
        Self::TopK,
        Self::Seed,
        Self::PresencePenalty,
        Self::FrequencyPenalty,
        Self::StopSequences,
    ];

    /// Its row's label, which is also the row's id.
    const fn label(self) -> &'static str {
        match self {
            Self::ContextWindow => "Context window",
            Self::ReasoningBudget => "Reasoning budget",
            Self::Temperature => "Temperature",
            Self::MaxTokens => "Max tokens",
            Self::TopP => "Top p",
            Self::TopK => "Top k",
            Self::Seed => "Seed",
            Self::PresencePenalty => "Presence penalty",
            Self::FrequencyPenalty => "Frequency penalty",
            Self::StopSequences => "Stop sequences",
        }
    }

    fn of(row: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|field| field.label() == row)
    }

    /// The field's stored value as text; `None` when it is unset.
    fn stored(self, settings: &ModelSettings) -> Option<String> {
        fn text<T: ToString>(value: Option<T>) -> Option<String> {
            value.map(|value| value.to_string())
        }
        let s = settings;
        match self {
            Self::ContextWindow => text(s.context_window),
            Self::ReasoningBudget => text(s.reasoning_budget),
            Self::Temperature => text(s.temperature),
            Self::MaxTokens => text(s.max_tokens),
            Self::TopP => text(s.top_p),
            Self::TopK => text(s.top_k),
            Self::Seed => text(s.seed),
            Self::PresencePenalty => text(s.presence_penalty),
            Self::FrequencyPenalty => text(s.frequency_penalty),
            Self::StopSequences => s
                .stop_sequences
                .as_ref()
                .filter(|stops| !stops.is_empty())
                .map(|stops| stops.join(", ")),
        }
    }

    /// Set the field from `text`. Whether the settings changed: empty clears
    /// the field, an unparseable value leaves it as it was.
    fn commit(self, settings: &mut ModelSettings, text: &str) -> bool {
        let text = text.trim();
        let s = settings;
        match self {
            Self::ContextWindow => set_parsed(&mut s.context_window, text),
            Self::ReasoningBudget => set_parsed(&mut s.reasoning_budget, text),
            Self::Temperature => set_f64(&mut s.temperature, text),
            Self::TopP => set_f64(&mut s.top_p, text),
            Self::PresencePenalty => set_f64(&mut s.presence_penalty, text),
            Self::FrequencyPenalty => set_f64(&mut s.frequency_penalty, text),
            Self::MaxTokens => set_parsed(&mut s.max_tokens, text),
            Self::TopK => set_parsed(&mut s.top_k, text),
            Self::Seed => set_parsed(&mut s.seed, text),
            Self::StopSequences => set_stops(&mut s.stop_sequences, text),
        }
    }

    const fn detail(self) -> &'static str {
        match self {
            Self::ContextWindow => "Tokens the model reads at most; empty asks the server.",
            Self::ReasoningBudget => {
                "Tokens a reply may spend thinking, on top of the answer's room; empty is a quarter of the output cap. A set Max tokens is the answer's room."
            }
            Self::StopSequences => "Comma-separated; the reply ends at the first one.",
            _ => "Empty uses the provider's default.",
        }
    }
}

/// One value row per field, as `model`'s settings stand in `cfg`.
pub(super) fn rows(model: &ModelRef, cfg: &Config) -> Vec<Row> {
    let settings = cfg.model_settings(model);
    // Temperature is the one field lulu defaults: unset, it still sends
    // `AGENT_DEFAULT_TEMPERATURE`.
    let temperature = AGENT_DEFAULT_TEMPERATURE.to_string();
    Field::ALL
        .into_iter()
        .map(|field| {
            let unset = if field == Field::Temperature {
                Unset::Default(Some(&temperature))
            } else {
                Unset::NotSet
            };
            Row::value(
                field.label(),
                field.label(),
                field.stored(&settings).as_deref(),
                unset,
            )
            .detail(field.detail())
        })
        .collect()
}

/// Enter in the field of `row`: save `text` as `model`'s setting, and
/// rebuild the bundle when it changed.
pub(super) fn save(
    model: &ModelRef,
    row: &str,
    text: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> PanelAction {
    let Some(field) = Field::of(row) else {
        return PanelAction::None;
    };
    let mut settings = cfg.model_settings(model);
    if !field.commit(&mut settings, text) {
        return PanelAction::None;
    }
    // The accessor drops an empty entry, keeping the file clean.
    agent::config_writer::apply_config_change(cfg, global_cfg, writer, |c| {
        c.set_model_settings(model, settings.clone());
    });
    PanelAction::ReloadConfig
}

/// Set a float slot from text: empty clears, a finite parse sets, otherwise
/// leave untouched. Returns whether the slot changed.
fn set_f64(slot: &mut Option<f64>, text: &str) -> bool {
    if text.is_empty() {
        *slot = None;
        return true;
    }
    match text.parse::<f64>() {
        Ok(value) if value.is_finite() => {
            *slot = Some(value);
            true
        }
        _ => false,
    }
}

/// Set an integer slot from text via `FromStr`: empty clears to `None`, a
/// successful parse sets, an unparseable value leaves it untouched. Returns
/// whether the slot changed. Shared by the `usize` / `u32` / `i64` fields
/// (`set_f64` stays separate for its `is_finite` guard).
fn set_parsed<T: std::str::FromStr>(slot: &mut Option<T>, text: &str) -> bool {
    if text.is_empty() {
        *slot = None;
        return true;
    }
    match text.parse::<T>() {
        Ok(value) => {
            *slot = Some(value);
            true
        }
        Err(_) => false,
    }
}

/// Set the stop-sequences slot from comma-separated text. Empty (or all-blank)
/// clears it; otherwise each non-blank, trimmed segment becomes an entry.
fn set_stops(slot: &mut Option<Vec<String>>, text: &str) -> bool {
    let stops: Vec<String> = text
        .split(',')
        .map(str::trim)
        .filter(|stop| !stop.is_empty())
        .map(str::to_owned)
        .collect();
    *slot = if stops.is_empty() { None } else { Some(stops) };
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::sheet::RowKind;

    fn model() -> ModelRef {
        ModelRef::new(agent::config::ProviderName::openai(), "m")
    }

    #[test]
    fn commit_parses_sets_and_clears() {
        let mut s = ModelSettings::default();
        assert!(Field::Temperature.commit(&mut s, "0.2"));
        assert_eq!(s.temperature, Some(0.2));
        assert!(Field::MaxTokens.commit(&mut s, "2048"));
        assert_eq!(s.max_tokens, Some(2048));
        // Empty clears to None.
        assert!(Field::Temperature.commit(&mut s, ""));
        assert_eq!(s.temperature, None);
        // Unparseable leaves the value untouched and reports "no change".
        s.top_k = Some(40);
        assert!(!Field::TopK.commit(&mut s, "abc"));
        assert_eq!(s.top_k, Some(40));
    }

    #[test]
    fn stop_sequences_round_trip_and_clear() {
        let mut s = ModelSettings::default();
        assert!(Field::StopSequences.commit(&mut s, "END, STOP ,, done"));
        assert_eq!(
            s.stop_sequences,
            Some(vec!["END".into(), "STOP".into(), "done".into()])
        );
        assert_eq!(
            Field::StopSequences.stored(&s).as_deref(),
            Some("END, STOP, done")
        );
        assert!(Field::StopSequences.commit(&mut s, "   "));
        assert_eq!(s.stop_sequences, None);
    }

    #[test]
    fn integer_field_rejects_float() {
        let mut s = ModelSettings::default();
        assert!(!Field::MaxTokens.commit(&mut s, "0.5"));
        assert_eq!(s.max_tokens, None);
    }

    /// Unset fields say `not set`, temperature its default (the default is
    /// not the field's text: editing starts empty); labels are sentence case.
    #[test]
    fn the_rows_say_not_set_or_the_default_and_edit_the_stored_value() {
        let value = |rows: &[Row], field: Field| {
            rows.iter()
                .find(|row| row.id == field.label())
                .map(|row| row.kind.clone())
                .unwrap()
        };
        let mut cfg = Config::default();
        let rows_now = rows(&model(), &cfg);
        assert_eq!(rows_now.len(), Field::ALL.len());
        assert_eq!(
            value(&rows_now, Field::MaxTokens),
            RowKind::Value {
                value: None,
                unset: "not set".to_string()
            }
        );
        assert_eq!(
            value(&rows_now, Field::Temperature),
            RowKind::Value {
                value: None,
                unset: "0.2  default".to_string()
            }
        );
        cfg.set_model_settings(
            &model(),
            ModelSettings {
                temperature: Some(0.7),
                ..ModelSettings::default()
            },
        );
        assert!(matches!(
            value(&rows(&model(), &cfg), Field::Temperature),
            RowKind::Value { value: Some(value), .. } if value == "0.7"
        ));
        for field in Field::ALL {
            assert!(crate::format::is_label(field.label()), "{field:?}");
        }
    }

    /// A saved field is written under the model and rebuilds the bundle;
    /// an unparseable one changes nothing.
    #[test]
    fn saving_a_field_writes_the_models_settings() {
        let mut cfg = Arc::new(Config::default());
        let mut global = Arc::clone(&cfg);
        let writer = ConfigWriter::test_sink();
        let action = save(
            &model(),
            "Max tokens",
            " 4096 ",
            &mut cfg,
            &mut global,
            &writer,
        );
        assert!(matches!(action, PanelAction::ReloadConfig));
        assert_eq!(cfg.model_settings(&model()).max_tokens, Some(4096));
        assert_eq!(global.model_settings(&model()).max_tokens, Some(4096));

        let action = save(&model(), "Top k", "many", &mut cfg, &mut global, &writer);
        assert!(matches!(action, PanelAction::None));
        assert_eq!(cfg.model_settings(&model()).top_k, None);
        let action = save(&model(), "Nope", "1", &mut cfg, &mut global, &writer);
        assert!(matches!(action, PanelAction::None));
    }
}
