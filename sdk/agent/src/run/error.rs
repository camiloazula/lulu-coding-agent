//! How a run fails: [`RunError`], and [`RunnerBuildError`] before one can start.

use thiserror::Error;

/// Invalid agent-builder states detected before a run can start.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum RunnerBuildError {
    #[error("agent model is required")]
    MissingModel,
}

/// Errors raised by the agent run-loop. Variants preserve the layer that failed
/// while their display strings remain the user-facing messages the UI already
/// rendered.
#[derive(Debug, Clone, Error)]
pub enum RunError {
    #[error("model: {0}")]
    Model(#[from] model::ModelError),
    #[error("{0}")]
    Capability(String),
    #[error("{0}")]
    Budget(String),
    #[error("agent stopped: exceeded {max_iterations} iterations without completing")]
    IterationCap { max_iterations: u32 },
    #[error(
        "agent stopped: the model kept sending tool calls that were refused, {streak} turns in a row"
    )]
    RepeatLoop { streak: u32 },
    #[error("{0}")]
    OutputParse(String),
    #[error("{0}")]
    TaskJoin(String),
    /// A resume could not start: the history does not end on unanswered tool
    /// calls, or a decision names a call that is not one of them.
    #[error("resume: {0}")]
    Resume(String),
}

/// The name [`RunError`] had before it was the run's.
#[deprecated(since = "0.1.0", note = "renamed `RunError`")]
pub type AgentError = RunError;
