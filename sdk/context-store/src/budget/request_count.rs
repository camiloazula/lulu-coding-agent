//! How big a request really is: lulu's estimate, corrected by what the
//! server last reported (`docs/design/engines.md`, "Counting").
//!
//! The estimate ([`model::estimate`]) is a byte count scaled by a fixed rate.
//! Every response reports the true prompt size of the request it answered,
//! so after one response the ratio between the two is known for that model:
//! applied to the request just sent it gives back exactly the reported
//! number, and applied to a grown request it gives the reported number plus
//! the growth, scaled. One ratio per model, kept in the session's state, so
//! the next turn's first request is corrected too.
//!
//! A report is only learned from when it is plausible. Some engines cut a
//! long prompt without an error and report what they kept; learning from that
//! would shrink every later count and switch the budget off exactly when it
//! matters. A report under half of what was sent is such a cut, with or
//! without history: no honest tokenizer runs that far below the estimate.
//!
//! What this cannot see: an engine that cuts at a fixed size while the request
//! grows a little each step reports a slowly falling ratio, which is learned
//! until it crosses the floor. The budget therefore never drops below half
//! strength, and the cut is named when it does. Judging growth step by step
//! was tried and named honest servers as cuts: a chat template that drops
//! earlier reasoning makes a request grow in the estimate far more than in the
//! server's count.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

use crate::RecoverPoisonedLock;
use crate::SessionState;

/// Per-model correction of the estimate, from the last plausible report.
#[derive(Debug, Default)]
pub struct RequestCount {
    ratios: RwLock<HashMap<String, f64>>,
    /// Exact counts that failed in a row, per model.
    failed_counts: RwLock<HashMap<String, u32>>,
    /// The models a server reported a prompt larger than their known
    /// window for, until the session reads their limits again.
    beyond_window: RwLock<HashSet<String>>,
}

/// What a response's reported prompt size said about the request it answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observed {
    /// The server reported no prompt size: the estimate stands.
    Unreported,
    /// The reported size corrected the estimate; `tokens` is the request's
    /// size as the server counted it.
    Counted { tokens: usize },
    /// The server read far less than lulu sent: it cut the conversation
    /// silently, as some engines do (`docs/design/engines.md`, "Silent
    /// truncation"). `expected` is lulu's count of what it sent, `reported`
    /// what was read. A cut teaches the ratio nothing.
    Cut { expected: usize, reported: usize },
}

impl RequestCount {
    const STATE_OWNER: &'static str = "agent";
    const STATE_NAME: &'static str = "request_count";

    /// The lowest plausible ratio of reported to estimated tokens. The
    /// estimate assumes 3 bytes a token and the densest text measured runs
    /// 5.1 (Rust code), so an honest count is at least ~0.59 of the estimate;
    /// a report under half of it is a cut, not a correction.
    const PLAUSIBLE_RATIO_FLOOR: f64 = 0.5;

    /// The highest ratio learned: one odd report (a usage field that counts
    /// something else) must not swing every later estimate.
    const RATIO_CEILING: f64 = 4.0;

    /// The session's counter, created on first use.
    #[must_use]
    pub fn for_session(state: &SessionState) -> Arc<Self> {
        state.get_or_insert_with(Self::STATE_OWNER, Self::STATE_NAME, Self::default)
    }

    /// The correction for `model`, once a response has reported a plausible
    /// size.
    #[must_use]
    pub fn ratio(&self, model: &str) -> Option<f64> {
        self.ratios.read().recover_poisoned().get(model).copied()
    }

    /// `estimate` corrected for `model`; the estimate itself until a
    /// response has reported a plausible size.
    #[must_use]
    pub fn count(&self, model: &str, estimate: usize) -> usize {
        self.ratio(model)
            .map_or(estimate, |ratio| scale(estimate, ratio))
    }

    /// Learn from a response: `sent` is the estimate of the request it
    /// answered, `reported` the prompt size the server gave (`0` when it gave
    /// none).
    pub fn observe(&self, model: &str, sent: usize, reported: u32) -> Observed {
        let reported = reported as usize;
        if reported == 0 || sent == 0 {
            return Observed::Unreported;
        }
        let ratio = reported as f64 / sent as f64;
        if ratio < Self::PLAUSIBLE_RATIO_FLOOR {
            return Observed::Cut {
                expected: self.count(model, sent),
                reported,
            };
        }
        self.ratios
            .write()
            .recover_poisoned()
            .insert(model.to_string(), ratio.min(Self::RATIO_CEILING));
        // A server that reported a size is awake: its count may answer now
        // (a cold oMLX fails its first counts while the model loads).
        self.failed_counts.write().recover_poisoned().remove(model);
        Observed::Counted { tokens: reported }
    }
}

impl RequestCount {
    /// How many exact counts in a row may fail (no count endpoint, an
    /// error, a timeout) before the session stops asking for `model`'s: a
    /// slow engine must not cost every request the wait.
    const MAX_FAILED_COUNTS: u32 = 2;

    /// Whether an exact count is still worth asking `model`'s engine for.
    #[must_use]
    pub fn exact_counts_available(&self, model: &str) -> bool {
        self.failed_counts
            .read()
            .recover_poisoned()
            .get(model)
            .is_none_or(|failed| *failed < Self::MAX_FAILED_COUNTS)
    }

    /// Note that an exact count for `model` failed.
    pub fn exact_count_failed(&self, model: &str) {
        *self
            .failed_counts
            .write()
            .recover_poisoned()
            .entry(model.to_string())
            .or_insert(0) += 1;
    }

    /// Rebase `model`'s correction on an exact count: `exact` is the size the
    /// engine's own count endpoint gave the request whose estimate was
    /// `estimate`. Unlike a reported size it cannot be a cut, so any ratio
    /// is taken, up to the ceiling.
    pub fn rebase(&self, model: &str, estimate: usize, exact: usize) {
        if estimate == 0 || exact == 0 {
            return;
        }
        let ratio = exact as f64 / estimate as f64;
        self.ratios
            .write()
            .recover_poisoned()
            .insert(model.to_string(), ratio.min(Self::RATIO_CEILING));
        self.failed_counts.write().recover_poisoned().remove(model);
    }
}

impl RequestCount {
    /// Note that the server reported a prompt larger than `model`'s known
    /// window: it serves more than lulu thought, so its limits are worth
    /// reading again.
    pub fn note_beyond_window(&self, model: &str) {
        self.beyond_window
            .write()
            .recover_poisoned()
            .insert(model.to_string());
    }

    /// Whether a server reported a prompt beyond `model`'s window since
    /// the last time this was asked.
    pub fn take_beyond_window(&self, model: &str) -> bool {
        self.beyond_window.write().recover_poisoned().remove(model)
    }
}

fn scale(estimate: usize, ratio: f64) -> usize {
    (estimate as f64 * ratio).ceil() as usize
}

#[cfg(test)]
mod tests;
