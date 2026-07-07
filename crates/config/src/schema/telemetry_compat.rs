use serde::Deserialize;

use super::TelemetrySettings;

/// Deserialize the `telemetry` field accepting BOTH the current table form
/// and the legacy `telemetry: <bool>` scalar written by older lulu builds.
///
/// This matters more than a normal compat shim: [`crate::loader::load_config`]
/// swallows per-file parse errors (`if let Ok(...)`), so if this single field
/// failed to deserialize, the *entire* config file — providers, API keys,
/// model — would be silently dropped and replaced with defaults, which a
/// later `save_user_config` would then persist over the user's real config.
pub(super) fn de_telemetry_compat<'de, D>(deserializer: D) -> Result<TelemetrySettings, D::Error>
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
