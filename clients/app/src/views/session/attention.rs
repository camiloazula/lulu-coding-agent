//! What a session asks of your attention (`app.md` §5, §13): whether you are
//! looking at it, how many turns ended while you were not, and when its agent
//! last did something that is yours to see. The sidebar orders and marks the
//! session by them.

use crate::clock::Clock;
use crate::views::SessionView;

/// Whether the person looks at the session, and what happened while they
/// did not.
pub struct Attention {
    /// The person is looking at this session: it is in front and the window
    /// is. A turn that ends while they are not looking is `done` in the
    /// sidebar until they look.
    looking: bool,
    /// How many turns finished since the person last looked.
    unseen: u32,
    /// When its agent last did something that is yours to see: a turn
    /// started, a question arrived. What orders it in the sidebar (with when
    /// it was saved); a session only opened has none and keeps its place.
    active: Option<chrono::DateTime<chrono::Utc>>,
}

impl Attention {
    /// A session just opened: looked at, nothing unseen, never active.
    pub(in crate::views) const fn new() -> Self {
        Self {
            looking: true,
            unseen: 0,
            active: None,
        }
    }

    /// Whether the person is looking at this session: it is in front and its
    /// window is the active one.
    #[must_use]
    pub const fn is_looking(&self) -> bool {
        self.looking
    }

    /// How many turns finished since the person last looked.
    #[must_use]
    pub const fn unseen(&self) -> u32 {
        self.unseen
    }

    /// The person looks at the session, or stops: what ended while they did
    /// not is `done` until they do. Whether it changed.
    pub(in crate::views) const fn set_looking(&mut self, looking: bool) -> bool {
        if self.looking == looking {
            return false;
        }
        self.looking = looking;
        if looking && self.unseen > 0 {
            self.unseen = 0;
        }
        true
    }

    /// A turn ended: what ended while nobody looked counts until they do.
    pub(in crate::views) const fn ended_unseen(&mut self) {
        if !self.looking {
            self.unseen = self.unseen.saturating_add(1);
        }
    }

    /// When its agent last did something that is yours to see: a turn
    /// started, a question arrived. `None` for a session only opened.
    #[must_use]
    pub const fn active_at(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        self.active
    }

    /// Something happened that moves the session in the sidebar, at `clock`'s
    /// now.
    pub(in crate::views) fn stir(&mut self, clock: Clock) {
        self.active = Some(clock.stamp());
    }
}

impl SessionView {
    /// Whether the person looks at the session, and what ended while they
    /// did not.
    #[must_use]
    pub const fn attention(&self) -> &Attention {
        &self.attention
    }
}

#[cfg(test)]
mod tests {
    use super::Attention;
    use crate::clock::Clock;

    /// A table of steps, and what is unseen after each.
    #[test]
    fn what_ends_unseen_counts_until_the_person_looks() {
        let mut attention = Attention::new();
        attention.ended_unseen();
        assert_eq!(attention.unseen(), 0, "looked at");
        assert!(!attention.set_looking(true), "no change");
        assert!(attention.set_looking(false));
        attention.ended_unseen();
        attention.ended_unseen();
        assert_eq!((attention.is_looking(), attention.unseen()), (false, 2));
        assert!(attention.set_looking(true));
        assert_eq!(attention.unseen(), 0);
        assert!(attention.active_at().is_none());
        attention.stir(Clock::Still);
        assert_eq!(attention.active_at(), Some(Clock::Still.stamp()));
    }
}
