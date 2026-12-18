//! A session's tick (`app.md` §7): once every 80 ms while a turn runs, as the
//! TUI's, on a clock that moves. It turns the ring of a running step, moves
//! the light on the session's title in the sidebar, and draws the clock of a
//! turn. Also what the running line shows for the session, by the SDK's rule.
//!
//! Nothing else in the session animates on a frame callback, which would draw
//! it at the display's rate: the one thing that asks for frames continuously
//! is the running line over the content, a view of its own outside the
//! session ([`crate::views::run_line::RunLine`]).

use crate::clock::Clock;
use crate::views::SessionView;

/// The session's tick, its clock, and what the running line shows.
///
/// The clock and the signaller live with the tick, not on the view: the
/// clock decides whether the tick moves at all (a held clock never ticks),
/// and the signaller decides what the running line shows, though the line
/// itself moves on frame callbacks, as its own view, not on the tick.
#[derive(Default)]
pub struct Ticker {
    /// Where the session's time comes from: a held clock is a test's and
    /// never ticks.
    clock: Clock,
    /// How many ticks have passed.
    tick: u32,
    /// The tick task runs.
    ticking: bool,
    /// The tick the turn that runs began at: the sidebar's light starts at
    /// the first letter of the title with each turn ([`Self::light`]).
    light_from: u32,
    /// A turn was running when the ticking was last looked at.
    was_running: bool,
    /// The tick a scripted window holds the sidebar's light at
    /// ([`Self::hold_light`]).
    held_light: Option<u32>,
    /// What the running line shows for this session, and since when a
    /// failure shows: the SDK's rule, fed whenever the activity may have
    /// changed, so a failure's 5 s count from when it happened, in front or
    /// not.
    signaller: agent::turn::Signaller,
}

impl Ticker {
    /// A tick on the wall's clock, at its start.
    pub(in crate::views) fn new() -> Self {
        Self {
            signaller: agent::turn::Signaller::new(),
            ..Self::default()
        }
    }

    /// Where the session's time comes from.
    #[must_use]
    pub const fn clock(&self) -> Clock {
        self.clock
    }

    /// Take the time from `clock`.
    pub(in crate::views) const fn set_clock(&mut self, clock: Clock) {
        self.clock = clock;
    }

    /// Whether the clock is held still (a scripted window): nothing turns or
    /// sweeps, so a render reads the same on every run.
    #[must_use]
    pub fn is_still(&self) -> bool {
        self.clock == Clock::Still
    }

    /// The window's tick (80 ms, once for each step while a turn runs): what
    /// turns the ring of a running step and moves the live line's light and
    /// the sidebar's (the live line's mark counts from the turn's first, see
    /// [`Self::light`]).
    #[must_use]
    pub const fn tick(&self) -> u32 {
        self.tick
    }

    /// The tick the light on this session's title in the sidebar stands at
    /// (`app.md` §7), counted from the turn's first: each turn's light starts at
    /// the first letter. On a held clock none, so a render reads the same on
    /// every run, unless a scripted window holds one ([`Self::hold_light`]).
    #[must_use]
    pub fn light(&self) -> Option<u32> {
        if self.clock == Clock::Still {
            self.held_light
        } else {
            Some(self.tick.wrapping_sub(self.light_from))
        }
    }

    /// Hold the sidebar's light at `tick` on a held clock, so a screenshot
    /// shows it on some letters of the title; for a scripted window.
    pub(in crate::views) const fn hold_light(&mut self, tick: u32) {
        self.held_light = Some(tick);
    }

    /// Whether a turn runs (`running`) as the ticking is looked at: a turn
    /// that begins starts the sidebar's light over. Whether the tick is to
    /// start now: a turn runs on a clock that moves and none ticks yet; it is
    /// marked ticking.
    pub(in crate::views) fn began(&mut self, running: bool) -> bool {
        if running && !self.was_running {
            self.light_from = self.tick;
        }
        self.was_running = running;
        if self.ticking || self.clock == Clock::Still || !running {
            return false;
        }
        self.ticking = true;
        true
    }

    /// The tick task wakes, with a turn running or not: the count moves, or
    /// the ticking stops. Whether it goes on.
    pub(in crate::views) const fn step(&mut self, running: bool) -> bool {
        if running {
            self.tick = self.tick.wrapping_add(1);
        } else {
            self.ticking = false;
        }
        running
    }

    /// Let the running line's rule see the session's `activity` at `now`: a
    /// failure's first sight starts its 5 s, anything else clears it.
    pub(in crate::views) fn see(
        &mut self,
        activity: agent::turn::Activity,
        now: std::time::Instant,
    ) {
        self.signaller.see(activity, now);
    }

    /// What the running line shows for the session's `activity` at `now`.
    #[must_use]
    pub fn signal(
        &self,
        activity: agent::turn::Activity,
        now: std::time::Instant,
    ) -> agent::turn::Signal {
        self.signaller.at(activity, now)
    }

    /// When the failure the running line shows goes out, if one stands.
    #[must_use]
    pub fn goes_out_at(&self) -> Option<std::time::Instant> {
        self.signaller.goes_out_at()
    }
}

impl SessionView {
    /// The session's tick and clock, and what the running line shows.
    #[must_use]
    pub const fn ticker(&self) -> &Ticker {
        &self.ticker
    }
}

#[cfg(test)]
mod tests {
    use super::Ticker;
    use crate::clock::Clock;

    /// A table of steps, and the tick and the light after each.
    #[test]
    fn the_tick_moves_while_a_turn_runs_and_the_light_starts_with_each_turn() {
        let mut ticker = Ticker::new();
        assert!(!ticker.began(false), "no turn, no tick");
        assert!(ticker.began(true));
        assert!(!ticker.began(true), "one tick task at a time");
        assert!(ticker.step(true) && ticker.step(true));
        assert_eq!((ticker.tick(), ticker.light()), (2, Some(2)));
        assert!(!ticker.step(false), "the turn ended");
        assert!(!ticker.began(false));
        assert!(ticker.began(true), "the next turn ticks again");
        assert_eq!((ticker.tick(), ticker.light()), (2, Some(0)));
        ticker.set_clock(Clock::Still);
        assert!(ticker.is_still() && ticker.light().is_none());
        ticker.hold_light(7);
        assert_eq!(ticker.light(), Some(7));
    }
}
