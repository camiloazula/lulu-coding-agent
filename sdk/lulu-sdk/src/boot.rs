//! What a client does at its start before it builds an agent: start the log
//! file and span export, apply the capture switches the user saved, and make
//! the user's config explicit with each capability's defaults.
//!
//! Unlike the rest of the SDK, these write to the Lulu home: the logs under
//! `storage.logs()` and the user's `config.yaml`. The client still picks the
//! home and the file, and hands them in.

use std::fmt;
use std::path::PathBuf;

use agent::config::{IgnoredApiKeys, LoggerSettings, Removal};
use agent::providers::RawStreamSink;
use agent::telemetry::{TelemetryError, TelemetryGuard};
use agent::{Config, Registry, StorageDirs};

/// Why [`services`] could not start. Its words and its cause are the
/// failure's own.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BootError {
    /// The log file or the span export did not start.
    #[error(transparent)]
    Telemetry(#[from] TelemetryError),
}

/// What must stay alive while the client runs.
#[must_use]
pub struct Services {
    /// Flushes the log file and the span export when dropped: drop it last.
    pub telemetry: TelemetryGuard,
}

impl fmt::Debug for Services {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Services").finish_non_exhaustive()
    }
}

/// Start the log file and span export under `storage.logs()`, then apply
/// what `cfg` saved for capture ([`apply_capture`]). Once per process:
/// the tracing subscriber is process-wide.
///
/// # Errors
/// [`BootError::Telemetry`] when the log folder cannot be made or a
/// subscriber is installed already (`agent::telemetry::init`). Nothing is
/// captured then.
pub fn services(storage: &StorageDirs, cfg: &Config) -> Result<Services, BootError> {
    let telemetry = agent::telemetry::init(cfg, &storage.logs())?;
    apply_capture(cfg);
    Ok(Services { telemetry })
}

/// Set the two process-wide capture switches from the saved config:
/// `telemetry.capture_payloads` (the prompt and completion on each model
/// call's span) and `logger.capture_raw_streams` (every response's raw
/// stream, to a file under the logs; [`raw_stream_sink`]).
pub fn apply_capture(cfg: &Config) {
    agent::providers::set_trace_payloads(cfg.telemetry.capture_payloads());
    agent::providers::set_raw_stream_sink(raw_stream_sink(&cfg.logger));
}

/// The raw model stream sink `logger.capture_raw_streams` asks for: the
/// telemetry crate's owner-only, retention-pruned file, or none (the
/// default).
#[must_use]
pub fn raw_stream_sink(logger: &LoggerSettings) -> Option<RawStreamSink> {
    logger.capture_raw_streams().then(|| {
        let sink: RawStreamSink = std::sync::Arc::new(agent::telemetry::append_raw_stream);
        sink
    })
}

/// Make the user's config explicit: fill each capability's declared
/// defaults into `global_cfg` and, when that added something, save it to the
/// path `file` gives and settle `global_cfg` on what was written. Steady-state
/// starts add nothing and so do not rewrite the file. `file` is called only
/// when the save is due, so a start that saves nothing makes no folder (as
/// `agent::config::user_config_path` would, for the Lulu home).
///
/// `global_cfg` is the user's own document, never the merged config a session
/// runs on, so a project's provider keys or capability picks never reach the
/// user's file. Sampling and the context window have no universal default
/// and stay unset.
///
/// Not saved when `ignored` names the user's own file (`global: true`): it
/// still holds an `api_key:` line, the save would drop it in the very start
/// that says so, and it may be the only copy of the key. The next save the
/// user asks for, or a start without the line, writes the defaults. A save
/// that fails is let go: the start goes on with the defaults in memory.
///
/// Returns whether `global_cfg` changed. It builds every capability in
/// `registry` once to read its defaults.
pub fn write_capability_defaults(
    global_cfg: &mut Config,
    registry: &Registry,
    file: impl FnOnce() -> PathBuf,
    ignored: &[IgnoredApiKeys],
) -> bool {
    let keeps_file = ignored.iter().any(|ignored| ignored.global);
    let filled = agent::capabilities_core::materialize_defaults(global_cfg, registry);
    if filled && !keeps_file {
        // The document takes what the save wrote, which also gives a first
        // start (no file to read) the record of the file later saves merge by.
        if let Ok(settled) =
            agent::config::save_config_to_path_settling(&file(), global_cfg, Removal::NONE)
        {
            global_cfg.settle(&settled);
        }
    }
    filled
}

#[cfg(test)]
mod tests;
