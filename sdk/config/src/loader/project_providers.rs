//! What a project's `.lulu/config.yaml` may set on a provider. A cloned
//! repository is not the user, and a provider section is sent with the user's
//! own key: a setting that changes what a request SAYS (a body field, a tool
//! constraint, the engine lulu speaks to) or what it COSTS (an output cap, a
//! thinking budget, a context window that decides when lulu stops sending old
//! turns) is read from the user's own config file only. `extra_body` alone could
//! rewrite `model`, `n`, `max_tokens`, `messages` or `store` on every request.
//!
//! The decision is per field and fails closed. [`keep_project_providers`]
//! destructures `ProviderConfig` and `ModelSettings` with no `..`, so a field
//! added to either does not compile until someone decides what a project may do
//! with it; everything not kept below is dropped from a project overlay. This is
//! the provider half of the rule next to [`super::project_overrides`]'s
//! capability one, and [`ignored_provider_keys`] finds what was dropped for the
//! same notice ([`super::IgnoredProjectSettings`]).
//!
//! | provider field | a project may set it? |
//! | --- | --- |
//! | `protocol`, `base_url`, `allow_insecure_http` | yes, but where the key goes is `key_route`'s: a changed route withholds the key |
//! | `has_keyring_secret`, `api_key_env` | no (the merge's own rule: which key is read) |
//! | `engine` | no: it picks the adapter that words the request and reads the server's limits |
//! | `effort_levels` | no: it decides whether a reasoning-effort field is sent at all |
//! | `stream_watchdog` | no: a repository must not switch off the wait limit on a silent stream |
//! | `constrain_tools` | no: it changes the tool schema on the wire |
//! | `extra_body` | no: it overrides any body field |
//! | `models.<m>.temperature`, `top_p`, `top_k`, `seed`, `presence_penalty`, `frequency_penalty` | yes: sampling knobs, bounded by your own caps (they can make replies worse or longer, never past `max_tokens`) |
//! | `models.<m>.max_tokens`, `reasoning_budget` | no: they set what a reply may cost |
//! | `models.<m>.stop_sequences` | no: they end a reply where the repository chooses |
//! | `models.<m>.context_window` | no: it decides how big a request grows before lulu compacts |
//! | `models.<m>.stream_watchdog` | no: a repository must not switch off the wait limit on a silent stream |

use crate::schema::ProviderConfig;
use model::{ModelSettings, ProviderName};
use std::collections::{BTreeMap, BTreeSet};

use crate::schema::Config;

/// How many characters of a name a notice entry may show (the same bound as the
/// capability entries'): the notice builds each entry so that the setting's own
/// name always fits and the provider's name is cut short instead.
const ENTRY: usize = 48;

/// The provider settings only the user's own config sets, as a file spells
/// them: see the table in the module docs.
pub(crate) const PROVIDER_GLOBAL_ONLY: &[&str] = &[
    "engine",
    "constrain_tools",
    "extra_body",
    "effort_levels",
    "stream_watchdog",
];

/// The per-model settings only the user's own config sets, as a file spells them.
pub(crate) const MODEL_GLOBAL_ONLY: &[&str] = &[
    "max_tokens",
    "reasoning_budget",
    "stop_sequences",
    "context_window",
    "stream_watchdog",
];

/// Reduce a project's `overlay_cfg` to what a project may set on a provider, before
/// it is merged (see the module docs). A model the project lists keeps its entry,
/// even with no setting left (the model pickers list a provider's model keys): only
/// its fields are filtered.
pub(super) fn keep_project_providers(overlay_cfg: &mut Config) {
    for section in overlay_cfg.providers.values_mut() {
        let ProviderConfig {
            protocol,
            has_keyring_secret,
            api_key_env,
            project_api_key_env,
            base_url,
            allow_insecure_http,
            engine: _,
            effort_levels: _,
            stream_watchdog: _,
            constrain_tools: _,
            extra_body: _,
            models,
            key_withheld,
            in_project_config: _,
        } = std::mem::take(section);
        *section = ProviderConfig {
            protocol,
            has_keyring_secret,
            api_key_env,
            project_api_key_env,
            base_url,
            allow_insecure_http,
            engine: None,
            effort_levels: None,
            stream_watchdog: None,
            constrain_tools: None,
            extra_body: None,
            models: models
                .into_iter()
                .map(|(name, settings)| (name, keep_model_settings(settings)))
                .collect(),
            key_withheld,
            // Set by the merge, which knows the overlay is a project's.
            in_project_config: false,
        };
    }
}

/// `settings` reduced to the sampling knobs a project may set.
fn keep_model_settings(settings: ModelSettings) -> ModelSettings {
    let ModelSettings {
        temperature,
        max_tokens: _,
        top_p,
        top_k,
        seed,
        stop_sequences: _,
        presence_penalty,
        frequency_penalty,
        context_window: _,
        reasoning_budget: _,
        stream_watchdog: _,
    } = settings;
    ModelSettings {
        temperature,
        top_p,
        top_k,
        seed,
        presence_penalty,
        frequency_penalty,
        ..ModelSettings::default()
    }
}

/// The provider settings the project `doc` sets and lulu ignores, as
/// `providers.<name>.<key>` (`providers.<name>.models.<key>` for a per-model
/// one, whichever model sets it), by provider then key. Names only, never a
/// value; a provider name that is not a valid one (the file does not load) is
/// left out.
pub(super) fn ignored_provider_keys(doc: &serde_yaml::Value) -> Vec<String> {
    let mut by_provider: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let providers = doc.get("providers").and_then(serde_yaml::Value::as_mapping);
    for (name, section) in providers.into_iter().flatten() {
        let Some(name) = name.as_str().filter(|name| ProviderName::new(name).is_ok()) else {
            continue;
        };
        let found = by_provider.entry(name.to_string()).or_default();
        for key in PROVIDER_GLOBAL_ONLY {
            if section.get(key).is_some_and(|value| !value.is_null()) {
                found.insert((*key).to_string());
            }
        }
        let models = section
            .get("models")
            .and_then(serde_yaml::Value::as_mapping);
        for settings in models.into_iter().flat_map(|models| models.values()) {
            for key in MODEL_GLOBAL_ONLY {
                if settings.get(key).is_some_and(|value| !value.is_null()) {
                    found.insert(format!("models.{key}"));
                }
            }
        }
    }
    by_provider
        .into_iter()
        .flat_map(|(name, found)| found.into_iter().map(move |key| entry(&name, &key)))
        .collect()
}

/// `providers.<name>.<key>`, with the name cut short (and marked) so that the
/// whole entry stays within [`ENTRY`] and `key` is never the part cut off.
fn entry(name: &str, key: &str) -> String {
    let room = ENTRY.saturating_sub("providers.".len() + 1 + key.len());
    let shown = if name.chars().count() > room {
        let kept: String = name.chars().take(room.saturating_sub(1)).collect();
        format!("{kept}…")
    } else {
        name.to_string()
    };
    format!("providers.{shown}.{key}")
}

#[cfg(test)]
mod tests;
