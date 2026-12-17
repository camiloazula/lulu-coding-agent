//! What a conversation is doing as a whole, for a frontend that shows it
//! outside the transcript: the terminal's own progress bar, the window's
//! running line over its content.
//!
//! The classification lives here once, beside the rest of a turn's rules, so
//! that "a cancel is not a failure" is decided where the reducer already
//! decides it, and a frontend never re-derives it from events. What such a
//! sign shows for it ([`Signal`]), and how long a failure shows, is decided
//! here too ([`Signaller`]): both frontends that draw one read it, and each
//! keeps only its drawing.

use std::time::{Duration, Instant};

use super::Transcript;

/// How long a failed turn shows its sign (red) before it goes out.
pub const FAILED_FOR: Duration = Duration::from_secs(5);

/// How a turn that is no longer running ended, when it did not end well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnStop {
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
    Stopped(TurnStop),
}

/// What a sign of the conversation's activity shows: the terminal's progress
/// bar, the window's running line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// Nothing: idle, cancelled, a denied approval, a failure shown long
    /// enough.
    Off,
    /// A turn runs.
    Working,
    /// A question waits for you.
    Waiting,
    /// The turn failed, for [`FAILED_FOR`] from when it was first seen to.
    Failed,
}

/// The one rule from an [`Activity`] and a time to the [`Signal`] to show.
/// It reads no clock: the frontend passes the time, its own (a test's held
/// one included). A failure shows from when it is first seen for
/// [`FAILED_FOR`]; any other activity clears that, so the same failure never
/// shows red twice and a new one gets its own 5 s.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Signaller {
    /// When the failure that stands was first seen.
    failed_since: Option<Instant>,
}

impl Signaller {
    /// A rule that has seen nothing yet.
    #[must_use]
    pub const fn new() -> Self {
        Self { failed_since: None }
    }

    /// See `activity` at `now`: a failure's first sight starts its time, any
    /// other activity forgets it.
    pub fn see(&mut self, activity: Activity, now: Instant) {
        if activity == Activity::Stopped(TurnStop::Failed) {
            self.failed_since.get_or_insert(now);
        } else {
            self.failed_since = None;
        }
    }

    /// The signal for `activity` at `now`, as last seen ([`Self::see`]): a
    /// failure never seen shows nothing.
    #[must_use]
    pub fn at(&self, activity: Activity, now: Instant) -> Signal {
        match activity {
            Activity::Working => Signal::Working,
            Activity::Waiting => Signal::Waiting,
            Activity::Stopped(TurnStop::Failed)
                if self
                    .failed_since
                    .is_some_and(|since| now.saturating_duration_since(since) < FAILED_FOR) =>
            {
                Signal::Failed
            }
            Activity::Stopped(_) | Activity::Idle => Signal::Off,
        }
    }

    /// See `activity` at `now` and give its signal.
    pub fn next(&mut self, activity: Activity, now: Instant) -> Signal {
        self.see(activity, now);
        self.at(activity, now)
    }

    /// When the failure that stands stops showing, so a frontend that draws
    /// only when something changes can draw once more then.
    #[must_use]
    pub fn goes_out_at(&self) -> Option<Instant> {
        self.failed_since.map(|since| since + FAILED_FOR)
    }
}

impl Activity {
    /// What the conversation `transcript` holds is doing now. The question
    /// belongs to the frontend (an `agent::question::Prompt`), so it says
    /// whether one is open: a question beats a running turn, as the live line
    /// stops for it. A card left open after its turn ended (a reset, an error
    /// that did not close it) asks nothing of anyone, so it never reads as
    /// waiting.
    #[must_use]
    pub fn of(transcript: &Transcript, question_open: bool) -> Self {
        if transcript.live.streaming {
            if question_open {
                Self::Waiting
            } else {
                Self::Working
            }
        } else if let Some(stop) = transcript.live.stopped {
            Self::Stopped(stop)
        } else {
            Self::Idle
        }
    }
}
