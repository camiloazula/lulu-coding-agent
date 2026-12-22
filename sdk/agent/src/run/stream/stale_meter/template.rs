//! What the template bar ([the meter](super)) keeps: the spaced words and the
//! skeletons the text has said, what it has read of the line so far, and the
//! score.

use std::collections::HashMap;

use super::{
    mixed, Class, Score, StaleMeter, StalePolicy, MAX_SKELETONS, MAX_SPACED_WORDS, WIDE_HALVES,
    WORD_HALVES,
};

/// What a hole adds to a skeleton's hash. A spaced word's key is mixed from 1
/// or 2, so no word adds this, and it is not 0, which would leave the hash of
/// a line that begins with a hole as it was.
const HOLE: u64 = mixed(3, 0);

/// The spaced word being read: the characters up to the next whitespace,
/// lowercase, without the marks before its first letter or digit and after
/// its last.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct SpacedWord {
    /// The hash of its characters so far, and of those up to its last letter
    /// or digit: the second is the spaced word's.
    running: u64,
    hash: u64,
    /// Whether it holds a letter or a digit yet, and a letter.
    pub(super) begun: bool,
    letter: bool,
}

/// The skeleton of the line being read: the spaced words that are not holes,
/// in their order, with each run of holes blank.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Skeleton {
    pub(super) hash: u64,
    /// The words that are not holes, in halves of a word.
    pub(super) halves: usize,
    pub(super) holes: usize,
    /// Whether the last spaced word was a hole.
    in_hole: bool,
}

/// The template bar's state.
#[derive(Debug, Default)]
pub(super) struct TemplateBar {
    /// How many times each spaced word has been said.
    pub(super) said_spaced_words: HashMap<u64, u8>,
    /// How many times each skeleton has been said.
    pub(super) said_skeletons: HashMap<u64, u8>,
    pub(super) spaced_word: SpacedWord,
    pub(super) skeleton: Skeleton,
    /// Of the fixed lines (said [`StalePolicy::chorus_said`] times already)
    /// since the last template line, the most times one had been said, in the
    /// line counts; 0 when there was none.
    fixed_since: u8,
    /// `fixed_since` as it was at the last rise. A rise needs a fixed line said
    /// more often than this, so a row of several fixed lines and template
    /// lines, each said once a row, adds one and not one for each pair.
    high: u8,
    pub(super) score: Score,
}

impl TemplateBar {
    /// The next character of the text, for the spaced word being read:
    /// whitespace ends it, a character of a script written without spaces is
    /// one by itself, and a mark is in it only between two of its letters or
    /// digits.
    pub(super) fn read(&mut self, ch: char, class: Class, policy: &StalePolicy) {
        if class == Class::Wide {
            self.end_spaced_word(policy);
            let key = mixed(1, u64::from(u32::from(ch)));
            self.skeleton_word(key, WIDE_HALVES, false, policy);
        } else if ch.is_whitespace() {
            self.end_spaced_word(policy);
        } else if class == Class::Other {
            if self.spaced_word.begun {
                self.spaced_word.running =
                    mixed(self.spaced_word.running, u64::from(u32::from(ch)));
            }
        } else {
            for lower in ch.to_lowercase() {
                self.spaced_word.running =
                    mixed(self.spaced_word.running, u64::from(u32::from(lower)));
            }
            self.spaced_word.hash = self.spaced_word.running;
            self.spaced_word.begun = true;
            self.spaced_word.letter |= class == Class::Letter;
        }
    }

    /// The line begins again: what was read of it is dropped.
    pub(super) fn begin_line(&mut self) {
        self.spaced_word = SpacedWord::default();
        self.skeleton = Skeleton::default();
    }

    /// The spaced word being read ended: it is the next of its line's
    /// skeleton.
    fn end_spaced_word(&mut self, policy: &StalePolicy) {
        let ended = std::mem::take(&mut self.spaced_word);
        if ended.begun {
            let key = mixed(2, ended.hash);
            self.skeleton_word(key, WORD_HALVES, !ended.letter, policy);
        }
    }

    /// Count the spaced word `key` as said once more, and put it in the
    /// skeleton of its line: as a hole when it is a number or was said fewer
    /// than [`StalePolicy::template_rare`] times, as itself otherwise.
    fn skeleton_word(&mut self, key: u64, halves: usize, number: bool, policy: &StalePolicy) {
        let said = StaleMeter::count(&mut self.said_spaced_words, MAX_SPACED_WORDS, key);
        let skeleton = &mut self.skeleton;
        if number || said < policy.template_rare {
            if !skeleton.in_hole {
                skeleton.holes += 1;
                skeleton.hash = mixed(skeleton.hash, HOLE);
            }
            skeleton.in_hole = true;
        } else {
            skeleton.hash = mixed(skeleton.hash, key);
            skeleton.halves += halves;
            skeleton.in_hole = false;
        }
    }

    /// The skeleton of the line that ended, counted as said once more:
    /// whether the line has one, and the text had said it
    /// [`StalePolicy::template_said`] times already.
    pub(super) fn skeleton_said(&mut self, policy: &StalePolicy) -> bool {
        self.end_spaced_word(policy);
        let skeleton = std::mem::take(&mut self.skeleton);
        let has_one = skeleton.halves >= policy.template_words * WORD_HALVES
            && (1..=policy.template_holes).contains(&skeleton.holes);
        has_one
            && StaleMeter::count(&mut self.said_skeletons, MAX_SKELETONS, skeleton.hash)
                >= policy.template_said
    }

    /// Score the line that ended, which began at `at`, the text had `said`
    /// that many times before, and whose skeleton it had said often enough
    /// when `skeleton_said`.
    pub(super) fn line_ended(
        &mut self,
        said: u8,
        skeleton_said: bool,
        at: usize,
        policy: &StalePolicy,
    ) {
        if said >= policy.chorus_said {
            self.fixed_since = self.fixed_since.max(said);
        } else if skeleton_said {
            // The pair came round when a fixed line stood since the last
            // template line, said more often than at any rise before; a
            // template line with none is a row of a list. A count stops at
            // u8::MAX, where no line can be said more often.
            let since = std::mem::take(&mut self.fixed_since);
            if since > self.high || since == u8::MAX {
                self.high = since;
                self.score.rise(1, at);
            }
        } else if said == 0 {
            self.score.fall(1);
        }
    }

    /// The line counts started again, so what was held of them goes too: kept,
    /// `high` would stand above every new count and nothing would add.
    pub(super) fn line_counts_started_again(&mut self) {
        self.fixed_since = 0;
        self.high = 0;
    }
}
