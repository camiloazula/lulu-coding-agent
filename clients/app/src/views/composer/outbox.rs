//! The messages that wait behind a turn (`app.md` §9): what is written while
//! a turn runs, or while a `/clear` waits for the agent, queues, and one
//! leaves at each end of a turn that no question holds. Also the session id
//! being reserved for the first message, which every send before the first
//! reply shares. Sending is the session's (`composer.rs`); this decides what
//! may leave and when.

use std::collections::VecDeque;

use agent::typed::QUEUE_CAP;

use super::Reserved;
use crate::composer_draft::Submission;

/// The queue behind the running turn, the reservation of the session's id,
/// and the `/clear` that holds them.
#[derive(Default)]
pub(in crate::views) struct Outbox {
    /// What was written while a turn ran, sent in order when it ends.
    queue: VecDeque<Submission>,
    /// The session id being reserved, while it is.
    reserving: Option<Reserved>,
    /// A `/clear` the agent has not finished: the view is already empty, and
    /// the old turn's events are dropped and no message is sent until the
    /// agent's `SessionCleared` (`views/session/sheets.rs`).
    clearing: bool,
}

impl Outbox {
    /// `sent` waits behind the turn, unless the queue is full; whether it
    /// was taken.
    #[must_use]
    pub(in crate::views) fn push(&mut self, sent: Submission) -> bool {
        if self.is_full() {
            return false;
        }
        self.queue.push_back(sent);
        true
    }

    /// Whether as many wait as may ([`QUEUE_CAP`], the TUI's number).
    #[must_use]
    pub(in crate::views) fn is_full(&self) -> bool {
        self.queue.len() >= QUEUE_CAP
    }

    /// The next message to send, taken off the queue, when nothing holds it:
    /// no turn `running`, no question `waiting`, no clear on its way.
    pub(in crate::views) fn next(&mut self, running: bool, waiting: bool) -> Option<Submission> {
        if running || waiting || self.clearing {
            return None;
        }
        self.queue.pop_front()
    }

    /// Take the waiting message `at` off the queue.
    pub(in crate::views) fn take(&mut self, at: usize) -> Option<Submission> {
        self.queue.remove(at)
    }

    /// Drop everything that waits.
    pub(in crate::views) fn clear(&mut self) {
        self.queue.clear();
    }

    /// The waiting messages as they are shown, oldest first.
    pub(in crate::views) fn shown(&self) -> Vec<&str> {
        self.queue.iter().map(|sent| sent.shown.as_str()).collect()
    }

    /// A `/clear` the agent has not finished holds what waits.
    pub(in crate::views) const fn hold_for_clear(&mut self) {
        self.clearing = true;
    }

    /// The `/clear` is over, answered or given up.
    pub(in crate::views) const fn cleared(&mut self) {
        self.clearing = false;
    }

    /// Whether a `/clear` waits for the agent.
    #[must_use]
    pub(in crate::views) const fn is_clearing(&self) -> bool {
        self.clearing
    }

    /// The reservation of the session's id on its way, if one is.
    pub(in crate::views) const fn reserving(&self) -> Option<&Reserved> {
        self.reserving.as_ref()
    }

    /// `reserving` is the reservation on its way now, or none is.
    pub(in crate::views) fn reserve(&mut self, reserving: Option<Reserved>) {
        self.reserving = reserving;
    }
}

#[cfg(test)]
mod tests {
    use super::{Outbox, QUEUE_CAP};
    use crate::composer_draft::Submission;

    fn sent(text: &str) -> Submission {
        Submission {
            shown: text.to_string(),
            text: text.to_string(),
            images: Vec::new(),
            attached: Vec::new(),
        }
    }

    /// A table of steps, and what waits after each.
    #[test]
    fn one_leaves_at_each_end_and_nothing_under_a_question_or_a_clear() {
        let mut outbox = Outbox::default();
        assert!(outbox.push(sent("first")));
        assert!(outbox.push(sent("second")));
        assert!(outbox.push(sent("third")));
        assert!(outbox.next(true, false).is_none(), "a turn runs");
        assert!(outbox.next(false, true).is_none(), "a question waits");
        outbox.hold_for_clear();
        assert!(outbox.is_clearing() && outbox.next(false, false).is_none());
        outbox.cleared();
        let next = outbox.next(false, false).map(|sent| sent.shown);
        assert_eq!(next.as_deref(), Some("first"));
        assert_eq!(outbox.shown(), ["second", "third"]);
        assert_eq!(
            outbox.take(1).map(|sent| sent.shown).as_deref(),
            Some("third")
        );
        assert!(outbox.take(4).is_none());
        outbox.clear();
        assert!(outbox.shown().is_empty() && outbox.reserving().is_none());
    }

    #[test]
    fn push_refuses_at_the_cap_and_takes_again_after_next() {
        let mut outbox = Outbox::default();
        for at in 0..QUEUE_CAP {
            assert!(outbox.push(sent(&format!("message {at}"))));
        }
        assert!(outbox.is_full());
        assert!(!outbox.push(sent("one more")), "the queue is full");
        assert_eq!(outbox.shown().len(), QUEUE_CAP);
        assert!(outbox.next(false, false).is_some());
        assert!(!outbox.is_full());
        assert!(outbox.push(sent("one more")));
        assert_eq!(outbox.shown().last(), Some(&"one more"));
    }
}
