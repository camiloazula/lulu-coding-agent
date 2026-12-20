//! The stale meter: whether a text has stopped saying anything new.
//!
//! The exact rule of [`super::repetition::RepeatWatch`] needs copies that are
//! the same line for line. A model that loops while it thinks does not always
//! write them: it changes a counter, moves a line break, rewords a clause,
//! takes turns between a few phrasings, or names one more thing in each copy.
//! What stays is that it says what it has said. The meter reads exactly that,
//! with no notion of a line:
//!
//! - the text is cut into **words**: a lowercase run of letters and `_`, or a
//!   run of digits, of at most [`MAX_WORD_CHARS`] characters (a longer run is
//!   the next word, so a flood with no break in it is words too); punctuation,
//!   markdown and whitespace are dropped. A character of a script written
//!   without spaces (Han, kana, Hangul, Thai, Lao, Khmer, Myanmar) is a word
//!   of its own, and counts as half a word wherever words are counted;
//! - a number is the word it is, so a trace, a table of cases and a log say
//!   something in every row. With [`Numbers::CountsFolded`] a number one above
//!   one of the last [`COUNT_MEMORY`] numbers said is a **count**, one word
//!   whatever its value: `Attempt 7` after `Attempt 6` says nothing new;
//! - each **gram**, [`StalePolicy::gram`] words in a row, is hashed and
//!   counted.
//!
//! Two bars read the grams, and either stops a thought:
//!
//! - **the run**: [`StalePolicy::run_words`] words in a row, each closing a
//!   gram the text had said [`StalePolicy::run_said`] times already. Nothing
//!   new may stand in it, so it is the same lines again, whatever the line
//!   breaks, the blank lines and the counter do. A walk over files with one
//!   sentence for each never makes it: the name in each row is a gram not
//!   said before;
//! - **the tally**: a gram said [`StalePolicy::tally_said`] times already adds
//!   a word, any other takes [`StalePolicy::tally_cost`] away, never under
//!   nothing, and the bar is [`StalePolicy::tally_words`]. It reads the loops
//!   that keep saying a little that is new (a name in each copy, phrasings
//!   taking turns), and needs them to go on: a walk, a table or a quote ends
//!   before the bar, and where more than one gram in four is new the tally
//!   does not rise at all.
//!
//! A word is judged when the character that ends it arrives, so the verdict
//! (where it fires, from where the loop is) is the same whatever size the
//! pieces of the stream are. The cost is two hashes and one count per word,
//! and no more than [`MAX_GRAMS`] counts are kept at once.
//!
//! [`StalePolicy::THINKING`] cuts a thought. [`StalePolicy::REPLY`] is read
//! for the trace only and never cuts, as the reply's cost of a false cut is
//! the rest of the answer.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};

use super::watch_report::StalePeak;

/// The characters a word holds at most. An identifier is rarely longer, and
/// a flood of one letter, of `haha` or of base64 with no break in it becomes
/// the same words again and again.
pub(in crate::run) const MAX_WORD_CHARS: usize = 16;

/// The numbers a count is looked for in: the latest ones said. A copy of a
/// loop with a counter in it seldom holds more numbers than this between two
/// values of the counter.
pub(in crate::run) const COUNT_MEMORY: usize = 6;

/// The different grams whose counts are kept at once. A thought of 40,000
/// tokens holds about 30,000; at this many the counts start again, so the
/// meter's memory is bounded whatever the stream does, and a loop that
/// begins later is counted from its own start.
pub(in crate::run) const MAX_GRAMS: usize = 1 << 16;

/// What a word counts for where words are counted, in halves of a word; a
/// character of a script written without spaces counts [`WIDE_HALVES`].
const WORD_HALVES: usize = 2;
const WIDE_HALVES: usize = 1;

/// How a run of digits is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::run) enum Numbers {
    /// A number is the word it is.
    AsWritten,
    /// A number one above one of the last [`COUNT_MEMORY`] numbers said is a
    /// count, one word whatever its value; any other is the word it is.
    CountsFolded,
}

/// What makes text stale, and when the meter fires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::run) struct StalePolicy {
    /// Words in a gram.
    pub(in crate::run) gram: usize,
    /// How a number is read.
    pub(in crate::run) numbers: Numbers,
    /// The run is of grams the text had said at least this many times.
    pub(in crate::run) run_said: u8,
    /// The words in a row that make the run.
    pub(in crate::run) run_words: usize,
    /// The tally rises with a gram the text had said at least this many
    /// times.
    pub(in crate::run) tally_said: u8,
    /// The words any other gram takes off the tally.
    pub(in crate::run) tally_cost: usize,
    /// The words at which the tally fires.
    pub(in crate::run) tally_words: usize,
}

impl StalePolicy {
    /// A thought: a loop with a counter in it is a loop, and the thought is
    /// cut and asked again.
    pub(in crate::run) const THINKING: Self = Self {
        gram: 4,
        numbers: Numbers::CountsFolded,
        run_said: 4,
        run_words: 100,
        tally_said: 3,
        tally_cost: 3,
        tally_words: 300,
    };

    /// A reply, which is only recorded, against the same bars: numbers count
    /// as they are (a rota, an answer key and a list of numbered items are the
    /// same words with other numbers, and say something each time).
    pub(in crate::run) const REPLY: Self = Self {
        numbers: Numbers::AsWritten,
        ..Self::THINKING
    };
}

/// The bar of the meter that was reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::run) enum StaleBar {
    Run,
    Tally,
}

/// The meter fired: the text is going round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::run) struct StaleFire {
    /// The bar that was reached.
    pub(in crate::run) bar: StaleBar,
    /// Where the stale stretch began: the byte at which the first word of
    /// the run began, or the word with which the tally last rose from
    /// nothing.
    pub(in crate::run) from: usize,
    /// The byte after the character that made the verdict.
    pub(in crate::run) detected: usize,
    /// The words the bar counted.
    pub(in crate::run) words: usize,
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

/// The hash of `value`.
fn hash_of<T: Hash + ?Sized>(value: &T) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// A bar's score, in halves of a word, where the stretch it counts began,
/// and the highest it has been.
#[derive(Debug, Clone, Copy, Default)]
struct Score {
    halves: usize,
    from: usize,
    peak: usize,
    peak_at: usize,
}

impl Score {
    /// A gram that counts for the bar, its last word begun at `at`.
    fn rise(&mut self, halves: usize, at: usize) {
        if self.halves == 0 {
            self.from = at;
        }
        self.halves += halves;
        if self.halves > self.peak {
            self.peak = self.halves;
            self.peak_at = at;
        }
    }

    /// A gram that counts against it.
    fn fall(&mut self, halves: usize) {
        self.halves = self.halves.saturating_sub(halves);
    }
}

/// Reads a text as it streams and says when it is going round
/// ([module](self)).
pub(in crate::run) struct StaleMeter {
    policy: StalePolicy,
    /// The word being read, its class and where it began.
    word: String,
    word_chars: usize,
    class: Class,
    word_at: usize,
    /// Bytes read so far.
    seen_bytes: usize,
    /// Words ended so far.
    words: usize,
    /// The hashes of the last `gram` words.
    recent: VecDeque<u64>,
    /// The last [`COUNT_MEMORY`] numbers said, the oldest first.
    numbers: VecDeque<u64>,
    /// How many times each gram has been said.
    said: HashMap<u64, u8>,
    run: Score,
    tally: Score,
}

impl StaleMeter {
    pub(in crate::run) fn new(policy: StalePolicy) -> Self {
        Self {
            policy,
            word: String::new(),
            word_chars: 0,
            class: Class::Other,
            word_at: 0,
            seen_bytes: 0,
            words: 0,
            recent: VecDeque::new(),
            numbers: VecDeque::new(),
            said: HashMap::new(),
            run: Score::default(),
            tally: Score::default(),
        }
    }

    /// Read the next piece of the text, all of it. `Some` when a bar was
    /// reached in it: the first time one was.
    pub(in crate::run) fn feed(&mut self, delta: &str) -> Option<StaleFire> {
        let mut fire = None;
        for ch in delta.chars() {
            let at = self.seen_bytes;
            self.seen_bytes += ch.len_utf8();
            let class = Class::of(ch);
            if class != self.class || class == Class::Wide || self.word_chars >= MAX_WORD_CHARS {
                if let Some(found) = self.end_word(self.seen_bytes) {
                    fire = fire.or(Some(found));
                }
                self.class = class;
                self.word_at = at;
            }
            match class {
                Class::Letter => self.word.extend(ch.to_lowercase()),
                Class::Digit | Class::Wide => self.word.push(ch),
                Class::Other => continue,
            }
            self.word_chars += 1;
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

    /// The longest run and the highest tally seen, in words, and where;
    /// `None` while neither bar has counted a word.
    pub(in crate::run) fn peak(&self) -> Option<StalePeak> {
        (self.run.peak > 0 || self.tally.peak > 0).then_some(StalePeak {
            run: self.run.peak / WORD_HALVES,
            run_at: self.run.peak_at,
            tally: self.tally.peak / WORD_HALVES,
            tally_at: self.tally.peak_at,
        })
    }

    /// Forget the peaks (the text read so far is not the stream's own).
    pub(in crate::run) fn forget_peak(&mut self) {
        self.run.peak = 0;
        self.tally.peak = 0;
    }

    /// The word being read ended, and `detected` bytes of the text were read
    /// to know it: judge the gram it completes.
    fn end_word(&mut self, detected: usize) -> Option<StaleFire> {
        if self.word.is_empty() {
            return None;
        }
        let word = self.word_hash();
        self.word.clear();
        self.word_chars = 0;
        self.words += 1;
        self.recent.push_back(word);
        if self.recent.len() > self.policy.gram {
            self.recent.pop_front();
        }
        if self.recent.len() < self.policy.gram {
            return None;
        }
        let said = self.count_gram(hash_of(&self.recent));
        let halves = if self.class == Class::Wide {
            WIDE_HALVES
        } else {
            WORD_HALVES
        };
        if said >= self.policy.run_said {
            self.run.rise(halves, self.word_at);
        } else {
            self.run.halves = 0;
        }
        if said >= self.policy.tally_said {
            self.tally.rise(halves, self.word_at);
        } else {
            self.tally.fall(halves * self.policy.tally_cost);
        }
        let reached = |score: &Score, words: usize| score.halves >= words * WORD_HALVES;
        let (bar, score) = if reached(&self.run, self.policy.run_words) {
            (StaleBar::Run, self.run)
        } else if reached(&self.tally, self.policy.tally_words) {
            (StaleBar::Tally, self.tally)
        } else {
            return None;
        };
        Some(StaleFire {
            bar,
            from: score.from,
            detected,
            words: score.halves / WORD_HALVES,
        })
    }

    /// The hash of the word being read: its letters, or for a number that
    /// counts up where counts are folded, one hash whatever the number.
    fn word_hash(&mut self) -> u64 {
        if self.class != Class::Digit || self.policy.numbers == Numbers::AsWritten {
            return hash_of(self.word.as_str());
        }
        // (A word is at most sixteen digits, so it is a `u64`.)
        let Ok(value) = self.word.parse::<u64>() else {
            return hash_of(self.word.as_str());
        };
        let counts = value
            .checked_sub(1)
            .is_some_and(|below| self.numbers.contains(&below));
        self.numbers.push_back(value);
        if self.numbers.len() > COUNT_MEMORY {
            self.numbers.pop_front();
        }
        if counts {
            // No word is punctuation, so no word hashes as this does.
            hash_of("#")
        } else {
            hash_of(self.word.as_str())
        }
    }

    /// Count `gram` as said once more: how many times it had been said.
    fn count_gram(&mut self, gram: u64) -> u8 {
        if let Some(count) = self.said.get_mut(&gram) {
            let before = *count;
            *count = count.saturating_add(1);
            return before;
        }
        // Full: the counts start again, so the meter's memory is bounded and
        // a loop that begins this late is still counted, from its own start.
        if self.said.len() >= MAX_GRAMS {
            self.said.clear();
        }
        self.said.insert(gram, 1);
        0
    }
}

#[cfg(test)]
mod tests;
