//! The notices a client says once at its start (tui.md §9.9), in the one
//! order every client says them, each through the sanitiser: they hold paths
//! and names read from disk.

use std::path::PathBuf;

use capabilities_core::sanitize_text;
use config::{Config, Ignored};

use crate::present::text::path_text;

/// What a client knows when it is ready to say its start notices.
#[derive(Debug, Clone)]
pub struct StartFacts {
    /// The folder whose project config is read: the TUI's working directory,
    /// the app's launch workspace.
    pub folder: PathBuf,
    /// The user's own config, after the keys were prepared.
    pub global: Config,
    /// The config the folder runs on.
    pub merged: Config,
    /// The notices about keys (`boot_keys::prepare_off_thread`).
    pub key_notices: Vec<String>,
    /// Telemetry that cannot export this run
    /// (`agent::telemetry::TelemetryGuard::export_notice`).
    pub export_notice: Option<String>,
}

/// The start's notices, in the one order every client says them, each
/// through [`clean`]: the keys' notices; what the folder's project config
/// sets that lulu ignores (telemetry, then settings, then a slot it switched
/// off); each of the user's projects the SDK cannot use
/// ([`crate::commands::project::unusable`]); telemetry that cannot export. Reads
/// files: call it off the UI thread.
///
/// The project config is read as it is, not as a config: a file that is
/// YAML but not a valid config still names the settings it ignores
/// ([`Ignored::in_folder`]).
#[must_use]
pub fn gather(facts: StartFacts) -> Vec<String> {
    let StartFacts {
        folder,
        global,
        merged,
        key_notices,
        export_notice,
    } = facts;
    let ignored = Ignored::in_folder(&folder, &global, &merged);
    let mut notices = key_notices;
    notices.extend(
        ignored
            .telemetry
            .map(|found| found.notice_naming(&path_text(&found.path))),
    );
    notices.extend(
        ignored
            .settings
            .map(|found| found.notice_naming(&path_text(&found.path))),
    );
    notices.extend(
        ignored
            .forbids
            .map(|found| found.notice_naming(&path_text(&found.path))),
    );
    notices.extend(crate::commands::project::unusable(&global));
    notices.extend(export_notice);
    clean(notices)
}

/// Notices as they are shown: each through
/// `capabilities_core::sanitize_text`, which strips what a terminal would
/// obey and keeps `\n` and `\t`. For the notices a client adds after
/// [`gather`] (a resumed session, the sandbox).
#[must_use]
pub fn clean(notices: impl IntoIterator<Item = String>) -> Vec<String> {
    notices
        .into_iter()
        .map(|notice| sanitize_text(&notice).into_owned())
        .collect()
}

#[cfg(test)]
mod tests;
