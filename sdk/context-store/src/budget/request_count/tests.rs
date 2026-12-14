//! A request's real size: the estimate, reported sizes that correct it, cuts, the counter.

use super::*;

#[test]
fn a_prompt_beyond_the_window_is_noted_once_per_model() {
    let count = RequestCount::default();
    assert!(!count.take_beyond_window("m"));
    count.note_beyond_window("m");
    assert!(!count.take_beyond_window("other"));
    assert!(count.take_beyond_window("m"));
    assert!(!count.take_beyond_window("m"), "taken, until noted again");
}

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

/// An exact count replaces the correction outright, even one far below
/// the estimate that a reported size would have called a cut.
#[test]
fn an_exact_count_rebases_the_correction() {
    let count = RequestCount::default();
    count.observe("m", 1_000, 1_200);
    count.rebase("m", 1_000, 400);
    assert_eq!(count.ratio("m"), Some(0.4));
    assert_eq!(count.count("m", 2_000), 800);
    count.rebase("m", 0, 400);
    count.rebase("m", 1_000, 0);
    assert_eq!(count.ratio("m"), Some(0.4), "nothing to learn from a zero");
    count.rebase("m", 100, 10_000);
    assert_eq!(count.ratio("m"), Some(4.0), "capped");
}

/// Two failed counts in a row stop the asking for that model; a response
/// that reports its size, or a count that answers, starts it again.
#[test]
fn failed_counts_stop_the_asking() {
    let count = RequestCount::default();
    assert!(count.exact_counts_available("m"));
    count.exact_count_failed("m");
    assert!(count.exact_counts_available("m"));
    count.exact_count_failed("m");
    assert!(!count.exact_counts_available("m"));
    assert!(count.exact_counts_available("other"));
    count.observe("m", 1_000, 900);
    assert!(count.exact_counts_available("m"), "the server is awake");
    count.exact_count_failed("m");
    count.exact_count_failed("m");
    count.rebase("m", 1_000, 900);
    assert!(count.exact_counts_available("m"));
}
