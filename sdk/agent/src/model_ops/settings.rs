//! The sampling settings of one `provider:model` (temperature, max tokens,
//! top p, …): which there are, how each reads as text and takes text, and the
//! save.
//!
//! They live under `providers.<provider>.models.<model>` (read with
//! `Config::model_settings`, written with `Config::set_model_settings`), the
//! one place `resolve_model` reads. The provider bakes them in when it is
//! built, so a change that was made asks the frontend to rebuild the bundle.

use std::sync::Arc;

use config::{Config, ModelRef, ModelSettings};

use crate::config_writer::{apply_config_change, ConfigWriter};

/// One sampling setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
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
    pub const ALL: [Self; 10] = [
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
    pub const fn label(self) -> &'static str {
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

    pub fn of(row: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|field| field.label() == row)
    }

    /// The field's stored value as text; `None` when it is unset.
    pub fn stored(self, settings: &ModelSettings) -> Option<String> {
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
    pub fn commit(self, settings: &mut ModelSettings, text: &str) -> bool {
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

    pub const fn detail(self) -> &'static str {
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

/// Enter in the field named `label` (a [`Field::label`]): save `text` as
/// `model`'s setting. Whether anything changed, so the frontend rebuilds the
/// bundle: an unknown field or an unparseable value changes nothing.
pub fn save(
    model: &ModelRef,
    label: &str,
    text: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> bool {
    let Some(field) = Field::of(label) else {
        return false;
    };
    let mut settings = cfg.model_settings(model);
    if !field.commit(&mut settings, text) {
        return false;
    }
    // The accessor drops an empty entry, keeping the file clean.
    apply_config_change(cfg, global_cfg, writer, |c| {
        c.set_model_settings(model, settings.clone());
    });
    true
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
}
