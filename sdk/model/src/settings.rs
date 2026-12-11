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

/// Seconds a stream may deliver no output before lulu stops waiting for it,
/// when no setting names one.
pub const DEFAULT_SILENCE_SECS: u64 = 180;
/// Seconds that cap any silent wait, including the extra first-output
/// allowance a large prompt earns, when no setting names one.
pub const DEFAULT_HARD_LIMIT_SECS: u64 = 600;
/// Seconds of first-output allowance each 1000 prompt tokens add on top of the
/// silence limit (the engine reads the prompt before it answers).
pub const FIRST_OUTPUT_SECS_PER_1K_TOKENS: u64 = 15;

/// How long lulu waits on a stream that delivers no output. Config-only: it is
/// never sent on the wire. Each field is `None` for "use the default"; `0`
/// turns the limit off (`silence_secs: 0` never cuts a silent stream,
/// `hard_limit_secs: 0` puts no ceiling on a silent wait).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamWatchdog {
    /// Seconds of silence, once output has started, after which the stream is
    /// cut. `0` = never cut for silence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silence_secs: Option<u64>,
    /// Seconds that cap any silent wait. `0` = no ceiling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hard_limit_secs: Option<u64>,
}

impl StreamWatchdog {
    /// This watchdog's set fields, with `fallback`'s filling the unset ones.
    #[must_use]
    pub fn or(self, fallback: Self) -> Self {
        Self {
            silence_secs: self.silence_secs.or(fallback.silence_secs),
            hard_limit_secs: self.hard_limit_secs.or(fallback.hard_limit_secs),
        }
    }
}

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
    /// cut-off holds a stream to it where the engine takes no budget (even one
    /// that takes effort levels and no budget: the stream is stopped at the
    /// budget and asked again a level lower, or with thinking off; on an
    /// engine with no level below and no off switch the stream is cut at the
    /// budget and the model is told). `None` is the plan's default, a quarter of
    /// the model's output cap (at most half the window; the plain reply where
    /// there is no cap).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_budget: Option<usize>,
    /// How long to wait on a stream that delivers no output. Config-only, like
    /// `context_window`: never sent on the wire. Overlaid field-wise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_watchdog: Option<StreamWatchdog>,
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
        if let Some(over) = other.stream_watchdog {
            self.stream_watchdog = Some(over.or(self.stream_watchdog.unwrap_or_default()));
        }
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
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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

    #[test]
    fn watchdog_or_fills_unset_fields_only() {
        let model = StreamWatchdog {
            silence_secs: Some(0),
            hard_limit_secs: None,
        };
        let provider = StreamWatchdog {
            silence_secs: Some(90),
            hard_limit_secs: Some(300),
        };
        assert_eq!(
            model.or(provider),
            StreamWatchdog {
                silence_secs: Some(0),
                hard_limit_secs: Some(300),
            },
            "an explicit 0 is a set value and wins"
        );
        assert_eq!(
            StreamWatchdog::default().or(StreamWatchdog::default()),
            StreamWatchdog::default()
        );
    }

    #[test]
    fn merge_from_overlays_the_watchdog_field_wise() {
        let mut base = ModelSettings {
            stream_watchdog: Some(StreamWatchdog {
                silence_secs: Some(60),
                hard_limit_secs: Some(400),
            }),
            ..ModelSettings::default()
        };
        base.merge_from(ModelSettings {
            stream_watchdog: Some(StreamWatchdog {
                silence_secs: Some(0),
                hard_limit_secs: None,
            }),
            ..ModelSettings::default()
        });
        assert_eq!(
            base.stream_watchdog,
            Some(StreamWatchdog {
                silence_secs: Some(0),
                hard_limit_secs: Some(400),
            })
        );
        base.merge_from(ModelSettings::default());
        assert!(base.stream_watchdog.is_some(), "unset overlay keeps it");
    }

    #[test]
    fn watchdog_round_trips_and_is_skipped_when_unset() {
        assert_eq!(
            serde_json::to_value(ModelSettings::default()).unwrap(),
            serde_json::json!({})
        );
        let s: ModelSettings =
            serde_json::from_value(serde_json::json!({ "stream_watchdog": { "silence_secs": 0 } }))
                .unwrap();
        assert_eq!(
            s.stream_watchdog,
            Some(StreamWatchdog {
                silence_secs: Some(0),
                hard_limit_secs: None
            })
        );
        assert!(!s.is_empty());
        assert_eq!(
            serde_json::to_value(&s).unwrap(),
            serde_json::json!({ "stream_watchdog": { "silence_secs": 0 } })
        );
    }

    #[test]
    fn watchdog_defaults_are_the_documented_ones() {
        assert_eq!(DEFAULT_SILENCE_SECS, 180);
        assert_eq!(DEFAULT_HARD_LIMIT_SECS, 600);
        assert_eq!(FIRST_OUTPUT_SECS_PER_1K_TOKENS, 15);
    }
}
