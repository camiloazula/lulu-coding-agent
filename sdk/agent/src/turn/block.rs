//! The units a turn is made of: what a person reads, with no colour, glyph,
//! width or key in them. How a block is drawn is the frontend's business.

use model::ToolLabel;
use serde_json::Value;

use crate::{Held, TurnIncomplete};

/// Where a step stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    /// Started, no result yet.
    Running,
    /// Ended with a result that is not a failure.
    Done,
    /// Ended with a failure, or was settled without its own end (denied,
    /// stopped, ended without a result): the result says which.
    Error,
    /// The run itself refused to run the call (a guard, [`Held`]): no tool
    /// failed and nobody denied it. Not a failure, so a frontend shows a
    /// neutral notice of the kind ([`Held::notice`]), not the guard's text
    /// for the model, which stays the result.
    Held(Held),
}

/// Why a step settled without its own end. Its words are
/// [`crate::present`]'s (`STEP_DENIED`, `STEP_STOPPED`, `STEP_NO_RESULT`);
/// what the reducer decides from it keys on this, never on the words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnfinishedStep {
    /// You denied the call.
    Denied,
    /// The turn stopped (a cancel, a deny's stop, a failed run) while it
    /// ran.
    Stopped,
    /// The turn finished (or ended incomplete) and the step never reported
    /// a result.
    NoResult,
}

impl UnfinishedStep {
    /// The words a step settled this way says.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Denied => crate::present::STEP_DENIED,
            Self::Stopped => crate::present::STEP_STOPPED,
            Self::NoResult => crate::present::STEP_NO_RESULT,
        }
    }
}

/// Where a failed turn failed: the run or its server running out of memory
/// (both worth running again), or the session layer around it (it would fail
/// the same way).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    Run,
    OutOfMemory,
    Session,
}

impl Failure {
    /// Whether running the question again could go differently.
    #[must_use]
    pub const fn worth_retrying(self) -> bool {
        matches!(self, Self::Run | Self::OutOfMemory)
    }
}

/// What `enter` on an empty input does after a turn ended on a problem
/// (design spec §9.10), and what `/retry` does: the way forward the problem
/// offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Redo {
    /// The turn stopped before finishing: send a message that resumes it.
    Resume,
    /// The turn failed: run its question again (`/retry`).
    TryAgain,
}

/// What a call printed before it ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    /// The lines, in order.
    pub text: String,
    /// The tool shows no more while it runs: the rest comes with the result.
    pub spent: bool,
}

impl Progress {
    /// Whether nothing was printed (and nothing said).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && !self.spent
    }
}

/// What a turn's work came to by its end: the steps it ran, and the lines
/// its edits and new files added and removed (`TurnView`'s `steps`, `added`
/// and `removed`, counted as the steps settle so a frontend that does not
/// keep its blocks has them too). The footer says it
/// (`present::work_footer`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Tally {
    pub steps: usize,
    pub added: usize,
    pub removed: usize,
}

/// One unit of a transcript.
#[derive(Debug, Clone)]
pub enum Block {
    /// What the person said. `verb_len` is the chars of the known `/command`
    /// it starts with, decided where the command set is.
    UserBar {
        text: String,
        verb_len: Option<usize>,
    },
    /// Model reasoning. While it streams `text` is what has arrived; once the
    /// block settles `elapsed_ms` says how long the model thought.
    Thinking {
        text: String,
        elapsed_ms: Option<u64>,
    },
    /// Answer text. While it streams, a frontend that prints as it goes may
    /// take the settled front of it ([`crate::turn::Transcript::peel_text`]):
    /// `text` is what has not been taken yet.
    Text { text: String },
    /// An answer a capability's `before_finish` sent back for another pass,
    /// set apart from the answer so it is never mistaken for it.
    RejectedDraft {
        text: String,
        capability: String,
        /// The capability's feedback to the model; may run to several lines,
        /// and a frontend shows the first.
        reason: String,
        /// The draft was only one stream's text (`draft_solid_bytes`), so
        /// the reply it belongs to may stand before this block; a rejection
        /// of the whole reply reaches over it and takes that text back too.
        continues: bool,
    },
    /// A tool call, from `ToolStart` to its end.
    ToolCall {
        call_id: String,
        name: String,
        /// What a person reads of the call: the verb and target its tool
        /// declares. Never `name`.
        label: ToolLabel,
        args: Value,
        status: ToolStatus,
        result: Option<String>,
        /// What the call has printed so far ([`crate::AgentEvent::ToolProgress`]):
        /// whole lines. Empty before the first. A call that ends with its
        /// output in the result clears it; one that settles without any
        /// (stopped, denied, timed out) keeps what it printed, as a partial
        /// output.
        progress: Progress,
        /// How long the call took, once it settles.
        elapsed_ms: Option<u64>,
    },
    /// Three or more settled reads (or searches) in a row, folded into one
    /// ([`crate::turn::FOLD_AT`]). Each is a [`Block::ToolCall`].
    Steps { steps: Vec<Block> },
    /// The turn footer: token counts and latency, and what the turn's work
    /// came to ([`Tally`]), for a frontend that has no row of its own for
    /// the work to say it in.
    Stats {
        in_tok: u32,
        out_tok: u32,
        elapsed_ms: u64,
        work: Tally,
    },
    /// The person stopped the turn, `elapsed_ms` into it. Closes the turn
    /// where the footer would have: not an error.
    Cancelled { elapsed_ms: u64 },
    /// The turn stopped before the model finished. In place of an answer, so
    /// the narration above it is never read as one.
    Incomplete { ending: TurnIncomplete },
    /// The turn failed. A cancel is never one (it is [`Block::Cancelled`]).
    Failed { failure: Failure, message: String },
    /// The agent is gone (its event channel closed): nothing more can run.
    AgentGone,
    /// A note in the conversation: a compaction, a cut, a command's output.
    System { text: String },
    /// A command or the frontend failed (not a turn).
    Error { text: String },
}

impl Block {
    /// Whether this closes a part of a turn: the answer text before it can
    /// no longer be part of a draft or of an unfinished turn's narration.
    /// Text, thoughts, notices, rejected drafts and steps do not (the text
    /// streamed since the last call is counted, not looked for between
    /// them).
    pub(crate) fn ends_run(&self) -> bool {
        !matches!(
            self,
            Self::Text { .. }
                | Self::Thinking { .. }
                | Self::System { .. }
                | Self::RejectedDraft { .. }
                | Self::ToolCall { .. }
        )
    }

    /// Whether this is a step that has not ended.
    #[must_use]
    pub fn is_running_step(&self) -> bool {
        matches!(
            self,
            Self::ToolCall {
                status: ToolStatus::Running,
                ..
            }
        )
    }

    /// The call id of a step.
    #[must_use]
    pub fn call_id(&self) -> Option<&str> {
        match self {
            Self::ToolCall { call_id, .. } => Some(call_id),
            _ => None,
        }
    }
}

/// A block that was taken by its consumer (printed, sent), with an id no
/// other taken block shares, so a frontend can keep what it made of it (a
/// rendering cache) without comparing blocks.
#[derive(Debug, Clone)]
pub struct TakenBlock {
    pub id: u64,
    pub block: Block,
}
