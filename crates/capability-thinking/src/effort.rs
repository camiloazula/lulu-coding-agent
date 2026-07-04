//! Reasoning effort — the per-provider thinking posture, held as process-global
//! state so `/thinking` can switch it live (no agent rebuild), mirroring how the
//! permission capability holds its mode.
//!
//! Effort VALUES differ per provider (Anthropic `low`..`max`, `OpenAI`
//! `none`..`xhigh`), so there is no shared level enum: the stored level is a
//! plain string — either `"off"` (send no effort param at all) or the active
//! provider's own value, which the provider emits verbatim. The set of valid
//! values for a provider is owned by the provider crate (`providers::
//! effort_levels`); the CLI validates against it before calling [`set_level`].

use std::collections::HashMap;
use std::sync::{OnceLock, PoisonError, RwLock};

use model::Provider;

/// Shipped default level. `low` is the floor BOTH providers accept; the
/// authoritative per-provider value lives in config (`Config::thinking_effort`),
/// which seeds the live state at startup.
pub const DEFAULT_LEVEL: &str = "low";

/// The provider an effort level applies to, derived from a `provider:model` id.
/// A bare name defaults to Anthropic via [`Provider`]'s parser.
#[must_use]
#[allow(
    clippy::panic,
    reason = "an explicit unsupported provider id is a config/programming error and must not silently pick effort levels"
)]
pub fn provider_of(model_name: &str) -> Provider {
    Provider::parse(model_name).unwrap_or_else(|error| panic!("{error} in model `{model_name}`"))
}

/// Per-provider current level: provider name → level string (canonical
/// lowercase; `"off"` or a provider-native effort value).
static CURRENT: OnceLock<RwLock<HashMap<Provider, String>>> = OnceLock::new();

fn cell() -> &'static RwLock<HashMap<Provider, String>> {
    CURRENT.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Set `provider`'s thinking level (stored lowercased). The level is `"off"` or
/// one of the provider's own effort values; callers validate against
/// `providers::effort_level_names` (this just stores).
pub fn set_level(provider: Provider, level: &str) {
    cell()
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(provider, level.to_lowercase());
}

/// `provider`'s current level string (for the status bar / persistence); the
/// shipped default when that provider hasn't been seeded.
#[must_use]
pub fn current_level(provider: Provider) -> String {
    cell()
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&provider)
        .cloned()
        .unwrap_or_else(|| DEFAULT_LEVEL.to_string())
}

/// The wire effort VALUE for `provider`'s current level, or `None` when the
/// level is `"off"` (send no effort param). The value is the provider's own
/// string, emitted verbatim — what the `before_request` hook writes onto the
/// request.
#[must_use]
pub fn current_effort(provider: Provider) -> Option<String> {
    let level = current_level(provider);
    if level.eq_ignore_ascii_case("off") {
        None
    } else {
        Some(level)
    }
}

/// Crate-internal lock serializing tests that mutate the process-global level
/// map (this module's tests and the `lib.rs` `before_request` test compile into
/// one binary and share `CURRENT`).
#[cfg(test)]
pub(crate) static LEVEL_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_is_per_provider_and_off_means_none() {
        let _g = LEVEL_TEST_LOCK.lock().unwrap();
        set_level(Provider::Anthropic, "off");
        assert_eq!(current_level(Provider::Anthropic), "off");
        assert_eq!(current_effort(Provider::Anthropic), None); // off = send nothing

        set_level(Provider::OpenAi, "NONE"); // OpenAI's own value, stored lowercased
        assert_eq!(current_level(Provider::OpenAi), "none");
        assert_eq!(current_effort(Provider::OpenAi), Some("none".to_string())); // distinct from off
                                                                                // The openai change does NOT touch anthropic.
        assert_eq!(current_level(Provider::Anthropic), "off");

        set_level(Provider::Anthropic, "low"); // restore
        set_level(Provider::OpenAi, "low");
    }

    #[test]
    fn unseeded_provider_uses_default() {
        let _g = LEVEL_TEST_LOCK.lock().unwrap();
        assert_eq!(current_level(Provider::Anthropic), DEFAULT_LEVEL);
    }

    #[test]
    fn provider_of_splits_or_defaults_anthropic() {
        assert_eq!(provider_of("openai:gpt-5"), Provider::OpenAi);
        assert_eq!(provider_of("anthropic:claude"), Provider::Anthropic);
        assert_eq!(provider_of("bare-model"), Provider::Anthropic);
    }

    #[test]
    fn unknown_explicit_provider_parse_fails_instead_of_defaulting_openai() {
        assert!(Provider::parse("groq:llama").is_err());
    }
}
