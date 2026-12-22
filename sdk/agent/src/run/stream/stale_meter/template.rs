//! What the template bar ([the meter](super)) keeps: the spaced words and the
//! skeletons the text has said, what it has read of the line so far, and the
//! score of each skeleton and of all of them together.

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

/// What is kept of one skeleton.
#[derive(Debug, Clone, Copy, Default)]
struct SkeletonCount {
    /// How many times it has been said.
    said: u8,
    /// Its score as it stood at its last rise.
    score: Score,
    /// [`TemplateBar::falls`] as it was then: what came since is taken off at
    /// the next rise, so a line that takes one off every skeleton costs the
    /// same however many there are.
    falls: usize,
}

/// The template bar's state.
#[derive(Debug, Default)]
pub(super) struct TemplateBar {
    /// How many times each spaced word has been said.
    pub(super) said_spaced_words: HashMap<u64, u8>,
    skeletons: HashMap<u64, SkeletonCount>,
    pub(super) spaced_word: SpacedWord,
    pub(super) skeleton: Skeleton,
    /// Whether a fixed line (said [`StalePolicy::chorus_said`] times already)
    /// was said since the last template line.
    fixed_since: bool,
    /// The lines never said that were no template lines, so far: each takes
    /// one off every skeleton's score and off `all`.
    falls: usize,
    /// The scores of all the skeletons as one.
    all: Score,
    /// The bar's score: what the line that ended raised it to, nothing when it
    /// raised none, and the highest it has been.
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

    /// The skeleton of the line that ended, counted as said once more: its
    /// hash, when the line has one and the text had said it
    /// [`StalePolicy::template_said`] times already. At [`MAX_SKELETONS`]
    /// different skeletons their counts and scores start again.
    pub(super) fn skeleton_said(&mut self, policy: &StalePolicy) -> Option<u64> {
        self.end_spaced_word(policy);
        let skeleton = std::mem::take(&mut self.skeleton);
        let has_one = skeleton.halves >= policy.template_words * WORD_HALVES
            && (1..=policy.template_holes).contains(&skeleton.holes);
        if !has_one {
            return None;
        }
        if self.skeletons.len() >= MAX_SKELETONS && !self.skeletons.contains_key(&skeleton.hash) {
            // `all` is kept, on purpose: what the sentences have counted
            // together is not lost when their table starts again.
            self.skeletons.clear();
        }
        let count = self.skeletons.entry(skeleton.hash).or_default();
        let said = count.said;
        count.said = said.saturating_add(1);
        (said >= policy.template_said).then_some(skeleton.hash)
    }

    /// Score the line that ended, which began at `at`, the text had `said`
    /// that many times before, and whose skeleton `template` it had said often
    /// enough.
    ///
    /// A template line after a fixed line adds one to its own skeleton's
    /// score, so sentences that take turns are each counted alone. The bar's
    /// score is then the greater of that and one part in
    /// [`StalePolicy::template_share`] of all the skeletons' as one, so turns
    /// of many sentences still reach it.
    pub(super) fn line_ended(
        &mut self,
        said: u8,
        template: Option<u64>,
        at: usize,
        policy: &StalePolicy,
    ) {
        self.score.amount = 0;
        if said >= policy.chorus_said {
            self.fixed_since = true;
        } else if let Some(skeleton) = template {
            // A template line with no fixed line before it is a row of a list.
            if !std::mem::take(&mut self.fixed_since) {
                return;
            }
            let Some(count) = self.skeletons.get_mut(&skeleton) else {
                return;
            };
            count.score.fall(self.falls - count.falls);
            count.falls = self.falls;
            count.score.rise(1, at);
            self.all.rise(1, at);
            let together = self.all.amount / policy.template_share;
            let (amount, from) = if count.score.amount >= together {
                (count.score.amount, count.score.from)
            } else {
                (together, self.all.from)
            };
            self.score.stands(amount, from, at);
        } else if said == 0 {
            self.falls += 1;
            self.all.fall(1);
        }
    }

    /// The highest score any skeleton has now, or the share of all of them
    /// when that is more.
    #[cfg(test)]
    pub(super) fn standing(&self, policy: &StalePolicy) -> usize {
        self.skeletons
            .values()
            .map(|count| count.score.amount.saturating_sub(self.falls - count.falls))
            .max()
            .unwrap_or(0)
            .max(self.all.amount / policy.template_share)
    }

    /// The count of all the skeletons as one, not yet divided by the share.
    #[cfg(test)]
    pub(super) fn all_together(&self) -> usize {
        self.all.amount
    }

    /// The skeletons kept.
    #[cfg(test)]
    pub(super) fn skeletons_kept(&self) -> usize {
        self.skeletons.len()
    }
}
