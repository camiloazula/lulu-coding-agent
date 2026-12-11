use std::collections::BTreeMap;

use super::{CapabilityEntry, Config};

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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn is_secret_key(key: &str) -> bool {
    let normalized: String = key
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    SECRET_KEYS.iter().any(|s| normalized.contains(s))
}

/// Debug view of a [`CapabilityEntry`] that masks secret-keyed values in
/// `configurations` (e.g. an `api_key`), mirroring how provider
/// credentials are redacted. Without this, `Config`'s Debug — which lands
/// in `tracing` events and panic messages — would print them verbatim.
struct RedactedCapability<'a> {
    enabled: bool,
    configurations: BTreeMap<&'a String, RedactedValue<'a>>,
}

impl<'a> RedactedCapability<'a> {
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
    Object(BTreeMap<&'a String, RedactedValue<'a>>),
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
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RedactedValue::Hidden => f.write_str("\"***\""),
            RedactedValue::Shown(v) => std::fmt::Debug::fmt(v, f),
            RedactedValue::Object(v) => std::fmt::Debug::fmt(v, f),
            RedactedValue::Array(v) => std::fmt::Debug::fmt(v, f),
        }
    }
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn fmt_config(config: &Config, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    // Capability `configurations` are free-form JSON that can hold secrets
    // (e.g. an `api_key`); redact them. Providers self-redact via
    // ProviderConfig's Debug impl.
    let capabilities: BTreeMap<&String, RedactedCapability<'_>> = config
        .capabilities
        .iter()
        .map(|(name, entry)| (name, RedactedCapability::new(entry)))
        .collect();

    f.debug_struct("Config")
        .field("model", &config.model)
        .field("profile", &config.profile)
        .field("key_store", &config.key_store)
        .field("providers", &config.providers)
        // The keys this process holds are never printed: only whose they are.
        .field(
            "resolved_keys",
            &config.resolved_key_names().collect::<Vec<_>>(),
        )
        .field("logger", &config.logger)
        .field("telemetry", &config.telemetry)
        .field("ui", &config.ui)
        .field("app", &config.app)
        .field("agent", &config.agent)
        .field("capabilities_active", &config.capabilities_active)
        .field("capabilities", &capabilities)
        .field("capability_slots", &config.capability_slots)
        .field("tools", &config.tools)
        .field("instructions", &config.instructions)
        .field("system_prompt", &config.system_prompt)
        .field("project_instructions", &config.project_instructions)
        .field("projects", &config.projects)
        .finish()
}
