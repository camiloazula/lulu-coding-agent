//! Tests of the thought watch, one file per topic, and what they share: the
//! way a thought is fed in pieces, and the shapes of a loop.

use super::*;
use crate::run::stream::stale_meter::{StaleMeter, StalePolicy};
use crate::run::stream::watch_report::StalePeak;

mod bar;
mod catches;
mod corpus;
mod layers;
mod limits;
mod replay;
mod shapes;
mod spares;

/// The pieces a thought is fed in, in characters, and the whole of it.
pub(super) const PIECES: [usize; 5] = [1, 3, 7, 61, 64];

/// Where and how the watch cut a thought.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Cut {
    /// The bytes of the thought kept.
    pub(super) keep: usize,
    /// The layer that decided.
    pub(super) rule: RepeatRule,
}

/// `text` cut into pieces of `step` characters.
pub(super) fn pieces(text: &str, step: usize) -> Vec<&str> {
    let mut found = Vec::new();
    let mut from = 0;
    let mut chars = 0;
    for (at, _) in text.char_indices() {
        if chars == step {
            found.push(&text[from..at]);
            from = at;
            chars = 0;
        }
        chars += 1;
    }
    found.push(&text[from..]);
    found
}

/// `text` fed in pieces of `step` characters to a watch: the cut, and the
/// bytes fed when it came (the end of the piece it came in).
pub(super) fn cut_in_pieces(text: &str, step: usize) -> Option<(Cut, usize)> {
    let mut watch = ThoughtWatch::new();
    let mut fed = 0;
    for piece in pieces(text, step) {
        fed += piece.len();
        if let Some(keep) = watch.feed(piece) {
            let rule = watch.fired().expect("a layer decided").rule;
            return Some((Cut { keep, rule }, fed));
        }
    }
    None
}

/// The cut of `text` when it comes whole, and the same cut in every piece
/// size: `None` when no piece size finds a loop. The bytes fed when the
/// pieces of one character came are returned too.
pub(super) fn cut_of(text: &str) -> Option<(Cut, usize)> {
    let whole = cut_in_pieces(text, text.len().max(1));
    let by_char = cut_in_pieces(text, 1);
    assert_eq!(
        whole.map(|(cut, _)| cut),
        by_char.map(|(cut, _)| cut),
        "whole and in pieces of 1"
    );
    for step in PIECES {
        let cut = cut_in_pieces(text, step);
        assert_eq!(
            cut.map(|(cut, _)| cut),
            by_char.map(|(cut, _)| cut),
            "pieces of {step}"
        );
        if let (Some((_, fed)), Some((_, exact))) = (cut, by_char) {
            assert!(fed >= exact && fed < exact + step * 4, "pieces of {step}");
        }
    }
    by_char
}

/// What the meter counted on its two bars in a thought, read to its end
/// whatever the watch decides.
pub(super) fn peak_of(text: &str) -> StalePeak {
    peak_under(StalePolicy::THINKING, text)
}

/// What `policy`'s meter counted on its two bars in `text`.
pub(super) fn peak_under(policy: StalePolicy, text: &str) -> StalePeak {
    let mut meter = StaleMeter::new(policy);
    for piece in pieces(text, 61) {
        let _ = meter.feed(piece);
    }
    meter.peak().unwrap_or(StalePeak {
        run: 0,
        run_at: 0,
        tally: 0,
        tally_at: 0,
    })
}
