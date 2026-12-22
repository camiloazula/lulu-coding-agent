//! The notices a client says once at its start, in the one
//! order every client says them, each through the sanitiser: they hold paths
//! and names read from disk.

use std::path::PathBuf;

use capabilities_core::sandbox::PLATFORM_HAS_SANDBOX;
use capabilities_core::{sanitize_text, shell_program, ShellProgramError};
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
    /// What this machine cannot do for the model's commands
    /// ([`machine_notices`]).
    pub machine_notices: Vec<String>,
}

/// What this machine cannot do for the model's commands, for
/// [`StartFacts::machine_notices`]: no shell to run them with, or no sandbox to
/// run them in (Windows).
#[must_use]
pub fn machine_notices() -> Vec<String> {
    machine_words(shell_program().err(), PLATFORM_HAS_SANDBOX)
}

fn machine_words(missing_shell: Option<ShellProgramError>, has_sandbox: bool) -> Vec<String> {
    missing_shell
        .map(|error| format!("Commands cannot run: {error}."))
        .into_iter()
        .chain((!has_sandbox).then(|| crate::commands::sandbox::UNAVAILABLE.to_string()))
        .collect()
}

/// The start's notices, in the one order every client says them, each
/// through [`clean`]: the keys' notices; what the folder's project config
/// sets that lulu ignores (telemetry, then settings, then a slot it switched
/// off); each of the user's projects the SDK cannot use
/// ([`crate::commands::project::unusable`]); telemetry that cannot export;
/// what the machine cannot do for commands. Reads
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
        machine_notices,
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
    notices.extend(machine_notices);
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
