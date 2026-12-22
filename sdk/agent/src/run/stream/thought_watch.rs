//! The watch on a thought: three layers, each reading the raw thought.
//!
//! A thought is hidden from the person and thrown away when it is cut (the
//! run asks again, a level lower or with a note), so it is read more eagerly
//! than a reply, and with none of the reply's exemptions: nobody asks for a
//! refrain, a fixture or a tool call in a thought, and a loop inside a code
//! fence or after a mention of `<tool_call>` is a loop all the same.
//!
//! 1. **The exact loop** ([`RepeatWatch`], as for a reply): a block of lines
//!    coming round, back to back, with a precise place to cut. It keeps its
//!    reply exemptions, so it is off inside a tool call written as text (from
//!    its opener to its closing tag, or for 8 KB with none, then it reads the
//!    call as a fence), and is not fed once the model has begun a call.
//! 2. **The stale meter** ([`StaleMeter`], [`StalePolicy::THINKING`]): the
//!    thought has stopped saying anything new, on four bars. Its streak is a
//!    hundred words in a row, each closing a gram of four said four times
//!    already: the same lines again, whatever the line breaks, the blank lines
//!    and a counter do. Its tally reads the loops that say a little that is new
//!    each time (a name in each copy, a few phrasings taking turns): it is the
//!    words of the grams said three times already, less three for every other
//!    gram, those said once or twice included, and it cuts at three hundred.
//!    Its chorus reads the same by the line: a short block of fixed lines with
//!    a line or two that is new in each copy, where the new words are too few
//!    for the tally and the fixed lines never stand together for the streak.
//!    Its template bar reads the copy the chorus cannot, one fixed line and
//!    one line that is the same sentence with a new name, path or number in
//!    it: forty such pairs of one sentence, or a hundred and twenty of several
//!    together, less the lines between that are wholly new.
//! 3. **The wordless run**: [`MAX_WORDLESS_RUN`] bytes in a row with no letter
//!    or digit. It includes whitespace, and reads what the meter cannot,
//!    having no words: `....`, `***`, `✅✅`, `- - -`.
//!
//! The layers read every character, and the first to decide stops the
//! thought. Two of them deciding on one piece decide by where, not by which
//! was asked first: the layer whose deciding character is earlier wins, and
//! the exact loop wins a tie. So the verdict, its place and the rule that made
//! it are the same however the stream is cut into pieces.

use super::repetition::RepeatWatch;
use super::stale_meter::{StaleBar, StaleMeter, StalePolicy};
use super::watch_report::{RepeatRule, RuleHit, WatchView};

/// Bytes in a row with no letter or digit that are a loop, wherever they
/// stand. Code and tables keep a few dozen, a rule of `=` a few hundred at
/// most; two kilobytes of nothing is a model stuck (about 500 tokens, where
/// the length limit takes ten minutes).
const MAX_WORDLESS_RUN: usize = 2048;

/// Feeds on the thinking deltas of one stream, in order, and says when the
/// thought has become a loop.
pub(in crate::run) struct ThoughtWatch {
    exact: RepeatWatch,
    /// The exact loop is read until the model begins a call.
    exact_off: bool,
    stale: StaleMeter,
    /// Bytes read, and where the run with no letter or digit the thought now
    /// ends in began.
    seen_bytes: usize,
    wordless_from: Option<usize>,
    /// The layer that decided and what it saw.
    fired: Option<RuleHit>,
}

/// A layer that decided on the piece being fed: where the thought is cut, the
/// bytes of the piece it read to know, and what it saw.
struct Decision {
    keep: usize,
    read: usize,
    hit: Option<RuleHit>,
}

impl ThoughtWatch {
    pub(in crate::run) fn new() -> Self {
        Self {
            exact: RepeatWatch::default(),
            exact_off: false,
            stale: StaleMeter::new(StalePolicy::THINKING),
            seen_bytes: 0,
            wordless_from: None,
            fired: None,
        }
    }

    /// The model began a call: the exact loop is not read from here (a call's
    /// words are its arguments' to watch), and the other layers read on.
    pub(in crate::run) fn call_began(&mut self) {
        self.exact_off = true;
    }

    /// Take the next piece of the thought. `Some(keep)` once the thought is a
    /// loop: the first `keep` bytes of it are the thought without the loop.
    pub(in crate::run) fn feed(&mut self, delta: &str) -> Option<usize> {
        let start = self.seen_bytes;
        self.seen_bytes += delta.len();
        let mut decision = None;
        let mut read = delta.len();
        if !self.exact_off {
            if let Some(keep) = self.exact.feed(delta) {
                read = self.exact.bytes_read().saturating_sub(start);
                decision = Some(Decision {
                    keep,
                    read,
                    hit: self.exact.fired(),
                });
            }
        }
        let piece = delta.get(..read).unwrap_or(delta);
        if let Some(fire) = self.stale.feed(piece) {
            let stale_read = fire.detected.saturating_sub(start);
            if decision
                .as_ref()
                .is_none_or(|found| stale_read < found.read)
            {
                read = stale_read;
                decision = Some(Decision {
                    keep: fire.from,
                    read: stale_read,
                    hit: Some(RuleHit {
                        rule: match fire.bar {
                            StaleBar::Streak => RepeatRule::StaleStreak,
                            StaleBar::Tally => RepeatRule::StaleTally,
                            StaleBar::Chorus => RepeatRule::StaleChorus,
                            StaleBar::Template => RepeatRule::StaleTemplate,
                        },
                        period: fire.detected - fire.from,
                        copies: fire.words,
                    }),
                });
            }
        }
        let piece = delta.get(..read).unwrap_or(delta);
        if let Some(found) = self.wordless(start, piece) {
            if decision
                .as_ref()
                .is_none_or(|earlier| found.read < earlier.read)
            {
                decision = Some(found);
            }
        }
        let decision = decision?;
        self.fired = decision.hit;
        Some(decision.keep)
    }

    /// The first point in `piece` (which began at byte `start`) where the run
    /// with no letter or digit reaches [`MAX_WORDLESS_RUN`].
    fn wordless(&mut self, start: usize, piece: &str) -> Option<Decision> {
        for (offset, ch) in piece.char_indices() {
            if ch.is_alphanumeric() {
                self.wordless_from = None;
                continue;
            }
            let from = *self.wordless_from.get_or_insert(start + offset);
            let end = start + offset + ch.len_utf8();
            if end - from >= MAX_WORDLESS_RUN {
                return Some(Decision {
                    keep: from,
                    read: offset + ch.len_utf8(),
                    hit: Some(RuleHit {
                        rule: RepeatRule::Wordless,
                        period: end - from,
                        copies: 1,
                    }),
                });
            }
        }
        None
    }

    /// The layer that found the loop `feed` returned, and what it saw; `None`
    /// while the thought is not one.
    pub(in crate::run) fn fired(&self) -> Option<RuleHit> {
        self.fired
    }

    /// What the layers have seen, for the request's report: read only.
    pub(in crate::run) fn view(&self) -> WatchView {
        WatchView {
            stale: self.stale.peak(),
            ..self.exact.view()
        }
    }
}

#[cfg(test)]
mod tests;
