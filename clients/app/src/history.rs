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
    pub fn walk(&mut self, way: Way) -> Option<T> {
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
mod tests;
