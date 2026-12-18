//! How a run fails: [`RunError`], and [`RunnerBuildError`] before one can start.

use std::fmt;

use thiserror::Error;

/// Invalid agent-builder states detected before a run can start.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum RunnerBuildError {
    #[error("agent model is required")]
    MissingModel,
}

/// Errors raised by the agent run-loop. Each variant says what failed, and
/// its display is the user-facing message the UI renders.
#[derive(Debug, Clone, Error)]
pub enum RunError {
    #[error("model: {0}")]
    Model(#[from] model::ModelError),
    /// A capability's `before_turn` failed or panicked.
    #[error("capability '{capability}' could not start the turn: {reason}")]
    BeforeTurn { capability: String, reason: String },
    /// The `before_request` hooks left a request that cannot be sent.
    #[error("before_request hooks produced an invalid request: {reason}")]
    InvalidRequest { reason: String },
    /// The run deferred calls for a decision the agent's frontend cannot give.
    #[error(
        "the run deferred {calls} tool call(s) for a decision; this frontend answers approvals \
         inline and cannot resume them"
    )]
    Deferred { calls: usize },
    #[error("{0}")]
    Budget(ContextFull),
    #[error("agent stopped: exceeded {max_iterations} iterations without completing")]
    IterationCap { max_iterations: u32 },
    #[error(
        "agent stopped: the model kept sending tool calls that were refused, {streak} turns in a row"
    )]
    RepeatLoop { streak: u32 },
    /// The output did not decode as the run's output type.
    #[error("output parse: {error}")]
    OutputParse { error: String },
    /// A structured run's model answered without calling the finish tool.
    #[error("model did not call {finish_tool}")]
    NoFinishCall { finish_tool: String },
    /// A resume could not start: the history does not end on unanswered tool
    /// calls, or a decision names a call that is not one of them.
    #[error("resume: {0}")]
    Resume(String),
}

/// Why a request does not fit the model's context. Each says how much the
/// request needs, against what, and the ways out; after an in-turn compaction
/// ran (`pass`, from `InTurnPass::refusal_words`), what became of it, leading
/// with the other ways out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextFull {
    /// lulu's count of it leaves too little of the window for an answer.
    Window {
        needed: usize,
        window: usize,
        pass: Option<String>,
    },
    /// It is over the input limit learned when the server ran out of memory:
    /// raising the window would not help, setting it drops that limit.
    LearnedLimit {
        needed: usize,
        learned: usize,
        pass: Option<String>,
    },
    /// The server refused it as too large, after the pass ran, without
    /// saying its size.
    Refused { pass: String },
}

impl fmt::Display for ContextFull {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Window {
                needed,
                window,
                pass,
            } => {
                let (tried, run) = pass_words(pass.as_deref());
                write!(
                    formatter,
                    "context full: this request needs ~{needed} tokens, which leaves too little \
                     of the {window}-token window for an answer.{tried} {run}, or raise \
                     context_window from /model settings."
                )
            }
            Self::LearnedLimit {
                needed,
                learned,
                pass,
            } => {
                let (tried, run) = pass_words(pass.as_deref());
                write!(
                    formatter,
                    "context full: this request needs ~{needed} tokens, over the ~{learned} lulu \
                     keeps requests under since the server ran out of memory.{tried} {run}, or \
                     set context_window from /model settings, which drops that limit."
                )
            }
            Self::Refused { pass } => {
                let (tried, run) = pass_words(Some(pass));
                write!(
                    formatter,
                    "context full: the server refused this request as too large for its \
                     context window.{tried} {run}, or raise context_window from /model settings."
                )
            }
        }
    }
}

/// What a refusal adds once a pass ran, and how its way out starts: after a
/// pass, a new conversation comes first, since compacting is what was just
/// tried.
fn pass_words(pass: Option<&str>) -> (String, &'static str) {
    match pass {
        Some(words) => (
            format!(" {words}"),
            "Run /clear for a new conversation, run /compact",
        ),
        None => (String::new(), "Run /compact"),
    }
}

/// The name [`RunError`] had before it was the run's.
#[deprecated(since = "0.1.0", note = "renamed `RunError`")]
pub type AgentError = RunError;
