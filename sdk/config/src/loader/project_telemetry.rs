//! What a project's `.lulu/config.yaml` tried to set that only the user's
//! global config may: where spans and prompts are exported (`telemetry.*`).
//! The merge drops those settings; this module finds them, so the client can
//! say so once.

use super::{find_project_config, parse_file};
use crate::schema::TelemetrySettings;
use std::path::PathBuf;

/// A project config file's telemetry settings, which lulu ignores: the file
/// and the keys it sets, in the order they are documented.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoredProjectTelemetry {
    pub path: PathBuf,
    pub keys: Vec<&'static str>,
}

impl IgnoredProjectTelemetry {
    /// The one-line notice for the user: which file, which keys, and that the
    /// global config is where they belong.
    #[must_use]
    pub fn notice(&self) -> String {
        self.notice_naming(&self.path.display().to_string())
    }

    /// [`Self::notice`] with `path` as the words for the file: a client that
    /// shows a path with its terminal control characters made visible passes it.
    #[must_use]
    pub fn notice_naming(&self, path: &str) -> String {
        format!(
            "{path} sets {}, which lulu ignores: telemetry is configured in your own config \
             file only (/telemetry).",
            self.keys.join(", ")
        )
    }
}

/// The telemetry keys `settings` sets.
fn set_keys(settings: &TelemetrySettings) -> Vec<&'static str> {
    [
        ("telemetry.enabled", settings.enabled.is_some()),
        ("telemetry.endpoint", settings.endpoint.is_some()),
        ("telemetry.experiment_id", settings.experiment_id.is_some()),
        (
            "telemetry.capture_payloads",
            settings.capture_payloads.is_some(),
        ),
    ]
    .into_iter()
    .filter_map(|(key, set)| set.then_some(key))
    .collect()
}

/// The telemetry settings the project config of the working directory sets
/// (and lulu ignores), or `None`. The file is the one the loader merges
/// (`find_project_config`: a user-global file is never a project's).
#[must_use]
pub fn project_telemetry() -> Option<IgnoredProjectTelemetry> {
    let cwd = std::env::current_dir().unwrap_or_default();
    project_telemetry_in(find_project_config(&cwd)?)
}

/// The telemetry keys the project config file at `path` sets, or `None`.
pub(super) fn project_telemetry_in(path: PathBuf) -> Option<IgnoredProjectTelemetry> {
    // A file that does not parse is reported by the loader; not a telemetry
    // matter.
    let keys = set_keys(&parse_file(&path).ok()?.telemetry);
    (!keys.is_empty()).then_some(IgnoredProjectTelemetry { path, keys })
}
