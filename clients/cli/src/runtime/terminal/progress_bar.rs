//! The terminal's own progress bar (`docs/design/tui.md` §4): the `ConEmu`
//! "progress state" sequence (OSC 9;4) that Ghostty, iTerm2, Windows
//! Terminal and `WezTerm` draw on the tab or the taskbar. It shows what the
//! conversation does while the window is behind another: a turn running, a
//! question waiting for you, a turn that failed.
//!
//! What the conversation is doing is the reducer's to say
//! ([`agent::turn::Activity`]); this file only decides the bytes and their
//! timing. It is the only place a progress sequence is written, and it
//! writes nothing on a terminal that is not known to draw it: an older
//! iTerm2 reads the same sequence as a desktop notification.

use std::time::{Duration, Instant};

use agent::turn::{Activity, Stop};
use anstyle_progress::{TermProgress, TermProgressStatus};

/// How often a bar that holds its state is sent again. Ghostty drops a
/// progress state about 15 s after its last update and asks for one at
/// least once a second.
pub(crate) const KEEP_ALIVE: Duration = Duration::from_secs(1);

/// How long a failed turn shows its red bar before it goes out.
pub(crate) const FAILED_FOR: Duration = Duration::from_secs(5);

/// What the bar shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bar {
    /// No bar.
    Off,
    /// A turn runs: indeterminate.
    Working,
    /// A question waits for you: paused, full.
    Waiting,
    /// A turn failed: error, full.
    Failed,
}

impl Bar {
    /// The bytes that set it, ended with ST (`ESC \`), not BEL: a terminal
    /// that does not read the sequence ignores an unfinished ST in silence,
    /// where a BEL would beep once a second. Paused and error carry 100, as
    /// Windows Terminal and iTerm2 draw them at the value given.
    pub(crate) fn sequence(self) -> String {
        match self {
            Self::Off => TermProgress::remove(),
            Self::Working => TermProgress::start(),
            Self::Waiting => TermProgress::start()
                .status(TermProgressStatus::Paused)
                .percent(100),
            Self::Failed => TermProgress::error().percent(100),
        }
        .to_string()
    }
}

/// Whether this terminal is known to draw the bar: decided once, at
/// start-up, from the environment and whether stdout is a terminal.
pub(crate) fn supported(is_terminal: bool) -> bool {
    anstyle_progress::supports_term_progress(is_terminal)
}

/// What to send, and when: the pure core of the bar. The terminal asks it on
/// every frame; it answers only on a change, and again each [`KEEP_ALIVE`]
/// while a bar shows, so an idle prompt sends nothing, ever.
#[derive(Debug, Clone)]
pub(crate) struct Reporter {
    supported: bool,
    /// What the terminal shows now, as far as it was told.
    shown: Bar,
    /// When the bar was last sent.
    sent: Option<Instant>,
    /// When the turn that failed was first seen to have: its red bar goes
    /// out [`FAILED_FOR`] after.
    failed_since: Option<Instant>,
}

impl Reporter {
    pub(crate) const fn new(supported: bool) -> Self {
        Self {
            supported,
            shown: Bar::Off,
            sent: None,
            failed_since: None,
        }
    }

    /// The bar the terminal was last told to show.
    #[cfg(test)]
    pub(crate) const fn shown(&self) -> Bar {
        self.shown
    }

    /// The bar to send for `activity` at `now`, when one is due.
    pub(crate) fn next(&mut self, activity: Activity, now: Instant) -> Option<Bar> {
        if !self.supported {
            return None;
        }
        if activity == Activity::Stopped(Stop::Failed) {
            self.failed_since.get_or_insert(now);
        } else {
            self.failed_since = None;
        }
        let wanted = match activity {
            Activity::Working => Bar::Working,
            Activity::Waiting => Bar::Waiting,
            Activity::Stopped(Stop::Failed)
                if self
                    .failed_since
                    .is_some_and(|since| now.saturating_duration_since(since) < FAILED_FOR) =>
            {
                Bar::Failed
            }
            Activity::Stopped(_) | Activity::Idle => Bar::Off,
        };
        let due = wanted != self.shown
            || (wanted != Bar::Off
                && self
                    .sent
                    .is_none_or(|sent| now.saturating_duration_since(sent) >= KEEP_ALIVE));
        if !due {
            return None;
        }
        self.shown = wanted;
        self.sent = Some(now);
        Some(wanted)
    }

    /// Take back what was shown, for a way out: the bar to send to remove
    /// it, or nothing when none was up. Once only.
    pub(crate) fn clear(&mut self) -> Option<Bar> {
        let shown = std::mem::replace(&mut self.shown, Bar::Off);
        self.sent = None;
        (shown != Bar::Off).then_some(Bar::Off)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REMOVE: &str = "\x1b]9;4;0;\x1b\\";
    const WORKING: &str = "\x1b]9;4;3;\x1b\\";
    const WAITING: &str = "\x1b]9;4;4;100\x1b\\";
    const FAILED: &str = "\x1b]9;4;2;100\x1b\\";

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// The bytes are pinned, so a bump of the crate that changes them fails
    /// here and not in a terminal.
    #[test]
    fn each_bar_is_its_exact_sequence() {
        assert_eq!(Bar::Off.sequence(), REMOVE);
        assert_eq!(Bar::Working.sequence(), WORKING);
        assert_eq!(Bar::Waiting.sequence(), WAITING);
        assert_eq!(Bar::Failed.sequence(), FAILED);
    }

    #[test]
    fn a_pipe_is_never_a_terminal_that_draws_it() {
        assert!(!supported(false));
    }

    #[test]
    fn an_idle_prompt_sends_nothing_ever() {
        let mut reporter = Reporter::new(true);
        let start = Instant::now();
        for n in 0..100 {
            assert_eq!(reporter.next(Activity::Idle, start + secs(n)), None);
            assert_eq!(
                reporter.next(Activity::Stopped(Stop::ByYou), start + secs(n)),
                None
            );
        }
        assert_eq!(reporter.clear(), None);
    }

    #[test]
    fn a_turn_sends_once_then_each_keep_alive_then_off() {
        let mut reporter = Reporter::new(true);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(reporter.next(Activity::Working, at(0)), Some(Bar::Working));
        for ms in [80, 160, 500, 999] {
            assert_eq!(reporter.next(Activity::Working, at(ms)), None, "{ms}");
        }
        assert_eq!(
            reporter.next(Activity::Working, at(1000)),
            Some(Bar::Working),
            "the keep-alive"
        );
        assert_eq!(reporter.next(Activity::Working, at(1500)), None);
        assert_eq!(
            reporter.next(Activity::Working, at(2000)),
            Some(Bar::Working)
        );
        assert_eq!(reporter.next(Activity::Idle, at(2080)), Some(Bar::Off));
        assert_eq!(reporter.next(Activity::Idle, at(2160)), None);
        assert_eq!(reporter.next(Activity::Idle, at(9000)), None);
    }

    #[test]
    fn a_change_is_sent_at_once_whatever_the_keep_alive() {
        let mut reporter = Reporter::new(true);
        let start = Instant::now();
        assert_eq!(reporter.next(Activity::Working, start), Some(Bar::Working));
        assert_eq!(
            reporter.next(Activity::Waiting, start + Duration::from_millis(10)),
            Some(Bar::Waiting)
        );
        assert_eq!(
            reporter.next(Activity::Working, start + Duration::from_millis(20)),
            Some(Bar::Working)
        );
    }

    #[test]
    fn a_failure_shows_red_for_five_seconds_then_goes_out_once() {
        let mut reporter = Reporter::new(true);
        let start = Instant::now();
        let failed = Activity::Stopped(Stop::Failed);
        assert_eq!(reporter.next(Activity::Working, start), Some(Bar::Working));
        let half = Duration::from_millis(500);
        assert_eq!(reporter.next(failed, start + secs(1)), Some(Bar::Failed));
        assert_eq!(reporter.next(failed, start + secs(1) + half), None);
        assert_eq!(
            reporter.next(failed, start + secs(2)),
            Some(Bar::Failed),
            "the keep-alive reaches the red bar too"
        );
        assert_eq!(reporter.next(failed, start + secs(5)), Some(Bar::Failed));
        assert_eq!(reporter.next(failed, start + secs(6)), Some(Bar::Off));
        for n in 7..30 {
            assert_eq!(
                reporter.next(failed, start + secs(n)),
                None,
                "no second red bar for the same failure"
            );
        }
    }

    #[test]
    fn a_new_failure_gets_its_own_five_seconds() {
        let mut reporter = Reporter::new(true);
        let start = Instant::now();
        let failed = Activity::Stopped(Stop::Failed);
        reporter.next(failed, start);
        assert_eq!(reporter.next(failed, start + secs(6)), Some(Bar::Off));
        assert_eq!(
            reporter.next(Activity::Working, start + secs(7)),
            Some(Bar::Working)
        );
        assert_eq!(
            reporter.next(failed, start + secs(8)),
            Some(Bar::Failed),
            "the timer began again"
        );
    }

    #[test]
    fn a_stop_by_you_clears_the_bar_and_is_never_red() {
        let mut reporter = Reporter::new(true);
        let start = Instant::now();
        reporter.next(Activity::Working, start);
        assert_eq!(
            reporter.next(Activity::Stopped(Stop::ByYou), start + secs(1)),
            Some(Bar::Off)
        );
    }

    #[test]
    fn an_unsupported_terminal_is_never_sent_anything() {
        let mut reporter = Reporter::new(false);
        let start = Instant::now();
        for activity in [
            Activity::Working,
            Activity::Waiting,
            Activity::Stopped(Stop::Failed),
            Activity::Idle,
        ] {
            assert_eq!(reporter.next(activity, start), None);
            assert_eq!(reporter.next(activity, start + secs(60)), None);
        }
        assert_eq!(reporter.shown(), Bar::Off);
        assert_eq!(reporter.clear(), None);
    }

    #[test]
    fn clearing_gives_the_bar_back_once() {
        let mut reporter = Reporter::new(true);
        let start = Instant::now();
        reporter.next(Activity::Waiting, start);
        assert_eq!(reporter.shown(), Bar::Waiting);
        assert_eq!(reporter.clear(), Some(Bar::Off));
        assert_eq!(reporter.shown(), Bar::Off);
        assert_eq!(reporter.clear(), None);
        assert_eq!(
            reporter.next(Activity::Waiting, start + Duration::from_millis(1)),
            Some(Bar::Waiting),
            "a bar sent after a clear is sent whole"
        );
    }
}
