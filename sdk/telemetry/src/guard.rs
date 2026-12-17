//! What [`crate::init`] returns: held for the process's life, it flushes the
//! log file and the OTLP exporter when dropped.

use poisoned_lock::RecoverPoisonedLock;
use tracing_appender::non_blocking::WorkerGuard;

use crate::{shutdown_provider, OTEL_PROVIDER};

/// Drop guard returned by [`init`]. Holds the `tracing-appender` worker guard
/// (flushes the file on drop) and, via [`Drop`], shuts down the OTLP batch
/// span processor so in-flight spans are flushed before the process exits.
pub struct TelemetryGuard {
    pub(crate) _file_guard: WorkerGuard,
    /// Why the configured OTLP export is off for this run, as a notice.
    pub(crate) export_notice: Option<String>,
}

impl TelemetryGuard {
    /// The notice a frontend shows when telemetry was configured but its
    /// exporter could not be built, so this run exports nothing (the log file
    /// is still written). `None` when export runs or was never configured.
    #[must_use]
    pub fn export_notice(&self) -> Option<&str> {
        self.export_notice.as_deref()
    }
}

impl Drop for TelemetryGuard {
    fn drop(&mut self) {
        if let Some(provider) = OTEL_PROVIDER.lock().recover_poisoned().take() {
            // Bounded by the shorter `DROP_SHUTDOWN_TIMEOUT`, not
            // `SHUTDOWN_TIMEOUT` — this runs synchronously on process exit
            // (it can't be detached: the whole point is flushing before the
            // process actually ends), and an 8s hang against a degraded OTLP
            // endpoint is far more noticeable on a `lulu -1` one-shot script
            // than mid-session. A few lost in-flight spans is an acceptable
            // trade for a snappier exit.
            shutdown_provider(provider, DROP_SHUTDOWN_TIMEOUT);
        }
    }
}

/// Shorter bound used only by [`TelemetryGuard::drop`] — see its doc comment.
const DROP_SHUTDOWN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
