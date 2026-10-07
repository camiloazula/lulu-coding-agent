use serde::{Deserialize, Serialize};

/// `OpenTelemetry` span-export settings. Unlike the logger this has no
/// level - span export is all-or-nothing (`enabled`). `capture_payloads`
/// controls whether raw prompt/completion text is attached to spans.
///
/// `endpoint` and `experiment_id` have **no default** - there is no
/// canonical OTLP sink, so the user supplies both via the `/telemetry`
/// command. `experiment_id` is sent as the `x-mlflow-experiment-id` HTTP
/// header; `MLflow`'s OTLP endpoint replies 403 without it. Export only
/// happens when `enabled` is true *and* `endpoint` is non-empty.
///
/// Every field is `Option`: `None` means "unset" and is *omitted* from the
/// serialized config (keeping the file minimal), while the effective value is
/// folded in at read time via the accessors. This explicit unset/set split is
/// what lets the config merge honor a layer that re-asserts a value equal to a
/// default (e.g. `enabled: true`) instead of silently dropping it. Only the
/// user's global file sets these: a project file's telemetry is ignored.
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
    /// Effective "span export on" flag - defaults to `true` when unset.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.enabled.unwrap_or(true)
    }

    /// Effective OTLP endpoint - empty string when unset (no canonical sink).
    #[must_use]
    pub fn endpoint(&self) -> &str {
        self.endpoint.as_deref().unwrap_or("")
    }

    /// Effective `MLflow` experiment id - empty string when unset.
    #[must_use]
    pub fn experiment_id(&self) -> &str {
        self.experiment_id.as_deref().unwrap_or("")
    }

    /// Effective payload-capture flag - defaults to `false` (opt-in) when unset.
    #[must_use]
    pub fn capture_payloads(&self) -> bool {
        self.capture_payloads.unwrap_or(false)
    }
}
