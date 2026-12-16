//! Why the logs or the span export could not start.

use std::fmt::Write as _;
use std::path::PathBuf;

/// Why [`crate::init`] could not start the logs, or why the span export
/// could not be built. Each sentence is followed by its cause, the error's
/// `source`: a printer of the chain (`{:#}` of an `anyhow::Error`) writes
/// both, and `Display` writes the sentence alone.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TelemetryError {
    /// The log folder could not be made, or made private.
    #[error("creating log dir {}", .dir.display())]
    LogDir {
        /// The folder `init` was given.
        dir: PathBuf,
        /// What the file system said.
        #[source]
        error: std::io::Error,
    },
    /// A tracing subscriber was installed already, in this process.
    #[error("installing global tracing subscriber")]
    Subscriber {
        /// What `tracing-subscriber` said.
        #[source]
        error: tracing_subscriber::util::TryInitError,
    },
    /// The OTLP span exporter could not be built.
    #[error("building OTLP span exporter")]
    Exporter {
        /// What the exporter's builder said.
        #[source]
        error: opentelemetry_otlp::ExporterBuildError,
    },
}

impl TelemetryError {
    /// The sentence, then each cause after `": "`, as a printer of the
    /// chain writes them.
    pub(crate) fn with_causes(&self) -> String {
        let mut words = self.to_string();
        let mut cause = std::error::Error::source(self);
        while let Some(error) = cause {
            let _ = write!(words, ": {error}");
            cause = error.source();
        }
        words
    }
}
