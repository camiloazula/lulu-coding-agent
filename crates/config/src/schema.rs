use model::Provider;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize, Serializer};
use std::collections::HashMap;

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

/// The effective default log level when none is configured. A tracing filter
/// directive (`off` | `error` | `warn` | `info` | `debug` | `trace`).
pub(crate) const DEFAULT_LOG_LEVEL: &str = "info";

/// Daily-rotating file logger settings. Governs the JSON log file at
/// `~/.lulu/logs/lulu.log`. The `level` is a tracing filter directive
/// (`off` | `error` | `warn` | `info` | `debug` | `trace`).
///
/// Every field is `Option`: `None` means "unset" and is *omitted* from the
/// serialized TOML/YAML (so the file stays minimal), while the effective value
/// is folded in at read time via the accessors ([`Self::enabled`] /
/// [`Self::level`]). Keeping the unset/set distinction explicit is what lets
/// the config merge treat a project overlay that re-asserts a value equal to a
/// default as a real override rather than silently dropping it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LoggerSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
}

impl LoggerSettings {
    /// Effective "logger on" flag — defaults to `true` when unset.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.enabled.unwrap_or(true)
    }

    /// Effective tracing level — defaults to [`DEFAULT_LOG_LEVEL`] when unset.
    #[must_use]
    pub fn level(&self) -> &str {
        self.level.as_deref().unwrap_or(DEFAULT_LOG_LEVEL)
    }
}

/// `OpenTelemetry` span-export settings. Unlike the logger this has no
/// level — span export is all-or-nothing (`enabled`). `capture_payloads`
/// controls whether raw prompt/completion text is attached to spans.
///
/// `endpoint` and `experiment_id` have **no default** — there is no
/// canonical OTLP sink, so the user supplies both via the `/telemetry`
/// command. `experiment_id` is sent as the `x-mlflow-experiment-id` HTTP
/// header; `MLflow`'s OTLP endpoint replies 403 without it. Export only
/// happens when `enabled` is true *and* `endpoint` is non-empty.
///
/// Every field is `Option`: `None` means "unset" and is *omitted* from the
/// serialized config (keeping the file minimal), while the effective value is
/// folded in at read time via the accessors. This explicit unset/set split is
/// what lets the config merge honor a project overlay that re-asserts a value
/// equal to a default (e.g. `enabled: true` to override a global `false`)
/// instead of silently dropping it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TelemetrySettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub experiment_id: Option<String>,
    /// Attach raw prompt/completion text to exported spans. Off by default:
    /// payloads can carry secrets and user data, so capturing them to an
    /// external OTLP sink must be an explicit opt-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_payloads: Option<bool>,
}

impl TelemetrySettings {
    /// Effective "span export on" flag — defaults to `true` when unset.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.enabled.unwrap_or(true)
    }

    /// Effective OTLP endpoint — empty string when unset (no canonical sink).
    #[must_use]
    pub fn endpoint(&self) -> &str {
        self.endpoint.as_deref().unwrap_or("")
    }

    /// Effective `MLflow` experiment id — empty string when unset.
    #[must_use]
    pub fn experiment_id(&self) -> &str {
        self.experiment_id.as_deref().unwrap_or("")
    }

    /// Effective payload-capture flag — defaults to `false` (opt-in) when unset.
    #[must_use]
    pub fn capture_payloads(&self) -> bool {
        self.capture_payloads.unwrap_or(false)
    }
}

mod telemetry_compat;

use telemetry_compat::de_telemetry_compat;

/// Effective per-provider reasoning effort when none is configured. Read inside
/// the crate via [`Config::thinking_effort`]; the `thinking` capability
/// materializes the same value per provider into its config slot. `low` is the
/// floor both providers accept.
pub(crate) const DEFAULT_THINKING: &str = "low";

/// A provider's config: credentials, endpoint, the strict-tools toggle, and the
/// models it knows (each model carries its own [`model::ModelSettings`]).
/// Replaces the old loose `HashMap<String, Value>` provider blob.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct ProviderConfig {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_secret_string_option"
    )]
    pub api_key: Option<SecretString>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constrain_tools: Option<bool>,
    /// Extra JSON fields merged verbatim into each chat-completions request body
    /// (`OpenAI` provider only). The escape hatch for endpoint-specific knobs lulu
    /// doesn't model — most importantly **grammar/JSON-schema-constrained
    /// decoding** on a local server (e.g. `vLLM` `{"guided_decoding_backend": ...}`
    /// or a `llama.cpp` `{"response_format": {...}}`/`grammar`), the strongest
    /// lever for stopping malformed tool calls on weak local models. Opt-in:
    /// absent = nothing added, so cloud endpoints never see an unknown field that
    /// 400s. User-supplied keys override lulu's computed body fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_body: Option<serde_json::Map<String, serde_json::Value>>,
    /// Per-model settings, keyed by bare model name (no `provider:` prefix).
    #[serde(default)]
    pub models: HashMap<String, model::ModelSettings>,
}

#[allow(
    clippy::ref_option,
    reason = "serde serialize_with hooks receive a reference to the field value"
)]
fn serialize_secret_string_option<S>(
    value: &Option<SecretString>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    // Config files are the intended persistence boundary for provider
    // credentials and are written owner-only (0600) by `save_config_to_path`.
    // `secrecy` deliberately withholds a blanket Serialize impl, so this field
    // exposes the secret only for that explicit on-disk representation.
    value
        .as_ref()
        .map(ExposeSecret::expose_secret)
        .serialize(serializer)
}

/// Hand-written so a provider's `api_key` is never printed verbatim (Config's
/// Debug lands in tracing events / panic messages).
impl std::fmt::Debug for ProviderConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderConfig")
            .field("api_key", &self.api_key.as_ref().map(|_| "***"))
            .field("base_url", &self.base_url)
            .field("constrain_tools", &self.constrain_tools)
            .field("extra_body", &self.extra_body)
            .field("models", &self.models)
            .finish()
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Config {
    pub model: Option<String>,
    /// Configured providers — credentials/endpoint plus the models each knows
    /// (models carry their own settings). Read via the `api_key` /
    /// `provider_base_url` / `constrain_tools` / `model_settings` accessors.
    #[serde(default)]
    pub providers: HashMap<String, ProviderConfig>,
    #[serde(default)]
    pub logger: LoggerSettings,
    // `deserialize_with` handles the legacy `telemetry: <bool>` form; the
    // `default` covers the field being absent entirely.
    #[serde(default, deserialize_with = "de_telemetry_compat")]
    pub telemetry: TelemetrySettings,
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

mod redacted_debug;

pub use redacted_debug::is_secret_key;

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

impl Config {
    /// `provider`'s reasoning-effort level from the `thinking` capability's
    /// config slot (`capabilities.thinking.configurations.<provider>`), or
    /// [`DEFAULT_THINKING`]. Effort values differ per provider, so it is keyed by
    /// provider name (`anthropic` / `openai`).
    pub fn thinking_effort(&self, provider: &str) -> String {
        self.capability_config_str("thinking", provider, DEFAULT_THINKING)
    }

    /// Persist `provider`'s reasoning-effort level into the `thinking`
    /// capability's config slot.
    pub fn set_thinking_effort(&mut self, provider: &str, level: &str) {
        self.set_capability_config_str("thinking", provider, level);
    }

    /// Read a string value from a capability's `configurations`, or `fallback`.
    pub fn capability_config_str(&self, cap: &str, key: &str, fallback: &str) -> String {
        self.capabilities
            .get(cap)
            .and_then(|c| c.configurations.get(key))
            .and_then(|v| v.as_str())
            .unwrap_or(fallback)
            .to_string()
    }

    /// Write a string value into a capability's `configurations` slot.
    pub fn set_capability_config_str(&mut self, cap: &str, key: &str, val: &str) {
        self.capabilities
            .entry(cap.to_string())
            .or_default()
            .configurations
            .insert(key.to_string(), serde_json::Value::String(val.to_string()));
    }

    /// Master capabilities kill-switch, with the unset default folded in.
    /// Defaults to `true` (capabilities active) when no config sets it.
    #[must_use]
    pub fn capabilities_active(&self) -> bool {
        self.capabilities_active.unwrap_or(true)
    }

    pub fn capability_enabled(&self, name: &str) -> bool {
        if !self.capabilities_active() {
            return false;
        }
        self.capabilities.get(name).is_none_or(|e| e.enabled)
    }

    /// Read the active capability picks per slot. The map is keyed by
    /// slot identifier ("sandbox", "web", …) and valued by the
    /// capability `name` the user has selected. Missing entries imply
    /// the registry-default (first-registered wins).
    pub fn capability_slots(&self) -> &HashMap<String, String> {
        &self.capability_slots
    }

    /// Set the active capability for a slot. Used by `/capabilities`
    /// when the user picks a different backend.
    pub fn set_capability_slot(&mut self, slot: impl Into<String>, name: impl Into<String>) {
        self.capability_slots.insert(slot.into(), name.into());
    }

    pub fn api_key(&self, provider: &str) -> Option<SecretString> {
        if let Some(key) = self.providers.get(provider).and_then(|p| p.api_key.clone()) {
            return Some(key);
        }
        // lulu supports only `anthropic` and `openai`. Any other provider id is
        // unsupported and gets no env-var fallback (it would route to the wrong
        // endpoint anyway — see `providers::resolve_model`). A local or proxied
        // endpoint runs through `openai`/`anthropic` + a configured `base_url`.
        let env_var = match Provider::from_id(provider).ok()? {
            Provider::Anthropic => "ANTHROPIC_API_KEY",
            Provider::OpenAi => "OPENAI_API_KEY",
        };
        std::env::var(env_var).ok().map(SecretString::from)
    }

    pub fn provider_base_url(&self, provider: &str) -> Option<String> {
        self.providers
            .get(provider)
            .and_then(|p| p.base_url.clone())
    }

    /// Per-provider override for constrained tool calls (the `OpenAI`
    /// strict-tools schema mode). `None` when unset — callers fall back to the
    /// default (strict on for the cloud endpoint, off for a custom/local one).
    pub fn constrain_tools(&self, provider: &str) -> Option<bool> {
        self.providers.get(provider).and_then(|p| p.constrain_tools)
    }

    /// Per-provider extra request-body fields (`OpenAI` only), merged verbatim
    /// into each chat-completions request. `None` when unset (common case). See
    /// [`ProviderConfig::extra_body`].
    #[must_use]
    pub fn provider_extra_body(
        &self,
        provider: &str,
    ) -> Option<serde_json::Map<String, serde_json::Value>> {
        self.providers
            .get(provider)
            .and_then(|p| p.extra_body.clone())
    }

    /// Split a `provider:model` id into (provider, model). A bare name (no
    /// `:`) defaults to the `anthropic` provider — matching `resolve_model`.
    fn split_model_id(model_id: &str) -> Option<(Provider, &str)> {
        Provider::split_model_id(model_id).ok()
    }

    /// Whether the globally-active `model` is `provider`'s `model` (bare name).
    /// Uses the same `provider:model` split as `resolve_model`, so a bare
    /// active model lights up the `anthropic` row. Used by the model picker to
    /// mark the active row.
    #[must_use]
    pub fn is_active_model(&self, provider: &str, model: &str) -> bool {
        match &self.model {
            Some(active) => {
                let Some((p, m)) = Self::split_model_id(active) else {
                    return false;
                };
                p.as_str() == provider && m == model
            }
            None => false,
        }
    }

    /// The [`model::ModelSettings`] for a `provider:model` id — read from
    /// `providers.<provider>.models.<model>`. Returns an empty bag when nothing
    /// is configured. Cloned so the caller owns it.
    #[must_use]
    pub fn model_settings(&self, model_id: &str) -> model::ModelSettings {
        let Some((provider, model)) = Self::split_model_id(model_id) else {
            return model::ModelSettings::default();
        };
        self.providers
            .get(provider.as_str())
            .and_then(|p| p.models.get(model))
            .cloned()
            .unwrap_or_default()
    }

    /// Persist a model's settings under `providers.<provider>.models.<model>`.
    /// An empty bag removes the model entry (keeps the file clean).
    pub fn set_model_settings(&mut self, model_id: &str, settings: model::ModelSettings) {
        let Some((provider, model)) = Self::split_model_id(model_id) else {
            return;
        };
        let (provider, model) = (provider.as_str().to_string(), model.to_string());
        if settings.is_empty() {
            if let Some(p) = self.providers.get_mut(&provider) {
                p.models.remove(&model);
            }
        } else {
            self.providers
                .entry(provider)
                .or_default()
                .models
                .insert(model, settings);
        }
    }

    /// Read the persisted permission mode, if any. Stored under the
    /// `permission` capability's configurations (keyed by its `name()`).
    pub fn permission_mode(&self) -> Option<String> {
        self.capabilities
            .get("permission")
            .and_then(|c| c.configurations.get("mode"))
            .and_then(|v| v.as_str())
            .map(String::from)
    }

    /// Record the permission mode so it survives a restart — writes to the
    /// `capabilities.permission.configurations.mode` slot read back by
    /// [`Self::permission_mode`].
    pub fn set_permission_mode(&mut self, mode: &str) {
        self.set_capability_config_str("permission", "mode", mode);
    }

    /// Read the skills project-trust mode, if any. Stored under
    /// `capabilities.skills.configurations.trust_project_skills`.
    pub fn skills_trust_mode(&self) -> Option<String> {
        self.capabilities
            .get("skills")
            .and_then(|c| c.configurations.get("trust_project_skills"))
            .and_then(|v| v.as_str())
            .map(String::from)
    }

    /// Read durably trusted project-skill content pins:
    /// `"{workspace}:{name}" -> "sha256hex"`.
    pub fn skills_trusted_pins(&self) -> HashMap<String, String> {
        self.capabilities
            .get("skills")
            .and_then(|c| c.configurations.get("trusted"))
            .and_then(|v| v.as_object())
            .map(|obj| {
                obj.iter()
                    .filter_map(|(key, value)| {
                        value.as_str().map(|hash| (key.clone(), hash.to_string()))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Persist a project-skill trust pin in the CLI-owned global config doc.
    pub fn set_skill_trust_pin(&mut self, key: impl Into<String>, hash: impl Into<String>) {
        let entry = self.capabilities.entry("skills".to_string()).or_default();
        let trusted = entry
            .configurations
            .entry("trusted".to_string())
            .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
        if !trusted.is_object() {
            *trusted = serde_json::Value::Object(serde_json::Map::new());
        }
        if let Some(obj) = trusted.as_object_mut() {
            obj.insert(key.into(), serde_json::Value::String(hash.into()));
        }
    }

    /// Remove a project-skill trust pin from the CLI-owned global config doc.
    pub fn remove_skill_trust_pin(&mut self, key: &str) {
        if let Some(obj) = self
            .capabilities
            .get_mut("skills")
            .and_then(|c| c.configurations.get_mut("trusted"))
            .and_then(|v| v.as_object_mut())
        {
            obj.remove(key);
        }
    }
}

#[cfg(test)]
mod tests;
