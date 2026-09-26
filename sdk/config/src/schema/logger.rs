use serde::{Deserialize, Serialize};

/// The effective default log level when none is configured. A tracing filter
/// directive (`off` | `error` | `warn` | `info` | `debug` | `trace`).
pub(crate) const DEFAULT_LOG_LEVEL: &str = "info";

/// How many days of daily log files are kept when none is configured.
pub(crate) const DEFAULT_LOG_RETENTION_DAYS: u32 = 14;

/// Daily-rotating file logger settings. Governs the JSON log file at
/// `~/.lulu/logs/lulu.log`. The `level` is a tracing filter directive
/// (`off` | `error` | `warn` | `info` | `debug` | `trace`).
///
/// Every field is `Option`: `None` means "unset" and is *omitted* from the
/// serialized TOML/YAML (so the file stays minimal), while the effective value
/// is folded in at read time via the accessors ([`Self::enabled`] /
/// [`Self::level`] / [`Self::retention_days`]). Keeping the unset/set
/// distinction explicit is what lets the config merge treat a project overlay
/// that re-asserts a value equal to a default as a real override rather than
/// silently dropping it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LoggerSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    /// Days of daily log files to keep; older ones are deleted. `0` keeps
    /// them forever.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention_days: Option<u32>,
    /// Save each model response's raw stream to an owner-only
    /// `~/.lulu/logs/lulu.raw.YYYY-MM-DD`, pruned with the logs. Off unless
    /// set: replies can contain code and secrets. Read at start-up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_raw_streams: Option<bool>,
}

impl LoggerSettings {
    /// Effective "logger on" flag - defaults to `true` when unset.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.enabled.unwrap_or(true)
    }

    /// Effective tracing level - defaults to `DEFAULT_LOG_LEVEL` (`info`) when unset.
    #[must_use]
    pub fn level(&self) -> &str {
        self.level.as_deref().unwrap_or(DEFAULT_LOG_LEVEL)
    }

    /// Effective log retention in days - defaults to
    /// `DEFAULT_LOG_RETENTION_DAYS` (14) when unset; `0` keeps every file.
    #[must_use]
    pub fn retention_days(&self) -> u32 {
        self.retention_days.unwrap_or(DEFAULT_LOG_RETENTION_DAYS)
    }

    /// Effective raw stream capture flag - `false` (off) when unset.
    #[must_use]
    pub fn capture_raw_streams(&self) -> bool {
        self.capture_raw_streams.unwrap_or(false)
    }
}
