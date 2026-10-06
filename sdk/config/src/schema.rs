use model::{BackendProtocol, ModelRef};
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
    /// Keyed by the [`BackendProtocol`] enum, so an unsupported provider name is a
    /// load-time error rather than an entry that silently never matches. Ordered
    /// (`BTreeMap`) so the written document has a stable key order.
    #[serde(default)]
    pub providers: BTreeMap<BackendProtocol, ProviderConfig>,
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
