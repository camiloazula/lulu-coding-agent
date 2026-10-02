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

use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};

use crate::SessionState;

/// Per-model correction of the estimate, from the last plausible report.
#[derive(Debug, Default)]
pub struct RequestCount {
    ratios: RwLock<HashMap<String, f64>>,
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
        self.ratios
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(model)
            .copied()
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
            .unwrap_or_else(PoisonError::into_inner)
            .insert(model.to_string(), ratio.min(Self::RATIO_CEILING));
        Observed::Counted { tokens: reported }
    }
}

fn scale(estimate: usize, ratio: f64) -> usize {
    (estimate as f64 * ratio).ceil() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_estimate_stands_until_a_size_is_reported() {
        let count = RequestCount::default();
        assert_eq!(count.count("m", 1_000), 1_000);
        assert_eq!(count.observe("m", 1_000, 0), Observed::Unreported);
        assert_eq!(count.count("m", 1_000), 1_000);
    }

    /// After one response the request just sent counts as reported, and a
    /// grown one as reported plus its growth, scaled the same way.
    #[test]
    fn a_reported_size_corrects_every_later_estimate() {
        let count = RequestCount::default();
        assert_eq!(
            count.observe("m", 1_000, 1_300),
            Observed::Counted { tokens: 1_300 }
        );
        assert_eq!(count.count("m", 1_000), 1_300);
        assert_eq!(count.count("m", 1_200), 1_560);
        // Per model: another model's estimate is untouched.
        assert_eq!(count.count("other", 1_000), 1_000);
    }

    /// An honest count of dense text (Rust code, ~0.6 of the estimate), or a
    /// request that grew mostly in reasoning the template drops, is a
    /// correction, not a cut.
    #[test]
    fn an_honest_low_count_is_a_correction() {
        let count = RequestCount::default();
        count.observe("m", 8_000, 7_800);
        assert_eq!(
            count.observe("m", 10_000, 9_800),
            Observed::Counted { tokens: 9_800 }
        );
        assert_eq!(
            count.observe("m", 2_000, 1_200),
            Observed::Counted { tokens: 1_200 }
        );
        assert_eq!(count.ratio("m"), Some(0.6));
    }

    #[test]
    fn a_report_far_above_the_estimate_is_clamped() {
        let count = RequestCount::default();
        count.observe("m", 1_000, 100_000);
        assert_eq!(count.count("m", 1_000), 4_000);
    }

    /// A report under half of what was sent is a cut, even the first one: no
    /// honest tokenizer runs that far below the estimate. It is never learned,
    /// so the budget does not shrink to hide it.
    #[test]
    fn a_report_under_half_of_what_was_sent_is_a_cut() {
        let count = RequestCount::default();
        assert_eq!(
            count.observe("m", 10_000, 4_096),
            Observed::Cut {
                expected: 10_000,
                reported: 4_096
            }
        );
        assert_eq!(count.ratio("m"), None, "a cut teaches nothing");
        // With a ratio known, `expected` is the corrected count.
        count.observe("m", 1_000, 1_000);
        assert_eq!(
            count.observe("m", 2_000, 900),
            Observed::Cut {
                expected: 2_000,
                reported: 900
            }
        );
        assert_eq!(count.ratio("m"), Some(1.0));
    }

    /// A fixed cut reached by small steps is learned as a falling ratio until
    /// it crosses the floor, where it is named: the budget never drops below
    /// half strength on the way.
    #[test]
    fn a_creeping_cut_is_named_at_the_floor() {
        let count = RequestCount::default();
        let mut sent = 5_000;
        let mut named = None;
        for _ in 0..20 {
            if let Observed::Cut { .. } = count.observe("m", sent, 4_096) {
                named = Some(sent);
                break;
            }
            assert!(count.ratio("m").is_some_and(|ratio| ratio >= 0.5));
            sent += sent / 10;
        }
        assert!(named.is_some_and(|sent| sent > 8_192), "{named:?}");
    }

    #[test]
    fn a_session_keeps_one_counter() {
        let state = SessionState::default();
        RequestCount::for_session(&state).observe("m", 1_000, 2_000);
        assert_eq!(RequestCount::for_session(&state).ratio("m"), Some(2.0));
    }
}
