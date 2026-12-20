//! The stale meter: how much of a text is words it has already said.
//!
//! The exact rule of [`super::repetition::RepeatWatch`] needs copies that are
//! the same line for line. A model that loops while it thinks does not always
//! write them: it changes a counter, moves a line break, rewords a clause, or
//! takes turns between a few phrasings. What stays is that it says nothing
//! new. The meter reads exactly that, with no notion of a line:
//!
//! - the text is cut into **words**: a lowercase run of letters and `_`, or a
//!   run of digits; punctuation, markdown and whitespace are dropped. With
//!   [`StalePolicy::fold_digits`] a run of digits is one word, `0`, whatever
//!   the number (a counter that rises is the same word). A character of a
//!   script written without spaces (Han, kana, Hangul, Thai, Lao, Khmer,
//!   Myanmar) is a word of its own;
//! - each **gram**, [`StalePolicy::gram`] words in a row, is hashed, and is
//!   **stale** when the text has already said it [`StalePolicy::said_before`]
//!   times;
//! - the meter fires when at least [`StalePolicy::percent`] of the last
//!   [`StalePolicy::window`] grams are stale, and the text has passed
//!   [`StalePolicy::min_words`] words.
//!
//! A word is judged when the character that ends it arrives, so the verdict
//! (where it fires, from where the loop is) is the same whatever size the
//! pieces of the stream are. The cost is one hash and one count per word,
//! kept for the thought.
//!
//! The meter is a measure and a policy of its own: [`StalePolicy::THINKING`]
//! cuts a thought, [`StalePolicy::REPLY`] is read for the trace only and never
//! cuts, as the reply's cost of a false cut is the rest of the answer.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};

use super::watch_report::StalePeak;

/// What makes text stale, and when the meter fires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::run) struct StalePolicy {
    /// Words in a gram.
    pub(in crate::run) gram: usize,
    /// Grams of the text it has said at least this many times already are
    /// stale.
    pub(in crate::run) said_before: u8,
    /// The grams the verdict looks at, the latest ones.
    pub(in crate::run) window: usize,
    /// The share of the window, in percent, that is stale at which the meter
    /// fires.
    pub(in crate::run) percent: usize,
    /// The words the text has to have passed before the meter may fire.
    pub(in crate::run) min_words: usize,
    /// Every run of digits is one word, `0`.
    pub(in crate::run) fold_digits: bool,
    /// A window that holds a word the text had never said before is not
    /// judged: a list of distinct names under a shared prefix is made of
    /// stale grams and says something new at every line.
    pub(in crate::run) needs_nothing_new: bool,
}

impl StalePolicy {
    /// A thought: a loop with a counter in it is a loop, and the thought is
    /// cut and asked again, so the margin is a wide one.
    pub(in crate::run) const THINKING: Self = Self {
        gram: 4,
        said_before: 2,
        window: 100,
        percent: 80,
        min_words: 400,
        fold_digits: true,
        needs_nothing_new: true,
    };

    /// A reply, which is only recorded: numbers count as they are (a rota, an
    /// answer key and a list of numbered items are the same words with other
    /// numbers, and say something each time).
    pub(in crate::run) const REPLY: Self = Self {
        gram: 4,
        said_before: 2,
        window: 300,
        percent: 90,
        min_words: 0,
        fold_digits: false,
        needs_nothing_new: false,
    };
}

/// The meter fired: the text is going round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::run) struct StaleFire {
    /// Where the stale stretch began: the byte the first stale gram of the
    /// window ends its words at.
    pub(in crate::run) from: usize,
    /// The byte after the character that made the verdict.
    pub(in crate::run) detected: usize,
    /// How many of the window's grams were stale.
    pub(in crate::run) stale_grams: usize,
}

/// What a character is, to the word it is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Letter,
    Digit,
    /// A character of a script written without spaces: a word by itself.
    Wide,
    Other,
}

impl Class {
    fn of(ch: char) -> Self {
        if is_wide(ch) {
            Self::Wide
        } else if ch.is_alphabetic() || ch == '_' {
            Self::Letter
        } else if ch.is_ascii_digit() {
            Self::Digit
        } else {
            Self::Other
        }
    }
}

/// Whether `ch` is a letter of a script whose words are not set apart by
/// spaces: Han, kana, Hangul, Thai, Lao, Khmer or Myanmar.
fn is_wide(ch: char) -> bool {
    let code = u32::from(ch);
    let in_script = matches!(
        code,
        0x0E00..=0x0EFF   // Thai, Lao
        | 0x1000..=0x109F // Myanmar
        | 0x1100..=0x11FF // Hangul Jamo
        | 0x1780..=0x17FF // Khmer
        | 0x2E80..=0x9FFF // radicals, kana, Han
        | 0xA960..=0xA97F // Hangul Jamo Extended-A
        | 0xAA60..=0xAA7F // Myanmar Extended-A
        | 0xAC00..=0xD7FF // Hangul syllables
        | 0xF900..=0xFAFF // Han compatibility
        | 0xFF66..=0xFFDC // half-width kana and Hangul
        | 0x20000..=0x3FFFF // Han extensions
    );
    in_script && ch.is_alphabetic()
}

/// One gram of the window.
#[derive(Debug, Clone, Copy)]
struct Gram {
    stale: bool,
    fresh: bool,
    at: usize,
}

/// Reads a text as it streams and says when it is going round
/// ([module](self)).
pub(in crate::run) struct StaleMeter {
    policy: StalePolicy,
    /// The word being read, and its class and where it began.
    word: String,
    class: Class,
    word_at: usize,
    /// Bytes read so far.
    seen_bytes: usize,
    /// Words ended so far.
    words: usize,
    /// Hashes of the last `gram` words, and whether each is a number.
    recent: VecDeque<(u64, bool)>,
    /// How many times each gram has been said.
    said: HashMap<u64, u8>,
    /// The words the text has said, by hash.
    known: HashSet<u64>,
    /// The last `window` grams: whether each is stale, whether its last word
    /// was new to the text, and the byte that word began at.
    window: VecDeque<Gram>,
    stale: usize,
    fresh: usize,
    peak: Option<StalePeak>,
}

impl StaleMeter {
    pub(in crate::run) fn new(policy: StalePolicy) -> Self {
        Self {
            policy,
            word: String::new(),
            class: Class::Other,
            word_at: 0,
            seen_bytes: 0,
            words: 0,
            recent: VecDeque::new(),
            said: HashMap::new(),
            known: HashSet::new(),
            window: VecDeque::new(),
            stale: 0,
            fresh: 0,
            peak: None,
        }
    }

    /// Read the next piece of the text, all of it. `Some` when the text became
    /// going round in it: the first time it did.
    pub(in crate::run) fn feed(&mut self, delta: &str) -> Option<StaleFire> {
        let mut fire = None;
        for ch in delta.chars() {
            let at = self.seen_bytes;
            self.seen_bytes += ch.len_utf8();
            let class = Class::of(ch);
            if class != self.class || class == Class::Wide {
                if let Some(found) = self.end_word(self.seen_bytes) {
                    fire = fire.or(Some(found));
                }
                self.class = class;
                self.word_at = at;
            }
            match class {
                Class::Letter => self.word.extend(ch.to_lowercase()),
                Class::Digit if self.policy.fold_digits => {
                    if self.word.is_empty() {
                        self.word.push('0');
                    }
                }
                Class::Digit => self.word.push(ch),
                Class::Wide => self.word.push(ch),
                Class::Other => {}
            }
        }
        fire
    }

    /// The text goes on at byte `at` of the stream, the bytes between not
    /// read (a reply's lines that are not prose). The word being read ends.
    pub(in crate::run) fn skip_to(&mut self, at: usize) {
        self.end_word(self.seen_bytes);
        self.class = Class::Other;
        self.seen_bytes = at;
    }

    /// Words ended so far.
    #[cfg(test)]
    pub(in crate::run) fn words(&self) -> usize {
        self.words
    }

    /// The highest share of stale grams seen in a full window, and where.
    pub(in crate::run) fn peak(&self) -> Option<StalePeak> {
        self.peak
    }

    /// Forget the peak (the text read so far is not the stream's own).
    pub(in crate::run) fn forget_peak(&mut self) {
        self.peak = None;
    }

    /// The word being read ended, and `detected` bytes of the text were read to
    /// know it: judge the gram it completes.
    fn end_word(&mut self, detected: usize) -> Option<StaleFire> {
        if self.word.is_empty() {
            return None;
        }
        let mut hasher = DefaultHasher::new();
        self.word.hash(&mut hasher);
        self.word.clear();
        self.words += 1;
        let word = hasher.finish();
        let fresh = self.known.insert(word);
        let number = self.class == Class::Digit;
        self.recent.push_back((word, number));
        if self.recent.len() > self.policy.gram {
            self.recent.pop_front();
        }
        if self.recent.len() < self.policy.gram {
            return None;
        }
        let mut hasher = DefaultHasher::new();
        self.recent.hash(&mut hasher);
        let count = self.said.entry(hasher.finish()).or_insert(0);
        // Numbers alone say nothing and everything: a table of them is the
        // same gram said again and again, a thought of them says nothing.
        let numbers = self.recent.iter().all(|(_, number)| *number);
        let stale = *count >= self.policy.said_before && !numbers;
        *count = count.saturating_add(1);
        self.window.push_back(Gram {
            stale,
            fresh,
            at: self.word_at,
        });
        self.stale += usize::from(stale);
        self.fresh += usize::from(fresh);
        if self.window.len() > self.policy.window {
            if let Some(was) = self.window.pop_front() {
                self.stale -= usize::from(was.stale);
                self.fresh -= usize::from(was.fresh);
            }
        }
        if self.window.len() < self.policy.window {
            return None;
        }
        if self.policy.needs_nothing_new && self.fresh > 0 {
            return None;
        }
        let percent = self.stale * 100 / self.policy.window;
        if self.peak.is_none_or(|peak| percent > peak.percent) {
            self.peak = Some(StalePeak {
                percent,
                at: self.word_at,
            });
        }
        if percent < self.policy.percent || self.words < self.policy.min_words {
            return None;
        }
        let first = self.window.iter().find(|gram| gram.stale)?;
        Some(StaleFire {
            from: first.at,
            detected,
            stale_grams: self.stale,
        })
    }
}

#[cfg(test)]
mod tests;
