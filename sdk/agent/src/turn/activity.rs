//! What a conversation is doing as a whole, for a frontend that shows it
//! outside the transcript (the terminal's own progress bar).
//!
//! The classification lives here once, beside the rest of a turn's rules, so
//! that "a cancel is not a failure" is decided where the reducer already
//! decides it, and a frontend never re-derives it from events.

use super::Transcript;

/// How a turn that is no longer running ended, when it did not end well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// The person stopped it (a cancel, a denied approval): not a failure.
    ByYou,
    /// It ended on a problem: a failed run, the model stopped short, the
    /// session layer failed, or the agent went away.
    Failed,
}

/// What the conversation is doing now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    /// Nothing runs and the last turn, if any, ended well.
    Idle,
    /// A turn runs.
    Working,
    /// A question is open on a running turn: it is the person's move.
    Waiting,
    /// The last turn stopped early, and nothing runs since.
    Stopped(Stop),
}

impl Transcript {
    /// What the conversation is doing now. The question belongs to the
    /// frontend (an `agent::question::Prompt`), so it says whether one is
    /// open: a question beats a running turn, as the live line stops for it. A
    /// card left open after its turn ended (a reset, an error that did not
    /// close it) asks nothing of anyone, so it never reads as waiting.
    pub fn activity(&self, question_open: bool) -> Activity {
        if self.live.streaming {
            if question_open {
                Activity::Waiting
            } else {
                Activity::Working
            }
        } else if let Some(stop) = self.live.stopped {
            Activity::Stopped(stop)
        } else {
            Activity::Idle
        }
    }
}
