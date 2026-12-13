//! The window's history (`app.md` §7): the entries that were in front one
//! after the other, and the cursor that Back and Forward move along it, as a
//! browser's does.
//!
//! No window types here: the shell keeps a `History<u64>` of its open
//! sessions' keys and this is the logic that does not need a window to be
//! tested.

/// Which way along the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Way {
    /// To the entry that was in front before the one in front.
    Back,
    /// To the entry Back left.
    Forward,
}

impl Way {
    /// The word for the button, its tooltip and its menu item.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Back => "Back",
            Self::Forward => "Forward",
        }
    }
}

/// How many entries a history keeps: the newest.
pub const CAP: usize = 100;

/// The entries in the order they were visited, and which one is in front.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct History<T> {
    entries: Vec<T>,
    /// The entry in front.
    at: usize,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> History<T> {
    /// A history with nothing visited yet.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
            at: 0,
        }
    }

    /// How many entries it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing was visited.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entry in front.
    #[must_use]
    pub fn current(&self) -> Option<&T> {
        self.entries.get(self.at)
    }

    /// Whether there is an entry that way.
    #[must_use]
    pub fn can_go(&self, way: Way) -> bool {
        match way {
            Way::Back => self.at > 0,
            Way::Forward => self.at + 1 < self.entries.len(),
        }
    }
}

impl<T: PartialEq + Clone> History<T> {
    /// `entry` comes to the front by some way other than Back or Forward:
    /// what was ahead of the cursor is dropped and the entry goes after it.
    /// The entry already in front adds nothing, and the oldest entries go
    /// past [`CAP`].
    pub fn visit(&mut self, entry: T) {
        if self.current() == Some(&entry) {
            return;
        }
        if !self.entries.is_empty() {
            self.entries.truncate(self.at + 1);
        }
        self.entries.push(entry);
        self.at = self.entries.len() - 1;
        if self.entries.len() > CAP {
            self.entries.remove(0);
            self.at -= 1;
        }
    }

    /// The cursor goes one entry `way` and the entry reached comes back;
    /// `None` at an end, where it stays.
    pub fn go(&mut self, way: Way) -> Option<T> {
        if !self.can_go(way) {
            return None;
        }
        match way {
            Way::Back => self.at -= 1,
            Way::Forward => self.at += 1,
        }
        self.current().cloned()
    }

    /// Every visit of the entries in `gone` is dropped, and entries that
    /// became neighbours and are equal are one. The cursor stays on its entry;
    /// when that went, it moves to the nearest entry before it that is left,
    /// else to the first one after.
    pub fn forget(&mut self, gone: &[T]) {
        let old = self.at;
        let mut kept: Vec<T> = Vec::new();
        let mut at = 0;
        for (i, entry) in std::mem::take(&mut self.entries).into_iter().enumerate() {
            if !gone.contains(&entry) && kept.last() != Some(&entry) {
                kept.push(entry);
            }
            if i <= old {
                at = kept.len().saturating_sub(1);
            }
        }
        self.entries = kept;
        self.at = at;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walked(entries: &[char], at: usize) -> History<char> {
        History {
            entries: entries.to_vec(),
            at,
        }
    }

    #[test]
    fn a_visit_goes_after_the_cursor_and_drops_what_was_ahead() {
        let mut history = walked(&['A', 'B', 'C'], 1);
        history.visit('D');
        assert_eq!(history, walked(&['A', 'B', 'D'], 2));
        assert!(!history.can_go(Way::Forward));
    }

    #[test]
    fn visiting_the_entry_in_front_adds_nothing() {
        let mut history = History::new();
        history.visit('A');
        history.visit('A');
        assert_eq!(history, walked(&['A'], 0));
        history.visit('B');
        history.visit('B');
        assert_eq!(history, walked(&['A', 'B'], 1));
    }

    #[test]
    fn back_and_forward_move_the_cursor_and_stop_at_the_ends() {
        let mut history = walked(&['A', 'B', 'C'], 2);
        assert_eq!(history.go(Way::Forward), None);
        assert_eq!(history.go(Way::Back), Some('B'));
        assert_eq!(history.go(Way::Back), Some('A'));
        assert_eq!(history.go(Way::Back), None);
        assert!(!history.can_go(Way::Back));
        assert!(history.can_go(Way::Forward));
        assert_eq!(history.go(Way::Forward), Some('B'));
        assert_eq!(history.current(), Some(&'B'));
    }

    #[test]
    fn forgetting_an_entry_takes_every_visit_of_it_and_joins_its_neighbours() {
        let mut history = walked(&['A', 'B', 'A'], 2);
        history.forget(&['B']);
        assert_eq!(history, walked(&['A'], 0));
    }

    #[test]
    fn the_cursor_stays_on_its_entry_when_others_are_forgotten() {
        let mut history = walked(&['A', 'B', 'A', 'C'], 3);
        history.forget(&['B']);
        assert_eq!(history, walked(&['A', 'C'], 1));
        assert_eq!(history.current(), Some(&'C'));
    }

    #[test]
    fn forgetting_the_entry_in_front_falls_back_to_the_one_before_else_the_first_after() {
        let mut history = walked(&['A', 'B', 'C'], 1);
        history.forget(&['B']);
        assert_eq!(history, walked(&['A', 'C'], 0));

        let mut history = walked(&['A', 'B', 'C'], 1);
        history.forget(&['A', 'B']);
        assert_eq!(history, walked(&['C'], 0));
    }

    #[test]
    fn forgetting_everything_leaves_nowhere_to_go() {
        let mut history = walked(&['A', 'B'], 1);
        history.forget(&['A', 'B']);
        assert!(history.is_empty());
        assert_eq!(history.current(), None);
        assert!(!history.can_go(Way::Back));
        assert!(!history.can_go(Way::Forward));
        assert_eq!(history.go(Way::Back), None);
    }

    #[test]
    fn the_history_keeps_its_newest_entries_up_to_the_cap() {
        let mut history = History::new();
        for entry in 0..CAP + 5 {
            history.visit(entry);
        }
        assert_eq!(history.len(), CAP);
        assert_eq!(history.current(), Some(&(CAP + 4)));
        assert_eq!(history.go(Way::Back), Some(CAP + 3));
        let mut back = 0;
        while history.go(Way::Back).is_some() {
            back += 1;
        }
        assert_eq!(back, CAP - 2);
        assert_eq!(history.current(), Some(&5));
    }
}
