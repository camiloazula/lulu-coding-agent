use model::{BackendProtocol, ModelRef, ProviderName};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

mod access;
mod logger;
mod model_access;
mod model_ref_compat;
mod profile;
mod provider;
mod redacted_debug;
mod telemetry;
mod telemetry_compat;
mod ui;

pub use access::DEFAULT_EFFORT;
pub use logger::LoggerSettings;
pub use model_access::{api_key_env_var, SECRET_ENV_VARS};
pub use profile::{Profile, DEFAULT_PROFILE};
pub use provider::ProviderConfig;
pub use redacted_debug::is_secret_key;
pub use telemetry::TelemetrySettings;
pub use ui::{DiffPalette, ThemeChoice, UiSettings};

use model_ref_compat::de_model_ref;
use telemetry_compat::de_telemetry_compat;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapabilityEntry {
    #[serde(default = "bool_true")]
    pub enabled: bool,
    #[serde(default)]
    pub configurations: HashMap<String, serde_json::Value>,
}

fn bool_true() -> bool {
    true
}

impl Default for CapabilityEntry {
    fn default() -> Self {
        Self {
            enabled: true,
            configurations: HashMap::new(),
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Config {
    /// The selected model, as a structured `{provider, id}` pair. Never a
    /// `provider:model` string: model ids contain colons of their own, so a flat
    /// string cannot be taken apart again reliably. See [`model::ModelRef`].
    ///
    /// `skip_serializing_if` so an unset selection is OMITTED rather than
    /// written as `model: null` — a null on disk reads like a deliberate "no
    /// model" and is the shape a lost-state write would leave behind.
    #[serde(
        default,
        deserialize_with = "de_model_ref",
        skip_serializing_if = "Option::is_none"
    )]
    pub model: Option<ModelRef>,
    /// The default agent convention profile (`agents` or `claude`); read it
    /// with [`Config::profile`], which folds in [`DEFAULT_PROFILE`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Configured providers — credentials/endpoint plus the models each knows
    /// (models carry their own settings). Read via the `api_key` /
    /// `provider_base_url` / `constrain_tools` / `model_settings` accessors.
    ///
    /// Keyed by the user's [`ProviderName`] (any number, over the two wire
    /// protocols), so a bad name is a load-time error naming the key; a provider
    /// whose protocol cannot be resolved is one too (see
    /// [`Config::protocol_of`]). Ordered (`BTreeMap`) so the written document has
    /// a stable key order.
    #[serde(default)]
    pub providers: BTreeMap<ProviderName, ProviderConfig>,
    #[serde(default)]
    pub logger: LoggerSettings,
    // `deserialize_with` handles the legacy `telemetry: <bool>` form; the
    // `default` covers the field being absent entirely.
    #[serde(default, deserialize_with = "de_telemetry_compat")]
    pub telemetry: TelemetrySettings,
    /// Terminal UI appearance: `ui.theme` and `ui.diff_palette`.
    #[serde(default)]
    pub ui: UiSettings,
    /// Master kill-switch for all capabilities. `None` = unset (defaults to
    /// active); fold the default at read time via [`Config::capabilities_active`].
    /// `Option` so the merge can tell "explicitly re-asserted" from "omitted".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities_active: Option<bool>,
    #[serde(default)]
    pub capabilities: HashMap<String, CapabilityEntry>,
    /// Per-slot active picks: `{ "io": "io-local", "web-search":
    /// "web-search-ddg" }`. Empty/missing entries fall back to whichever
    /// capability was registered first for that slot.
    #[serde(default)]
    pub capability_slots: HashMap<String, String>,
    #[serde(default)]
    pub instructions: Option<String>,
    #[serde(default)]
    pub system_prompt: Option<String>,
}

impl Config {
    /// The wire protocol of a configured provider: the entry's `protocol`, else
    /// the protocol the legacy names `anthropic` / `openai` stand for, else
    /// `None`. Loading refuses a config where this is `None` for a provider that
    /// has an entry; for a name with no entry it is only the legacy answer.
    #[must_use]
    pub fn protocol_of(&self, name: &ProviderName) -> Option<BackendProtocol> {
        self.providers
            .get(name)
            .and_then(|config| config.protocol)
            .or_else(|| name.legacy_protocol())
    }

    /// The first configured provider whose protocol cannot be resolved, if any.
    #[must_use]
    pub fn unresolved_protocol(&self) -> Option<&ProviderName> {
        self.providers
            .keys()
            .find(|name| self.protocol_of(name).is_none())
    }

    /// Give every provider here whose protocol cannot be resolved the one
    /// `merged` resolves for it. A panel edits a provider the merged view got
    /// from the project file by writing a section for it into the global doc;
    /// without its `protocol` that section would not load back, and every later
    /// save of the doc would be refused.
    pub fn inherit_protocols(&mut self, merged: &Config) {
        let unresolved: Vec<ProviderName> = self
            .providers
            .keys()
            .filter(|name| self.protocol_of(name).is_none())
            .cloned()
            .collect();
        for name in unresolved {
            if let (Some(protocol), Some(section)) =
                (merged.protocol_of(&name), self.providers.get_mut(&name))
            {
                section.protocol = Some(protocol);
            }
        }
    }

    /// The providers a user can pick from: every configured name, plus
    /// `anthropic` and `openai` when absent (the Model tab always lists both
    /// until the Providers tab owns the list), in name order.
    #[must_use]
    pub fn provider_names(&self) -> Vec<ProviderName> {
        let mut names: Vec<ProviderName> = self.providers.keys().cloned().collect();
        for default in [ProviderName::anthropic(), ProviderName::openai()] {
            if !names.contains(&default) {
                names.push(default);
            }
        }
        names.sort();
        names
    }
}

/// `Debug` for `Config` is hand-written (not derived) so provider
/// credentials are redacted. The derived impl would print `api_key`
/// values verbatim, and `Config` lands in `tracing` events and panic
/// messages where that would leak secrets.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        redacted_debug::fmt_config(self, f)
    }
}

/// lulu's default sampling temperature for its agentic coding loop, applied by
/// the resolver when a model has no per-`provider:model` `temperature` override.
/// A model's own default (~0.7–0.8, tuned for chat) is too hot for reliable
/// tool-calling on weak local models; 0.2 is near-greedy without the exact-0
/// loop cliff some quantized models hit. Every OTHER sampling field stays unset
/// (`None` = don't send) — this is the one value lulu injects.
pub const AGENT_DEFAULT_TEMPERATURE: f64 = 0.2;

#[cfg(test)]
mod tests;
