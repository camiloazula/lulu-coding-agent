//! The messages a composer sent, walked back with `↑` and forward with `↓`
//! (tui.md §9.1, app.md §9.1), and the attachments each brings back.
//!
//! The history decides which entry a key lands on; a client decides what
//! its input shows then: which of the attachments it does not hold already
//! to put back, and what `↓` does when it is not walking the history (the
//! TUI empties its input, the app does nothing).

use std::collections::HashMap;

/// How many sent messages are kept; the oldest go first.
pub const SENT_HISTORY_CAP: usize = 2_000;

/// The messages a composer sent, walked with `↑` and `↓`, and the
/// attachments kept for them.
#[derive(Debug, Clone)]
pub struct SentHistory<A> {
    /// The sent texts, oldest first.
    entries: Vec<String>,
    /// The attachments an entry brings back, by the entry's exact text.
    attachments: HashMap<String, Vec<A>>,
    /// Steps back from the newest entry (0 is the newest); `None` when not
    /// walking.
    browsing: Option<usize>,
}

/// An entry as `↑` or `↓` brings it back.
#[derive(Debug, PartialEq, Eq)]
pub struct Recalled<'a, A> {
    /// The text that was sent.
    pub text: &'a str,
    /// The attachments kept with it; empty when none were.
    pub attachments: &'a [A],
}

/// What `↓` lands on.
#[derive(Debug, PartialEq, Eq)]
pub enum Newer<'a, A> {
    /// A newer entry.
    Entry(Recalled<'a, A>),
    /// Past the newest: back to what is being written now.
    Present,
}

// By hand, not derived: a derive would ask `A: Clone` and `A: Copy`, though
// both hold only borrows.
impl<A> Clone for Recalled<'_, A> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<A> Copy for Recalled<'_, A> {}

impl<A> Clone for Newer<'_, A> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<A> Copy for Newer<'_, A> {}

impl<A> Default for SentHistory<A> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            attachments: HashMap::new(),
            browsing: None,
        }
    }
}

impl<A> SentHistory<A> {
    /// An empty history, not walking.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether nothing was sent.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entries, oldest first.
    #[must_use]
    pub fn entries(&self) -> &[String] {
        &self.entries
    }

    /// Whether any entry has attachments kept with it.
    #[must_use]
    pub fn has_attachments(&self) -> bool {
        !self.attachments.is_empty()
    }

    /// Where the walk stands: steps back from the newest entry (0 is the
    /// newest), `None` when not walking.
    #[must_use]
    pub fn browsing(&self) -> Option<usize> {
        self.browsing
    }

    /// Stand at the start again: the next `↑` brings the newest entry.
    pub fn stop_browsing(&mut self) {
        self.browsing = None;
    }

    /// A message was sent. Empty text and a repeat of the newest entry are
    /// not kept. Always stops browsing.
    pub fn record(&mut self, text: &str) {
        if self.push(text) {
            self.drop_oldest();
        }
        self.browsing = None;
    }

    /// A saved session's prompts, oldest first, by the same rules as
    /// [`Self::record`]: the session's last prompt is the first `↑` brings.
    /// Stops browsing.
    pub fn seed(&mut self, prompts: impl IntoIterator<Item = String>) {
        for prompt in prompts {
            self.push(&prompt);
        }
        self.drop_oldest();
        self.browsing = None;
    }

    /// Keep `attachments` with the entry `text`, adding the entry when no
    /// entry has that text. Nothing when `attachments` is empty. Entries are
    /// found by their exact text, so an identical older entry brings these
    /// back too. Does not stop browsing.
    pub fn keep_attachments(&mut self, text: &str, attachments: Vec<A>) {
        if attachments.is_empty() {
            return;
        }
        if !self.entries.iter().any(|entry| entry == text) {
            self.entries.push(text.to_owned());
            self.drop_oldest();
        }
        self.attachments.insert(text.to_owned(), attachments);
    }

    /// `↑`: one older; at the oldest, the oldest again. `None` when nothing
    /// was sent.
    pub fn older(&mut self) -> Option<Recalled<'_, A>> {
        let oldest = self.entries.len().checked_sub(1)?;
        let back = self.browsing.map_or(0, |back| (back + 1).min(oldest));
        self.browsing = Some(back);
        self.recalled(back)
    }

    /// `↓`: one newer; past the newest, [`Newer::Present`], and the walk
    /// stops. `None` when not walking.
    pub fn newer(&mut self) -> Option<Newer<'_, A>> {
        let Some(back) = self.browsing?.checked_sub(1) else {
            self.browsing = None;
            return Some(Newer::Present);
        };
        self.browsing = Some(back);
        self.recalled(back).map(Newer::Entry)
    }

    /// The entry `back` steps from the newest, with its attachments.
    fn recalled(&self, back: usize) -> Option<Recalled<'_, A>> {
        let at = self.entries.len().checked_sub(back + 1)?;
        let text = self.entries.get(at)?;
        let attachments = self.attachments.get(text).map_or(&[][..], Vec::as_slice);
        Some(Recalled { text, attachments })
    }

    /// Add `text` as the newest entry unless it is empty or the newest
    /// already. Returns whether it was added.
    fn push(&mut self, text: &str) -> bool {
        if text.is_empty() || self.entries.last().is_some_and(|last| last == text) {
            return false;
        }
        self.entries.push(text.to_owned());
        true
    }

    /// Drop the oldest entries past [`SENT_HISTORY_CAP`], and the
    /// attachments of the texts no entry has any more.
    fn drop_oldest(&mut self) {
        let excess = self.entries.len().saturating_sub(SENT_HISTORY_CAP);
        if excess == 0 {
            return;
        }
        self.entries.drain(..excess);
        let entries = &self.entries;
        self.attachments
            .retain(|text, _| entries.iter().any(|entry| entry == text));
    }
}

#[cfg(test)]
mod tests;
