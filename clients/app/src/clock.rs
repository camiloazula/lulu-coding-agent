//! The time the window reads: how long a turn took, and how long ago a
//! session was used. A test holds it still, so a render reads the same on
//! every run and can become a reference (`app.md` §11, #463). A value each
//! window owns, never a process static.

use std::time::Instant;

/// Where the window's time comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Clock {
    /// The wall clock.
    #[default]
    Wall,
    /// Held still: every turn takes no time, and every session was used
    /// `just now` (now is the epoch, so each saved time is ahead of it).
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

    /// Now, in UTC.
    pub fn now_utc(self) -> chrono::DateTime<chrono::Utc> {
        match self {
            Self::Wall => chrono::Utc::now(),
            Self::Still => chrono::DateTime::UNIX_EPOCH,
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
        assert_eq!(Clock::Still.now_utc(), chrono::DateTime::UNIX_EPOCH);
    }
}
