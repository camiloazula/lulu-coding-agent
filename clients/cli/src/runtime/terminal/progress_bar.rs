//! The terminal's own progress bar (`docs/design/tui.md` §4): the `ConEmu`
//! "progress state" sequence (OSC 9;4) that Ghostty, iTerm2, Windows
//! Terminal and `WezTerm` draw on the tab or the taskbar. It shows what the
//! conversation does while the window is behind another: a turn running, a
//! question waiting for you, a turn that failed.
//!
//! What the conversation is doing is the reducer's to say
//! ([`agent::turn::Activity`]), and what a sign of it shows, the 5 s of a
//! failure included, is the SDK's rule ([`agent::turn::Signaller`]), the one
//! the app's running line reads too. This file only decides the bytes and
//! their timing. It is the only place a progress sequence is written, and it
//! writes nothing on a terminal that is not known to draw it: an older
//! iTerm2 reads the same sequence as a desktop notification.

use std::time::{Duration, Instant};

use agent::turn::{Activity, Signal, Signaller};
use anstyle_progress::{TermProgress, TermProgressStatus};

/// How often a bar that holds its state is sent again. Ghostty drops a
/// progress state about 15 s after its last update and asks for one at
/// least once a second.
pub(crate) const KEEP_ALIVE: Duration = Duration::from_secs(1);

/// The bytes that set the bar to `signal`, ended with ST (`ESC \`), not BEL: a
/// terminal that does not read the sequence ignores an unfinished ST in
/// silence, where a BEL would beep once a second. Paused and error carry 100,
/// as Windows Terminal and iTerm2 draw them at the value given.
pub(crate) fn sequence(signal: Signal) -> String {
    match signal {
        Signal::Off => TermProgress::remove(),
        Signal::Working => TermProgress::start(),
        Signal::Waiting => TermProgress::start()
            .status(TermProgressStatus::Paused)
            .percent(100),
        Signal::Failed => TermProgress::error().percent(100),
    }
    .to_string()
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
    shown: Signal,
    /// When the bar was last sent.
    sent: Option<Instant>,
    /// What the conversation's activity shows, and for how long a failure
    /// does: the SDK's rule.
    rule: Signaller,
}

impl Reporter {
    pub(crate) const fn new(supported: bool) -> Self {
        Self {
            supported,
            shown: Signal::Off,
            sent: None,
            rule: Signaller::new(),
        }
    }

    /// The bar the terminal was last told to show.
    #[cfg(test)]
    pub(crate) const fn shown(&self) -> Signal {
        self.shown
    }

    /// The bar to send for `activity` at `now`, when one is due.
    pub(crate) fn next(&mut self, activity: Activity, now: Instant) -> Option<Signal> {
        if !self.supported {
            return None;
        }
        let wanted = self.rule.next(activity, now);
        let due = wanted != self.shown
            || (wanted != Signal::Off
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
    pub(crate) fn clear(&mut self) -> Option<Signal> {
        let shown = std::mem::replace(&mut self.shown, Signal::Off);
        self.sent = None;
        (shown != Signal::Off).then_some(Signal::Off)
    }
}

#[cfg(test)]
mod tests {
    use agent::turn::Stop;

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
        assert_eq!(sequence(Signal::Off), REMOVE);
        assert_eq!(sequence(Signal::Working), WORKING);
        assert_eq!(sequence(Signal::Waiting), WAITING);
        assert_eq!(sequence(Signal::Failed), FAILED);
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
        assert_eq!(
            reporter.next(Activity::Working, at(0)),
            Some(Signal::Working)
        );
        for ms in [80, 160, 500, 999] {
            assert_eq!(reporter.next(Activity::Working, at(ms)), None, "{ms}");
        }
        assert_eq!(
            reporter.next(Activity::Working, at(1000)),
            Some(Signal::Working),
            "the keep-alive"
        );
        assert_eq!(reporter.next(Activity::Working, at(1500)), None);
        assert_eq!(
            reporter.next(Activity::Working, at(2000)),
            Some(Signal::Working)
        );
        assert_eq!(reporter.next(Activity::Idle, at(2080)), Some(Signal::Off));
        assert_eq!(reporter.next(Activity::Idle, at(2160)), None);
        assert_eq!(reporter.next(Activity::Idle, at(9000)), None);
    }

    #[test]
    fn a_change_is_sent_at_once_whatever_the_keep_alive() {
        let mut reporter = Reporter::new(true);
        let start = Instant::now();
        assert_eq!(
            reporter.next(Activity::Working, start),
            Some(Signal::Working)
        );
        assert_eq!(
            reporter.next(Activity::Waiting, start + Duration::from_millis(10)),
            Some(Signal::Waiting)
        );
        assert_eq!(
            reporter.next(Activity::Working, start + Duration::from_millis(20)),
            Some(Signal::Working)
        );
    }

    /// The red bar is sent once, kept alive while it shows and taken down once
    /// when the SDK's rule ends it (when, and that it never comes back, is
    /// pinned in `agent::turn`).
    #[test]
    fn a_failure_is_kept_alive_then_taken_down_once() {
        let mut reporter = Reporter::new(true);
        let start = Instant::now();
        let failed = Activity::Stopped(Stop::Failed);
        assert_eq!(
            reporter.next(Activity::Working, start),
            Some(Signal::Working)
        );
        let half = Duration::from_millis(500);
        assert_eq!(reporter.next(failed, start + secs(1)), Some(Signal::Failed));
        assert_eq!(reporter.next(failed, start + secs(1) + half), None);
        assert_eq!(
            reporter.next(failed, start + secs(2)),
            Some(Signal::Failed),
            "the keep-alive reaches the red bar too"
        );
        assert_eq!(reporter.next(failed, start + secs(5)), Some(Signal::Failed));
        assert_eq!(reporter.next(failed, start + secs(6)), Some(Signal::Off));
        for n in 7..30 {
            assert_eq!(
                reporter.next(failed, start + secs(n)),
                None,
                "nothing more is sent for the same failure"
            );
        }
    }

    #[test]
    fn a_stop_by_you_clears_the_bar_and_is_never_red() {
        let mut reporter = Reporter::new(true);
        let start = Instant::now();
        reporter.next(Activity::Working, start);
        assert_eq!(
            reporter.next(Activity::Stopped(Stop::ByYou), start + secs(1)),
            Some(Signal::Off)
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
        assert_eq!(reporter.shown(), Signal::Off);
        assert_eq!(reporter.clear(), None);
    }

    #[test]
    fn clearing_gives_the_bar_back_once() {
        let mut reporter = Reporter::new(true);
        let start = Instant::now();
        reporter.next(Activity::Waiting, start);
        assert_eq!(reporter.shown(), Signal::Waiting);
        assert_eq!(reporter.clear(), Some(Signal::Off));
        assert_eq!(reporter.shown(), Signal::Off);
        assert_eq!(reporter.clear(), None);
        assert_eq!(
            reporter.next(Activity::Waiting, start + Duration::from_millis(1)),
            Some(Signal::Waiting),
            "a bar sent after a clear is sent whole"
        );
    }
}
