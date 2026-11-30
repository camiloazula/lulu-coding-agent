//! The time the window reads: how long a turn took, and how long ago a
//! session was used. A test holds it still, so a render reads the same on
//! every run and can become a reference (`app.md` §11, #463). A value each
//! window owns, never a process static.

use std::time::Instant;

/// The home folder a window with its clock held still names paths under, so a
/// board that shows one reads the same on every machine.
pub const STILL_HOME: &str = "/Users/you";

/// The moment a window with its clock held still takes for now: a day before
/// any run of the tests, so a session a test saves is `just now` and the boards'
/// scripted rows, made relative to it, fall in the same day groups every time.
pub const STILL_NOW: &str = "2026-10-19T12:00:00Z";

/// The time zone a day is read in: the person's, or UTC for a window on a
/// held clock, so a board's days are the same on every machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    /// The person's own, with the offset in force on the day asked about (a
    /// session saved before a change of clocks is in its own day).
    Local,
    /// Universal time.
    Utc,
}

impl Zone {
    /// The calendar day `moment` falls on in this zone.
    #[must_use]
    pub fn day(self, moment: chrono::DateTime<chrono::Utc>) -> chrono::NaiveDate {
        match self {
            Self::Local => moment.with_timezone(&chrono::Local).date_naive(),
            Self::Utc => moment.date_naive(),
        }
    }
}

/// Where the window's time comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Clock {
    /// The wall clock.
    #[default]
    Wall,
    /// Held still: every turn takes no time, now is [`STILL_NOW`] (before any
    /// session a test saves, so those were used `just now`, and the days of the
    /// rows a board scripts are the same on every run), and the home folder
    /// paths are named under is [`STILL_HOME`].
    Still,
}

impl Clock {
    /// Milliseconds since `since`.
    pub fn elapsed_ms(self, since: Instant) -> u64 {
        match self {
            Self::Wall => u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX),
            Self::Still => 0,
        }
    }

    /// The home folder paths are named under (`~/…`): the real one, or
    /// [`STILL_HOME`] while the clock is held still.
    pub fn home(self) -> Option<std::path::PathBuf> {
        match self {
            Self::Wall => std::env::home_dir(),
            Self::Still => Some(std::path::PathBuf::from(STILL_HOME)),
        }
    }

    /// The zone days are read in: the person's, or UTC while held still.
    #[must_use]
    pub const fn zone(self) -> Zone {
        match self {
            Self::Wall => Zone::Local,
            Self::Still => Zone::Utc,
        }
    }

    /// Now, in UTC.
    pub fn now_utc(self) -> chrono::DateTime<chrono::Utc> {
        match self {
            Self::Wall => chrono::Utc::now(),
            Self::Still => chrono::DateTime::parse_from_rfc3339(STILL_NOW)
                .map_or(chrono::DateTime::UNIX_EPOCH, |now| now.to_utc()),
        }
    }

    /// The moment of something that just happened, to set beside the times
    /// sessions were saved at (`directory::entries`): now, or, on a held
    /// clock, later than any time a scripted session was saved at.
    #[must_use]
    pub fn stamp(self) -> chrono::DateTime<chrono::Utc> {
        match self {
            Self::Wall => chrono::Utc::now(),
            Self::Still => chrono::DateTime::<chrono::Utc>::MAX_UTC,
        }
    }

    /// How far the clock of day is from universal time: the person's offset
    /// now, or none while held still, as [`Self::zone`] reads days.
    #[must_use]
    pub fn offset(self) -> chrono::FixedOffset {
        match self.zone() {
            Zone::Local => *chrono::Local::now().offset(),
            Zone::Utc => chrono::Offset::fix(&chrono::Utc),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_still_clock_never_moves() {
        let long_ago = Instant::now();
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert_eq!(Clock::Still.elapsed_ms(long_ago), 0);
        assert!(Clock::Wall.elapsed_ms(long_ago) >= 5);
        assert_eq!(
            Clock::Still.now_utc().to_rfc3339(),
            "2026-10-19T12:00:00+00:00"
        );
        assert_eq!(
            Clock::Still.stamp(),
            chrono::DateTime::<chrono::Utc>::MAX_UTC,
            "after every saved time"
        );
        assert!(Clock::Wall.stamp() > chrono::DateTime::UNIX_EPOCH);
        assert_eq!(
            Clock::Still.home().as_deref(),
            Some(std::path::Path::new("/Users/you"))
        );
        assert_eq!(
            Clock::Still.offset().local_minus_utc(),
            0,
            "held still, UTC"
        );
    }
}
