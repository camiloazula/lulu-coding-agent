//! `ModelSettings` — the unified, provider-agnostic bag of per-request model
//! knobs (temperature, sampling, output cap, …), modelled after Pydantic-AI's
//! `ModelSettings`.
//!
//! Every field is `Option`: `None` means "don't send it" (let the endpoint
//! decide), so the struct is a faithful projection of what the user configured —
//! nothing is invented here or in provider code. The **single source of truth**
//! is lulu's config, keyed per `provider:model` (see `config::Config::model_settings`);
//! the resolver reads it and hands it to the model via `with_settings`, and each
//! provider emits only the subset its wire API supports.

use serde::{Deserialize, Serialize};

/// Per-request model knobs. See the module docs. All `None` = an empty bag that
/// emits nothing (pure passthrough).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelSettings {
    /// Sampling temperature. Lower = more deterministic; a low value curbs the
    /// malformed tool calls weak models emit. Both providers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    /// Max output tokens to generate. Both providers (Anthropic requires it on
    /// the wire, so it has its own protocol floor when this is unset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    /// Nucleus-sampling cutoff. Both providers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    /// Top-k sampling cutoff. Anthropic (`OpenAI` ignores it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u32>,
    /// RNG seed for (best-effort) reproducible output. `OpenAI`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<i64>,
    /// Sequences that stop generation. Both providers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_sequences: Option<Vec<String>>,
    /// Penalize tokens by prior presence. `OpenAI`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence_penalty: Option<f64>,
    /// Penalize tokens by frequency. `OpenAI`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_penalty: Option<f64>,
    /// Context-window size lulu assumes for this model (drives compaction,
    /// shedding, the usage gauge). Config-only — it is NOT sent on the wire;
    /// the provider's `limits()` puts this window first when set, else a
    /// discovered/provider-known value. If a custom endpoint does not advertise
    /// one, the effective window remains unknown rather than guessed.
    /// `None` uses provider discovery or known model-family facts; `Some(0)`
    /// explicitly forces the same unknown/defer-to-provider behavior.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<usize>,
    /// Tokens a reply may spend thinking, on top of the room held for the
    /// answer (the plan's `max_tokens` is that room plus this; a configured
    /// `max_tokens` is that room). Config-only, like `context_window`: the
    /// engine's cap carries it where the engine has one, and the client-side
    /// cut-off stops a stream that thinks past it, where the engine can turn
    /// thinking off. `None` is the plan's default, a quarter of
    /// the model's output cap (at most half the window; the plain reply where
    /// there is no cap).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_budget: Option<usize>,
}

impl ModelSettings {
    /// True when no field is set — the provider should emit nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == ModelSettings::default()
    }

    /// Overlay `other`'s set (`Some`) fields onto `self`, leaving `self`'s other
    /// fields intact. Used to merge a project config's per-model tweak onto the
    /// global config's bag without dropping the global's other knobs.
    pub fn merge_from(&mut self, other: ModelSettings) {
        overlay(&mut self.temperature, other.temperature);
        overlay(&mut self.max_tokens, other.max_tokens);
        overlay(&mut self.top_p, other.top_p);
        overlay(&mut self.top_k, other.top_k);
        overlay(&mut self.seed, other.seed);
        overlay(&mut self.stop_sequences, other.stop_sequences);
        overlay(&mut self.presence_penalty, other.presence_penalty);
        overlay(&mut self.frequency_penalty, other.frequency_penalty);
        overlay(&mut self.context_window, other.context_window);
        overlay(&mut self.reasoning_budget, other.reasoning_budget);
    }
}

/// Overlay a set (`Some`) `src` field onto `dst`, leaving `dst` intact when
/// `src` is `None`. The per-field primitive of [`ModelSettings::merge_from`].
fn overlay<T>(dst: &mut Option<T>, src: Option<T>) {
    if src.is_some() {
        *dst = src;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_settings_serialize_to_empty_object() {
        // `skip_serializing_if` keeps unset keys out of the persisted config.
        let json = serde_json::to_value(ModelSettings::default()).unwrap();
        assert_eq!(json, serde_json::json!({}));
        assert!(ModelSettings::default().is_empty());
    }

    #[test]
    fn round_trips_only_set_fields() {
        let s = ModelSettings {
            temperature: Some(0.2),
            max_tokens: Some(2048),
            ..ModelSettings::default()
        };
        let json = serde_json::to_value(&s).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "temperature": 0.2, "max_tokens": 2048 })
        );
        let back: ModelSettings = serde_json::from_value(json).unwrap();
        assert_eq!(back, s);
        assert!(!s.is_empty());
    }

    #[test]
    fn merge_from_overlays_only_set_fields() {
        let mut base = ModelSettings {
            temperature: Some(0.5),
            max_tokens: Some(100),
            ..ModelSettings::default()
        };
        base.merge_from(ModelSettings {
            top_p: Some(0.9),
            max_tokens: Some(200),
            ..ModelSettings::default()
        });
        assert_eq!(base.temperature, Some(0.5), "untouched field kept");
        assert_eq!(base.max_tokens, Some(200), "overlay overrides set field");
        assert_eq!(base.top_p, Some(0.9), "overlay adds new field");
    }
}
