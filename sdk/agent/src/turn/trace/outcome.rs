//! Where a node of the trace stands and how its turn ended, in the words a
//! card, a fact and a reader of a glyph say them.

use super::caption::FactTone;
use crate::present;
use crate::turn::UnfinishedStep;

/// How a turn ended, or that it has not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnStatus {
    Running,
    Done,
    /// You stopped it (a cancel, a deny).
    Cancelled,
    /// The model stopped before it finished.
    Incomplete,
    /// It failed, or the agent went away.
    Failed,
}

impl TurnStatus {
    /// How the turn ended, as a fact says it.
    #[must_use]
    pub const fn fact(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Done => "Done",
            Self::Cancelled => "Stopped",
            Self::Incomplete => "Stopped early",
            Self::Failed => "Failed",
        }
    }

    pub(super) const fn tone(self) -> FactTone {
        match self {
            Self::Running | Self::Done => FactTone::Plain,
            Self::Cancelled | Self::Incomplete | Self::Failed => FactTone::Err,
        }
    }
}

/// Where a node stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeStatus {
    Running,
    /// The turn waits on you: a question, or the call it holds.
    Waiting,
    Done,
    /// It failed, or ended without a result.
    Failed,
    /// You denied it.
    Denied,
    /// The run itself refused to run it (a guard, [`crate::Held`]): neither a
    /// failure nor your denial.
    Held,
    /// The turn stopped before it ended.
    Stopped,
}

impl NodeStatus {
    /// The status in words, for a reader of a drawing that shows it as a
    /// glyph or a colour.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Waiting => present::WAITING_ON_YOU,
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Denied => UnfinishedStep::Denied.words(),
            Self::Held => present::STEP_HELD,
            Self::Stopped => UnfinishedStep::Stopped.words(),
        }
    }

    /// The status as a fact says it: `Done`, `Waiting on you`, `Denied`.
    #[must_use]
    pub const fn fact(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Waiting => "Waiting on you",
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::Denied => "Denied",
            Self::Held => present::STEP_HELD,
            Self::Stopped => "Stopped",
        }
    }

    pub(super) const fn tone(self) -> FactTone {
        match self {
            Self::Waiting => FactTone::Warn,
            Self::Failed | Self::Denied | Self::Stopped => FactTone::Err,
            Self::Held => FactTone::Quiet,
            Self::Running | Self::Done => FactTone::Plain,
        }
    }
}

impl From<UnfinishedStep> for NodeStatus {
    fn from(why: UnfinishedStep) -> Self {
        match why {
            UnfinishedStep::Denied => Self::Denied,
            UnfinishedStep::Stopped => Self::Stopped,
            UnfinishedStep::NoResult => Self::Failed,
        }
    }
}
