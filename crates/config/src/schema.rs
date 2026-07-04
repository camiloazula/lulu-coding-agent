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

/// Deserialize the `telemetry` field accepting BOTH the current table form
/// and the legacy `telemetry: <bool>` scalar written by older lulu builds.
///
/// This matters more than a normal compat shim: [`crate::loader::load_config`]
/// swallows per-file parse errors (`if let Ok(...)`), so if this single field
/// failed to deserialize, the *entire* config file — providers, API keys,
/// model — would be silently dropped and replaced with defaults, which a
/// later `save_user_config` would then persist over the user's real config.
fn de_telemetry_compat<'de, D>(deserializer: D) -> Result<TelemetrySettings, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Compat {
        // Order matters: a bare bool must be tried before the struct.
        Legacy(bool),
        Modern(TelemetrySettings),
    }
    Ok(match Compat::deserialize(deserializer)? {
        Compat::Legacy(enabled) => TelemetrySettings {
            enabled: Some(enabled),
            ..TelemetrySettings::default()
        },
        Compat::Modern(settings) => settings,
    })
}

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

/// Substrings that mark a config key as holding a secret. Matched against the
/// key with all non-alphanumerics stripped, so `api_key`, `apiKey`, and
/// `apikey` all hit `apikey`.
const SECRET_KEYS: &[&str] = &[
    "apikey",
    "token",
    "secret",
    "password",
    "bearer",
    "authorization",
    "credential",
];

/// True if a config key name looks like it holds a secret. Shared with panels
/// (e.g. `/mcp`) that redact secret-like values in their own edit surfaces, so
/// the redaction rule lives in exactly one place.
pub fn is_secret_key(key: &str) -> bool {
    let normalized: String = key
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    SECRET_KEYS.iter().any(|s| normalized.contains(s))
}

/// Debug view of a [`CapabilityEntry`] that masks secret-keyed values in
/// `configurations` (e.g. a web-search `api_key`), mirroring how provider
/// credentials are redacted. Without this, `Config`'s Debug — which lands
/// in `tracing` events and panic messages — would print them verbatim.
struct RedactedCapability<'a> {
    enabled: bool,
    configurations: std::collections::BTreeMap<&'a String, RedactedValue<'a>>,
}

impl<'a> RedactedCapability<'a> {
    fn new(entry: &'a CapabilityEntry) -> Self {
        let configurations = entry
            .configurations
            .iter()
            .map(|(k, v)| (k, RedactedValue::new(k, v)))
            .collect();
        Self {
            enabled: entry.enabled,
            configurations,
        }
    }
}

impl std::fmt::Debug for RedactedCapability<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CapabilityEntry")
            .field("enabled", &self.enabled)
            .field("configurations", &self.configurations)
            .finish()
    }
}

enum RedactedValue<'a> {
    Hidden,
    Shown(&'a serde_json::Value),
    Object(std::collections::BTreeMap<&'a String, RedactedValue<'a>>),
    Array(Vec<RedactedValue<'a>>),
}

impl<'a> RedactedValue<'a> {
    fn new(key: &'a String, value: &'a serde_json::Value) -> Self {
        if is_secret_key(key) {
            return Self::Hidden;
        }
        match value {
            serde_json::Value::Object(obj) => Self::Object(
                obj.iter()
                    .map(|(child_key, child_value)| {
                        (child_key, RedactedValue::new(child_key, child_value))
                    })
                    .collect(),
            ),
            serde_json::Value::Array(values) => {
                Self::Array(values.iter().map(|value| Self::new(key, value)).collect())
            }
            _ => Self::Shown(value),
        }
    }
}

impl std::fmt::Debug for RedactedValue<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RedactedValue::Hidden => f.write_str("\"***\""),
            RedactedValue::Shown(v) => std::fmt::Debug::fmt(v, f),
            RedactedValue::Object(v) => std::fmt::Debug::fmt(v, f),
            RedactedValue::Array(v) => std::fmt::Debug::fmt(v, f),
        }
    }
}

/// `Debug` for `Config` is hand-written (not derived) so provider
/// credentials are redacted. The derived impl would print `api_key`
/// values verbatim, and `Config` lands in `tracing` events and panic
/// messages where that would leak secrets.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Capability `configurations` are free-form JSON that can hold secrets
        // (e.g. a web-search `api_key`); redact them. Providers self-redact via
        // ProviderConfig's Debug impl.
        let capabilities: std::collections::BTreeMap<&String, RedactedCapability<'_>> = self
            .capabilities
            .iter()
            .map(|(name, entry)| (name, RedactedCapability::new(entry)))
            .collect();

        f.debug_struct("Config")
            .field("model", &self.model)
            .field("providers", &self.providers)
            .field("logger", &self.logger)
            .field("telemetry", &self.telemetry)
            .field("capabilities_active", &self.capabilities_active)
            .field("capabilities", &capabilities)
            .field("capability_slots", &self.capability_slots)
            .field("instructions", &self.instructions)
            .field("system_prompt", &self.system_prompt)
            .finish()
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
mod tests {
    use super::*;
    use secrecy::ExposeSecret;

    #[test]
    fn model_settings_lookup_hit_and_default() {
        // Nested under providers.<p>.models.<name> — no top-level model_settings.
        let yaml = "model: openai:llama3\n\
                    providers:\n  \
                      openai:\n    \
                        models:\n      \
                          llama3:\n        \
                            temperature: 0.1\n        \
                            max_tokens: 2048\n        \
                            context_window: 8192\n";
        let cfg: Config = serde_yaml::from_str(yaml).expect("nested model config parses");
        let s = cfg.model_settings("openai:llama3");
        assert_eq!(s.temperature, Some(0.1));
        assert_eq!(s.max_tokens, Some(2048));
        assert_eq!(s.context_window, Some(8192));
        // Miss: an unconfigured model id returns an empty bag (no hidden defaults).
        assert!(cfg.model_settings("anthropic:claude").is_empty());
    }

    #[test]
    fn set_model_settings_round_trips_and_clears() {
        let mut cfg = Config::default();
        cfg.set_model_settings(
            "openai:m",
            model::ModelSettings {
                max_tokens: Some(2048),
                ..model::ModelSettings::default()
            },
        );
        assert_eq!(cfg.model_settings("openai:m").max_tokens, Some(2048));
        assert!(cfg.providers["openai"].models.contains_key("m"));
        // Empty settings remove the model entry.
        cfg.set_model_settings("openai:m", model::ModelSettings::default());
        assert!(!cfg.providers["openai"].models.contains_key("m"));
    }

    #[test]
    fn skill_trust_pins_round_trip() {
        let mut cfg = Config::default();
        cfg.set_capability_config_str("skills", "trust_project_skills", "never");
        cfg.set_skill_trust_pin("/work:commit-messages", "abc123");

        assert_eq!(cfg.skills_trust_mode().as_deref(), Some("never"));
        assert_eq!(
            cfg.skills_trusted_pins()
                .get("/work:commit-messages")
                .map(String::as_str),
            Some("abc123")
        );

        let yaml = serde_yaml::to_string(&cfg).unwrap();
        let reparsed: Config = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(
            reparsed
                .skills_trusted_pins()
                .get("/work:commit-messages")
                .map(String::as_str),
            Some("abc123")
        );

        cfg.remove_skill_trust_pin("/work:commit-messages");
        assert!(!cfg
            .skills_trusted_pins()
            .contains_key("/work:commit-messages"));
    }

    #[test]
    fn capability_debug_redacts_nested_secret_keys() {
        let cfg: Config = serde_yaml::from_str(
            r"
capabilities:
  mcp:
    configurations:
      servers:
        docs:
          transport: http
          url: https://example.test/mcp
          bearer_token: plain-secret
          headers:
            Authorization: Bearer also-secret
            X-Safe-Header: ok
",
        )
        .unwrap();

        let debug = format!("{cfg:?}");
        assert!(!debug.contains("plain-secret"));
        assert!(!debug.contains("also-secret"));
        assert!(debug.contains("X-Safe-Header"));
        assert!(debug.contains("ok"));
    }

    #[test]
    fn thinking_effort_is_per_provider_with_default() {
        let mut cfg = Config::default();
        assert_eq!(cfg.thinking_effort("anthropic"), "low"); // default
        assert_eq!(cfg.thinking_effort("openai"), "low");
        cfg.set_thinking_effort("openai", "high");
        assert_eq!(cfg.thinking_effort("openai"), "high");
        // The two providers are independent slots.
        assert_eq!(cfg.thinking_effort("anthropic"), "low");
    }

    /// Regression: an older config with `telemetry: <bool>` must still
    /// deserialize. If it doesn't, `load_config` silently drops the whole
    /// file and a later save overwrites the user's providers/model/keys.
    #[test]
    fn legacy_telemetry_bool_still_parses() {
        let yaml = "model: anthropic:some-model\n\
                    telemetry: false\n\
                    providers:\n  \
                      anthropic:\n    \
                        api_key: secret\n";
        let cfg: Config = serde_yaml::from_str(yaml).expect("legacy config must parse");
        assert_eq!(cfg.model.as_deref(), Some("anthropic:some-model"));
        assert!(!cfg.telemetry.enabled(), "bool should map onto .enabled");
        // The rest of TelemetrySettings falls back to defaults — and the
        // endpoint has no default, so it stays empty.
        assert!(cfg.telemetry.endpoint().is_empty());
        // Crucially, the providers section survives.
        assert!(cfg.providers.contains_key("anthropic"));
    }

    #[test]
    fn modern_telemetry_table_parses() {
        let yaml = "telemetry:\n  \
                      enabled: true\n  \
                      endpoint: http://example/otel\n  \
                      capture_payloads: false\n";
        let cfg: Config = serde_yaml::from_str(yaml).expect("modern config must parse");
        assert!(cfg.telemetry.enabled());
        assert_eq!(cfg.telemetry.endpoint(), "http://example/otel");
        assert!(!cfg.telemetry.capture_payloads());
    }

    #[test]
    fn absent_telemetry_uses_defaults() {
        let cfg: Config = serde_yaml::from_str("model: null\n").expect("must parse");
        assert!(cfg.telemetry.enabled());
        assert!(cfg.logger.enabled());
    }

    #[test]
    fn unset_sub_fields_omitted_from_serialized_config() {
        // A None sub-field must serialize to *omitted* (not `null`), so the
        // round-trip stays minimal and the file stays valid.
        let cfg = Config::default();
        let yaml = serde_yaml::to_string(&cfg).expect("serializes");
        assert!(
            !yaml.contains("enabled"),
            "unset logger/telemetry enabled must be omitted, got:\n{yaml}"
        );
        assert!(
            !yaml.contains("capabilities_active"),
            "unset capabilities_active must be omitted, got:\n{yaml}"
        );
        // And it re-parses to the same effective defaults.
        let back: Config = serde_yaml::from_str(&yaml).expect("re-parses");
        assert!(back.telemetry.enabled());
        assert!(back.logger.enabled());
        assert_eq!(back.logger.level(), "info");
        assert!(back.capabilities_active());
    }

    #[test]
    fn constrain_tools_reads_per_provider_override() {
        let yaml = "providers:\n  \
                      openai:\n    \
                        constrain_tools: true\n  \
                      anthropic:\n    \
                        api_key: secret\n";
        let cfg: Config = serde_yaml::from_str(yaml).expect("must parse");
        assert_eq!(cfg.constrain_tools("openai"), Some(true));
        // Absent flag → None (caller applies its own default).
        assert_eq!(cfg.constrain_tools("anthropic"), None);
        // Unknown provider → None.
        assert_eq!(cfg.constrain_tools("nope"), None);
    }

    #[test]
    fn provider_api_key_round_trips_but_debug_is_redacted() {
        let yaml = "providers:\n  \
                      anthropic:\n    \
                        api_key: fixture-provider-key\n";
        let cfg: Config = serde_yaml::from_str(yaml).expect("must parse");
        let key = cfg.api_key("anthropic").expect("api key parsed");
        assert_eq!(key.expose_secret(), "fixture-provider-key");

        let serialized = serde_yaml::to_string(&cfg).expect("serializes");
        assert!(
            serialized.contains("api_key: fixture-provider-key"),
            "config persistence must write the actual key to the owner-only file"
        );

        let debug = format!("{cfg:?}");
        assert!(
            debug.contains("***"),
            "debug should show a redaction marker"
        );
        assert!(
            !debug.contains("fixture-provider-key"),
            "debug must not print provider credentials"
        );
    }

    #[test]
    fn extra_body_reads_per_provider() {
        let yaml = "providers:\n  \
                      openai:\n    \
                        base_url: http://localhost:8000/v1\n    \
                        extra_body:\n      \
                          guided_decoding_backend: outlines\n";
        let cfg: Config = serde_yaml::from_str(yaml).expect("must parse");
        let extra = cfg.provider_extra_body("openai").expect("extra_body set");
        assert_eq!(
            extra.get("guided_decoding_backend"),
            Some(&serde_json::json!("outlines"))
        );
        // Absent → None.
        assert_eq!(cfg.provider_extra_body("anthropic"), None);
        assert_eq!(cfg.provider_extra_body("nope"), None);
    }
}
