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
//! Four bars read the text, and any of them stops a thought:
//!
//! - **the streak**: [`StalePolicy::streak_words`] words in a row, each closing
//!   a gram the text had said [`StalePolicy::streak_said`] times already.
//!   Nothing new may stand in it, so it is the same lines again, whatever the
//!   line breaks, the blank lines and the counter do. A walk over files with
//!   one sentence for each never makes it: the name in each row is a gram not
//!   said before;
//! - **the tally**: a gram said [`StalePolicy::tally_said`] times already adds
//!   a word, any other takes [`StalePolicy::tally_cost`] away, never under
//!   nothing, and the bar is [`StalePolicy::tally_words`]. It reads the loops
//!   that keep saying a little that is new (a name in each copy, phrasings
//!   taking turns), and needs them to go on: a walk, a table or a quote ends
//!   before the bar, and where one gram in four or more is not yet said three
//!   times the tally does not rise at all;
//! - **the chorus**: the same, a line at a time. A complete line with a word
//!   in it (its words as the grams read them, numbers as written) is hashed
//!   and counted. A line of [`StalePolicy::chorus_words`] words or more that
//!   the text had said [`StalePolicy::chorus_said`] times already adds one to
//!   the score; a line of any length never said before, a heading and a name
//!   as well, takes one off; a line said once or twice, and a short line said
//!   again, leaves it as it is; and the bar is [`StalePolicy::chorus_bar`]. It
//!   reads what the grams cannot: a short fixed block with a thing or two that
//!   is new in each copy (a name, a path, a counter by two, a hash), where the
//!   new words are too few for the tally and the lines never stand together
//!   for the streak. It needs the fixed lines to outnumber the new ones: a
//!   walk with one fixed line under each heading takes as much off as it adds
//!   and is never cut by it, one with two fixed lines is cut after about 37
//!   headings and one with three after about 20;
//! - **the template**: the copy of one fixed line and one line that is new
//!   only where a name stands, which the chorus adds one to and takes one
//!   from. A line is cut at its whitespace into **spaced words** (a path, a
//!   hyphenated name and `a.b(c)` are one each, the marks around one are
//!   dropped, and a character of a script written without spaces is one of
//!   its own). A spaced word the text had said fewer than
//!   [`StalePolicy::template_rare`] times, and any number, is a **hole**, and
//!   holes in a row are one. The spaced words that are left, in their order,
//!   with the holes blank, are the line's **skeleton**, and a line has one
//!   only with [`StalePolicy::template_words`] words or more left and from
//!   one to [`StalePolicy::template_holes`] holes: a heading that is a name or
//!   a path has none. A line said fewer than [`StalePolicy::chorus_said`]
//!   times whose skeleton the text had said
//!   [`StalePolicy::template_said`] times already is a **template line**: the
//!   sentence said before, with a new name, path, number or phrase of words
//!   not said before in it. When a **fixed line**, any line the text had said
//!   [`StalePolicy::chorus_said`] times already, a short one too, was said
//!   since the last template line (the pair came round), it adds one to the
//!   score of its own skeleton, and to the count of all of them; a line never
//!   said that is no template line takes one off each. The bar is
//!   [`StalePolicy::template_bar`], reached by one skeleton's score or by one
//!   part in [`StalePolicy::template_share`] of the count of all, so each
//!   sentence of a row is counted alone and sentences that take turns still
//!   get there. A list of rows that are all template lines, with no fixed line
//!   among them, never adds to it. A wholly new line takes one off the count
//!   of all as off each skeleton, so a loop with one in some of its copies is
//!   cut much later, which is accepted: two pairs a copy with one in every
//!   copy at about the 165th copy (26 KB), three at the 86th (20 KB), two,
//!   three or five sentences taking turns with one in every other copy at
//!   about the 330th to 350th (26 to 29 KB), and one pair with one in every
//!   copy never.
//!
//! A word is judged when the character that ends it arrives, and a line when
//! its newline does, so the verdict (where it fires, from where the loop is)
//! is the same whatever size the pieces of the stream are. The cost is two
//! hashes and one count per word, a count per spaced word, two counts per
//! line, and no more than [`MAX_GRAMS`] gram counts, [`MAX_LINES`] line
//! counts, [`MAX_SPACED_WORDS`] spaced-word counts and [`MAX_SKELETONS`]
//! skeleton counts are kept at once.
//!
//! [`StalePolicy::THINKING`] cuts a thought. [`StalePolicy::REPLY`] is read
//! for the trace only and never cuts, as the reply's cost of a false cut is
//! the rest of the answer.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};

use super::watch_report::StalePeak;
use template::TemplateBar;

mod template;

/// The characters a word holds at most. An identifier is rarely longer, and
/// a flood of one letter, of `haha` or of base64 with no break in it becomes
/// the same words again and again.
pub(in crate::run) const MAX_WORD_CHARS: usize = 16;

/// The bytes a word holds at most, whichever of this and [`MAX_WORD_CHARS`]
/// comes first. A flood of a letter that takes three or four bytes (`Ⅻ`, `🅰`)
/// is a word every ten or eight characters, as the same flood of `a` is a word
/// every sixteen, and costs about the same few kilobytes.
pub(in crate::run) const MAX_WORD_BYTES: usize = 32;

/// The numbers a count is looked for in: the latest ones said. A copy of a
/// loop with a counter in it seldom holds more numbers than this between two
/// values of the counter.
pub(in crate::run) const COUNT_MEMORY: usize = 6;

/// The different grams whose counts are kept at once. A thought of 40,000
/// tokens holds about 30,000; at this many the counts start again, so the
/// meter's memory is bounded whatever the stream does, and a loop that
/// begins later is counted from its own start.
pub(in crate::run) const MAX_GRAMS: usize = 1 << 16;

/// The different lines whose counts are kept at once; at this many the counts
/// start again, as the grams' do.
pub(in crate::run) const MAX_LINES: usize = 1 << 14;

/// The different spaced words whose counts are kept at once; at this many
/// the counts start again, as the grams' do.
pub(in crate::run) const MAX_SPACED_WORDS: usize = 1 << 15;

/// The different skeletons whose counts are kept at once; at this many the
/// counts start again.
pub(in crate::run) const MAX_SKELETONS: usize = 1 << 14;

/// What a word counts for where words are counted, in halves of a word; a
/// character of a script written without spaces counts [`WIDE_HALVES`].
const WORD_HALVES: usize = 2;
const WIDE_HALVES: usize = 1;

/// The score at which a thought's chorus fires, in lines.
const CHORUS_BAR: usize = 35;

/// The score at which a thought's template bar fires, in template lines: a
/// walk over this workspace's 37 crates with a sentence and a fixed line for
/// each reaches 31.
const TEMPLATE_BAR: usize = 40;

/// How many of the template lines of all skeletons make one of a thought's
/// template score: sentences that take turns reach the bar with 160 between
/// them, so five of them are cut about 13 KB in and not 16 KB, and a walk with
/// four sentences in each row, each under a fixed line, is cut no earlier
/// than one with a single sentence.
const TEMPLATE_SHARE: usize = 4;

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
    /// The streak is of grams the text had said at least this many times.
    pub(in crate::run) streak_said: u8,
    /// The words in a row that make the streak.
    pub(in crate::run) streak_words: usize,
    /// The tally rises with a gram the text had said at least this many
    /// times.
    pub(in crate::run) tally_said: u8,
    /// The words any other gram takes off the tally.
    pub(in crate::run) tally_cost: usize,
    /// The words at which the tally fires.
    pub(in crate::run) tally_words: usize,
    /// The words a line holds at least to add to the chorus; a line of fewer
    /// can only take from it, when it is new.
    pub(in crate::run) chorus_words: usize,
    /// The chorus rises with a line the text had said at least this many
    /// times.
    pub(in crate::run) chorus_said: u8,
    /// The score at which the chorus fires, in lines.
    pub(in crate::run) chorus_bar: usize,
    /// A spaced word the text had said fewer times than this is a hole in
    /// its line's skeleton.
    pub(in crate::run) template_rare: u8,
    /// The words a skeleton holds at least, its holes not counted.
    pub(in crate::run) template_words: usize,
    /// The holes a skeleton has at most.
    pub(in crate::run) template_holes: usize,
    /// A line is a template line when the text had said its skeleton at
    /// least this many times.
    pub(in crate::run) template_said: u8,
    /// The score at which the template bar fires, in template lines.
    pub(in crate::run) template_bar: usize,
    /// The template bar's score is one skeleton's, or one part in this many of
    /// all of theirs as one, whichever is more.
    pub(in crate::run) template_share: usize,
}

impl StalePolicy {
    /// A thought: a loop with a counter in it is a loop, and the thought is
    /// cut and asked again.
    pub(in crate::run) const THINKING: Self = Self {
        gram: 4,
        numbers: Numbers::CountsFolded,
        streak_said: 4,
        streak_words: 100,
        tally_said: 3,
        tally_cost: 3,
        tally_words: 300,
        chorus_words: 3,
        chorus_said: 3,
        chorus_bar: CHORUS_BAR,
        template_rare: 3,
        template_words: 3,
        template_holes: 2,
        template_said: 3,
        template_bar: TEMPLATE_BAR,
        template_share: TEMPLATE_SHARE,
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
    Streak,
    Tally,
    Chorus,
    Template,
}

/// The meter fired: the text is going round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::run) struct StaleFire {
    /// The bar that was reached.
    pub(in crate::run) bar: StaleBar,
    /// Where the stale stretch began: the byte at which the first word of
    /// the streak began, or the word or line with which the tally, the
    /// chorus or the template bar last rose from nothing.
    pub(in crate::run) from: usize,
    /// The byte after the character that made the verdict.
    pub(in crate::run) detected: usize,
    /// What the bar counted: words, or for the chorus and the template bar
    /// lines.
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
        } else if ch.is_numeric() {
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

/// A step of the hash of a line, a spaced word or a skeleton.
const fn mixed(hash: u64, value: u64) -> u64 {
    (hash.rotate_left(5) ^ value).wrapping_mul(0x517c_c1b7_2722_0a95)
}

/// The hash of `value`.
fn hash_of<T: Hash + ?Sized>(value: &T) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// A bar's score, where the stretch it counts began, and the highest it has
/// been. The streak and the tally count in halves of a word, the chorus and
/// the template bar in lines.
#[derive(Debug, Clone, Copy, Default)]
struct Score {
    amount: usize,
    from: usize,
    peak: usize,
    peak_at: usize,
}

impl Score {
    /// A gram or a line that counts for the bar, begun at `at`.
    fn rise(&mut self, amount: usize, at: usize) {
        if self.amount == 0 {
            self.from = at;
        }
        self.amount += amount;
        if self.amount > self.peak {
            self.peak = self.amount;
            self.peak_at = at;
        }
    }

    /// A score kept elsewhere stands at `amount`, last up from nothing at
    /// `from`, `at` bytes in.
    fn stands(&mut self, amount: usize, from: usize, at: usize) {
        self.amount = amount;
        self.from = from;
        if amount > self.peak {
            self.peak = amount;
            self.peak_at = at;
        }
    }

    /// A gram or a line that counts against it.
    fn fall(&mut self, amount: usize) {
        self.amount = self.amount.saturating_sub(amount);
    }

    /// The fire of `bar`, when the score is at `bar_amount` or more, `detected`
    /// bytes in; the fire reports the score in words, so `unit` is how many of
    /// the score's units make one (2 halves a word, 1 for a bar that counts
    /// lines).
    fn fires(
        &self,
        bar: StaleBar,
        bar_amount: usize,
        detected: usize,
        unit: usize,
    ) -> Option<StaleFire> {
        (self.amount >= bar_amount).then_some(StaleFire {
            bar,
            from: self.from,
            detected,
            words: self.amount / unit,
        })
    }
}

/// The line being read: its words, hashed together as written, and where it
/// began.
#[derive(Debug, Clone, Copy, Default)]
struct Line {
    hash: u64,
    halves: usize,
    at: usize,
}

impl Line {
    /// The line goes on with a word (its text hashed as written).
    fn push(&mut self, word: u64, halves: usize) {
        self.hash = mixed(self.hash, word);
        self.halves += halves;
    }
}

/// Reads a text as it streams and says when it is going round
/// ([module](self)).
pub(in crate::run) struct StaleMeter {
    policy: StalePolicy,
    /// The word being read, its class, its bytes and where it began.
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
    /// How many times each line has been said.
    said_lines: HashMap<u64, u8>,
    line: Line,
    streak: Score,
    tally: Score,
    chorus: Score,
    template: TemplateBar,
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
            said_lines: HashMap::new(),
            line: Line::default(),
            streak: Score::default(),
            tally: Score::default(),
            chorus: Score::default(),
            template: TemplateBar::default(),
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
            let pushed = if class == Class::Letter {
                ch.to_lowercase().map(char::len_utf8).sum()
            } else {
                ch.len_utf8()
            };
            let full =
                self.word_chars >= MAX_WORD_CHARS || self.word.len() + pushed > MAX_WORD_BYTES;
            if class != self.class || class == Class::Wide || full {
                if let Some(found) = self.end_word(self.seen_bytes) {
                    fire = fire.or(Some(found));
                }
                self.class = class;
                self.word_at = at;
            }
            self.template.read(ch, class, &self.policy);
            match class {
                Class::Letter => self.word.extend(ch.to_lowercase()),
                Class::Digit | Class::Wide => self.word.push(ch),
                Class::Other => {
                    if ch == '\n' {
                        if let Some(found) = self.end_line(self.seen_bytes) {
                            fire = fire.or(Some(found));
                        }
                    }
                    continue;
                }
            }
            self.word_chars += 1;
        }
        fire
    }

    /// The text goes on at byte `at` of the stream, the bytes between not
    /// read (a reply's lines that are not prose). The word being read ends,
    /// and the line begins again.
    pub(in crate::run) fn skip_to(&mut self, at: usize) {
        self.end_word(self.seen_bytes);
        self.class = Class::Other;
        self.seen_bytes = at;
        self.line = Line {
            at,
            ..Line::default()
        };
        self.template.begin_line();
    }

    /// Words ended so far.
    #[cfg(test)]
    pub(in crate::run) fn words(&self) -> usize {
        self.words
    }

    /// The longest streak, the highest tally, the highest chorus and the
    /// highest template score seen, in words (the chorus and the template
    /// bar in lines), and where; `None` while no bar has counted anything.
    pub(in crate::run) fn peak(&self) -> Option<StalePeak> {
        let counted = self.streak.peak > 0
            || self.tally.peak > 0
            || self.chorus.peak > 0
            || self.template.score.peak > 0;
        counted.then_some(StalePeak {
            streak: self.streak.peak / WORD_HALVES,
            streak_at: self.streak.peak_at,
            tally: self.tally.peak / WORD_HALVES,
            tally_at: self.tally.peak_at,
            chorus: self.chorus.peak,
            chorus_at: self.chorus.peak_at,
            template: self.template.score.peak,
            template_at: self.template.score.peak_at,
        })
    }

    /// Forget the peaks (the text read so far is not the stream's own).
    pub(in crate::run) fn forget_peak(&mut self) {
        self.streak.peak = 0;
        self.tally.peak = 0;
        self.chorus.peak = 0;
        self.template.score.peak = 0;
    }

    /// The word being read ended, and `detected` bytes of the text were read
    /// to know it: judge the gram it completes.
    fn end_word(&mut self, detected: usize) -> Option<StaleFire> {
        if self.word.is_empty() {
            return None;
        }
        let written = hash_of(self.word.as_str());
        let word = self.gram_word(written);
        self.word.clear();
        self.word_chars = 0;
        self.words += 1;
        let halves = if self.class == Class::Wide {
            WIDE_HALVES
        } else {
            WORD_HALVES
        };
        self.line.push(written, halves);
        self.recent.push_back(word);
        if self.recent.len() > self.policy.gram {
            self.recent.pop_front();
        }
        if self.recent.len() < self.policy.gram {
            return None;
        }
        let said = self.count_gram(hash_of(&self.recent));
        if said >= self.policy.streak_said {
            self.streak.rise(halves, self.word_at);
        } else {
            self.streak.amount = 0;
        }
        if said >= self.policy.tally_said {
            self.tally.rise(halves, self.word_at);
        } else {
            self.tally.fall(halves * self.policy.tally_cost);
        }
        self.streak
            .fires(
                StaleBar::Streak,
                self.policy.streak_words * WORD_HALVES,
                detected,
                WORD_HALVES,
            )
            .or_else(|| {
                self.tally.fires(
                    StaleBar::Tally,
                    self.policy.tally_words * WORD_HALVES,
                    detected,
                    WORD_HALVES,
                )
            })
    }

    /// A newline arrived, `detected` bytes in: judge the line it ends.
    fn end_line(&mut self, detected: usize) -> Option<StaleFire> {
        let line = std::mem::replace(
            &mut self.line,
            Line {
                at: detected,
                ..Line::default()
            },
        );
        let template = self.template.skeleton_said(&self.policy);
        if line.halves == 0 {
            return None;
        }
        let said = Self::count(&mut self.said_lines, MAX_LINES, line.hash);
        // A short line is never a repeat the chorus counts, but a new one (a
        // heading, a name) is something said.
        let fixed = said >= self.policy.chorus_said;
        if fixed && line.halves >= self.policy.chorus_words * WORD_HALVES {
            self.chorus.rise(1, line.at);
        } else if said == 0 {
            self.chorus.fall(1);
        }
        self.template
            .line_ended(said, template, line.at, &self.policy);
        self.chorus
            .fires(StaleBar::Chorus, self.policy.chorus_bar, detected, 1)
            .or_else(|| {
                self.template
                    .score
                    .fires(StaleBar::Template, self.policy.template_bar, detected, 1)
            })
    }

    /// The hash of the word being read as the grams take it, `written` being
    /// the hash of its text: for a number that counts up where counts are
    /// folded, one hash whatever the number.
    fn gram_word(&mut self, written: u64) -> u64 {
        if self.class != Class::Digit || self.policy.numbers == Numbers::AsWritten {
            return written;
        }
        // (A number with a digit that is not ASCII is not one that counts.)
        let Ok(value) = self.word.parse::<u64>() else {
            return written;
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
            written
        }
    }

    /// Count `gram` as said once more: how many times it had been said.
    fn count_gram(&mut self, gram: u64) -> u8 {
        Self::count(&mut self.said, MAX_GRAMS, gram)
    }

    /// Count `key` as said once more in `counts`: how many times it had been
    /// said. At `capacity` different keys the counts start again, so the
    /// meter's memory is bounded and a loop that begins this late is still
    /// counted, from its own start.
    fn count(counts: &mut HashMap<u64, u8>, capacity: usize, key: u64) -> u8 {
        if let Some(count) = counts.get_mut(&key) {
            let before = *count;
            *count = count.saturating_add(1);
            return before;
        }
        if counts.len() >= capacity {
            counts.clear();
        }
        counts.insert(key, 1);
        0
    }
}

#[cfg(test)]
mod tests;
