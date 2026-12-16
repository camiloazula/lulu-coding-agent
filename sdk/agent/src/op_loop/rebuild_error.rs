//! [`RebuildError`]: why the agent did not adopt a rebuilt bundle.

use providers::ResolveError;

use crate::BundleBuildError;

/// Why a rebuild (a model change, a config reload) did not adopt a new
/// bundle: the agent goes on with the one it has. `label` says what the
/// rebuild was for, as the words a frontend shows begin.
#[derive(Debug, thiserror::Error)]
pub enum RebuildError {
    /// A model change named a provider the config does not answer to: refused
    /// before anything was rebuilt, in the resolver's words.
    #[error(transparent)]
    Resolve(ResolveError),
    /// The OS would not start the build's thread.
    #[error("{label}: failed to start build thread: {error}")]
    StartThread {
        label: String,
        error: std::io::Error,
    },
    /// The build was started and is not where the agent keeps it.
    #[error("{label}: internal build tracking failed")]
    BuildTracking { label: String },
    /// The built bundle is not where the agent keeps it.
    #[error("{label}: candidate tracking failed")]
    CandidateTracking { label: String },
    /// The built bundle went before the agent adopted it.
    #[error("{label}: candidate disappeared before adoption")]
    CandidateGone { label: String },
    /// The bundle could not be built from the options.
    #[error("{label}: {error}")]
    Build {
        label: String,
        error: BundleBuildError,
    },
    /// The build panicked, in the panic's words.
    #[error("agent build task failed unexpectedly: {message}")]
    Panicked { message: String },
    /// The build's thread ended without an answer.
    #[error("agent build task stopped unexpectedly: {error}")]
    Stopped {
        error: tokio::sync::oneshot::error::RecvError,
    },
}
