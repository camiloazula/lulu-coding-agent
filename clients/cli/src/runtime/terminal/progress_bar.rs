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
mod tests;
