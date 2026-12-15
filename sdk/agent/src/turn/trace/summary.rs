//! A turn in one line, for a frontend that marks each turn of a session in
//! a column of its own (the app's turn rail): where the turn stands, its
//! title as its frame says it, and the first line of your message. It reads
//! the turn's record and its blocks, never its nodes, so a frontend that
//! draws no trace (the conversation) pays for no graph.

use super::{ms, outcome, turn_title, TurnOutcome};
use crate::present;
use crate::turn::Transcript;

/// What a turn's mark says of it, beyond where it is: nothing, or the one
/// thing a reader should see from afar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnStanding {
    /// It ended (well, or stopped by you), or it was saved: nothing to see.
    Quiet,
    /// It runs.
    Running,
    /// It waits on you to answer a question.
    Waiting,
    /// It failed, or the model stopped before it finished.
    Failed,
}

/// One turn, summed up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnSummary {
    /// Its number, from 1.
    pub n: usize,
    pub outcome: TurnOutcome,
    pub standing: TurnStanding,
    /// It was replayed from a saved session.
    pub saved: bool,
    /// Its frame's title (`TraceTurn::title`): `Turn 3 · 7.8s · 19k → 140`,
    /// `running` for its time while it runs.
    pub title: String,
    /// The first line of the message that began it; empty for a turn nobody
    /// asked for (a `/retry`, a compaction).
    pub message: String,
}

impl TurnSummary {
    /// The turn has ended: nothing about it changes any more, so a reader
    /// may keep it.
    #[must_use]
    pub fn ended(&self) -> bool {
        self.outcome != TurnOutcome::Running
    }
}

impl TurnStanding {
    /// Where a turn that `outcome`, and `waiting` on you, stands.
    #[must_use]
    pub const fn of(outcome: TurnOutcome, waiting: bool) -> Self {
        match outcome {
            TurnOutcome::Running if waiting => Self::Waiting,
            TurnOutcome::Running => Self::Running,
            TurnOutcome::Failed | TurnOutcome::Incomplete => Self::Failed,
            TurnOutcome::Done | TurnOutcome::Cancelled => Self::Quiet,
        }
    }

    /// What it says, for a reader of a mark drawn as a colour: nothing when
    /// it is quiet.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Quiet => "",
            Self::Running => "running",
            Self::Waiting => present::WAITING_ON_YOU,
            Self::Failed => "failed",
        }
    }
}

impl Transcript {
    /// Turn `turn` (from 0) summed up, read without the others and without
    /// its nodes; `None` for a turn the conversation does not have.
    #[must_use]
    pub fn turn_summary(&self, turn: usize) -> Option<TurnSummary> {
        let view = self.turn_view(turn)?;
        let mark = self.marks.get(turn)?;
        let outcome = outcome(&view);
        let elapsed_ms = match mark.ended {
            Some(ended) if !mark.saved => ms(mark.began, ended),
            _ => 0,
        };
        // A saved turn kept no tokens; its record says none.
        let tokens = mark.log.tokens();
        Some(TurnSummary {
            n: turn + 1,
            outcome,
            standing: TurnStanding::of(outcome, mark.log.waits_on_you()),
            saved: mark.saved,
            title: turn_title(turn + 1, outcome, mark.saved, elapsed_ms, tokens),
            message: mark
                .message
                .as_deref()
                .map(|message| crate::first_line(message).to_string())
                .unwrap_or_default(),
        })
    }
}
