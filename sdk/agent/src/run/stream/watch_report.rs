//! What the repeat watches saw of one request's stream, for the trace
//! (`docs/design/sessions.md`, "What a turn did is kept beside the
//! transcript"): sent with the end of the request
//! ([`crate::run::RunEvent::RequestEnd`]) and kept in its log, so that a
//! thought that looped and was not cut can be told from one that was never
//! watched. Frontends ignore it.
//!
//! The report only describes: it changes nothing the watches do.

use serde::{Deserialize, Serialize};

/// The version of the repeat rules that watched the stream. Bumped when a
/// rule or a threshold changes, so a report is read against the rules that
/// made it.
pub const REPEAT_RULES: u32 = 6;

/// The characters of the most said line a report keeps.
pub const TOP_LINE_CHARS: usize = 80;

/// The characters of a loop a report keeps.
pub const SAMPLE_CHARS: usize = 200;

/// What the watches saw of a request's stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchReport {
    /// The version of the repeat rules ([`REPEAT_RULES`]).
    pub rules: u32,
    /// The limit the run set on the thinking, in tokens: the backstop or the
    /// allowance, whichever the request had.
    pub think_limit: Option<usize>,
    /// The request's own `max_tokens`.
    pub max_tokens: Option<u32>,
    /// Bytes of thought the stream delivered.
    pub thought_bytes: usize,
    /// Bytes of text the stream delivered (the text a length-limit
    /// continuation carries is not counted).
    pub text_bytes: usize,
    /// What the thinking's watch saw; `None` for a stream with no thought.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<WatchView>,
    /// What the reply's watch saw; `None` for a stream with no text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<WatchView>,
    /// The loop a watch found and the run cut, when one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fired: Option<LoopFound>,
}

/// What one watch had seen when its stream ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchView {
    /// Why the watch stopped reading, and where, when it did (for a thought,
    /// its exact rule: the other layers read on).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off: Option<WatchOff>,
    /// The stream ended inside an open fenced code block, or in what is read as
    /// one (after an ambiguous marker, or in a tool call written as text that
    /// has gone 8 KB with no closing tag), where a loop needs far more copies
    /// to be one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_fence: bool,
    /// The line of prose said most often (at least twice), when one was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_line: Option<TopLine>,
    /// The longest run of whitespace seen, in bytes.
    pub blank_run: usize,
    /// The most the stale meter counted on its four bars, and where; the
    /// thinking's cuts at a bar, the reply's only records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale: Option<StalePeak>,
}

/// The most a stream's stale meter counted on each of its bars
/// (`stale_meter.rs`), whether or not a bar was reached: a thought is cut at
/// 100 on the streak, 300 on the tally, 35 on the chorus or 40 on the
/// template bar, a reply never. The streak and the tally count words (a
/// character of a script written without spaces is half a word), the chorus
/// and the template bar lines.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StalePeak {
    /// The longest streak of words in a row that each closed a gram the
    /// stream had already said four times.
    pub streak: usize,
    /// The byte of the stream's own text (or thought) that streak's last word
    /// began at.
    pub streak_at: usize,
    /// The highest the tally rose: a gram said three times already adds a
    /// word, any other takes three away.
    pub tally: usize,
    /// The byte the word that made that tally began at.
    pub tally_at: usize,
    /// The highest the chorus rose: a line of three words or more said three
    /// times already adds a line, a line never said takes one away.
    pub chorus: usize,
    /// The byte the line that made that chorus began at.
    pub chorus_at: usize,
    /// The highest the template bar's score rose. Each sentence has its own:
    /// a template line (a sentence said three times already, with a new name,
    /// path or number in it) adds a line to it when a line said three times
    /// already stood since the last template line, and a line never said that
    /// is no template line takes one away from each. The bar's score is the
    /// most one sentence has, or a third of what all have together when that
    /// is more.
    pub template: usize,
    /// The byte the line that made that score began at.
    pub template_at: usize,
}

/// A watch that stopped reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchOff {
    pub why: WatchOffWhy,
    /// The byte of the stream's own text (or thought) it stopped at.
    pub at: usize,
}

/// Why a watch stopped reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchOffWhy {
    /// A tool call written as text opened (`<tool_call>`, `<function=`):
    /// its body is the call's argument, and the watch is off for the rest of
    /// the stream.
    ToolCallText,
    /// A tool call written as text opened inside a fenced code block and has
    /// not closed.
    FencedCallText,
    /// The model began a call of its own: what follows is arguments, watched
    /// by the arguments' watch, and the text is not read, nor is the thought
    /// by its exact rule (its stale meter and wordless run read on).
    CallBegun,
}

/// A line of prose and how often it was said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopLine {
    pub copies: usize,
    /// Its first [`TOP_LINE_CHARS`] characters, its words spaced singly.
    pub text: String,
    /// The line is longer than `text`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

/// A loop a watch found, and the run cut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopFound {
    pub stream: WatchedStream,
    pub rule: RepeatRule,
    /// The byte of the stream's own text (or thought) the loop began at: the
    /// second copy of the block, where what is kept ends.
    pub at: usize,
    /// How many bytes one copy of the loop takes (the whole run, for a run
    /// of whitespace).
    pub period: usize,
    /// How many copies the watch had seen when it cut.
    pub copies: usize,
    /// The first [`SAMPLE_CHARS`] characters of the loop.
    pub sample: String,
    /// The loop is longer than `sample`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

/// What a watch reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchedStream {
    Thinking,
    Text,
}

/// The rule of the repeat watch that found a loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepeatRule {
    /// A line of prose said a third time, with the same lines between its
    /// copies.
    Paragraph,
    /// A block of lines too short to count one by one, coming round.
    ShortBlock,
    /// One line that never ends, whose tail is a unit said again and again.
    UnendedLine,
    /// A run of whitespace.
    BlankRun,
    /// A streak of words that each closed a gram of four the stream had
    /// already said four times ([`StalePeak::streak`]): the same lines again,
    /// whatever the line breaks, the blank lines and a counter do. `period`
    /// is the bytes the streak spans and `copies` its words. Only a thought
    /// is cut by it.
    StaleStreak,
    /// The stream kept saying what it had said, with too little new between
    /// ([`StalePeak::tally`]): a loop that is not made of exact copies.
    /// `period` is the bytes since the tally last rose from nothing and
    /// `copies` its words. Only a thought is cut by it.
    StaleTally,
    /// The stream kept saying lines it had said, with a line or two that is
    /// new in each copy ([`StalePeak::chorus`]): a short block coming round
    /// with a name, a path, a counter or a hash that changes. `period` is the
    /// bytes since the chorus last rose from nothing and `copies` its score
    /// in lines. Only a thought is cut by it.
    StaleChorus,
    /// The stream kept saying one line and, beside it, one sentence with a
    /// new name, path or number in it each time ([`StalePeak::template`]):
    /// the copy of two lines the chorus adds one to and takes one from.
    /// `period` is the bytes since the score that reached the bar last rose
    /// from nothing and `copies` that score in lines. Only a thought is cut by
    /// it.
    StaleTemplate,
    /// A run of bytes with no letter or digit in it: a thought that says
    /// `....`, `***`, `✅✅` or `- - -` and nothing else. `period` is the run.
    Wordless,
}

/// The rule that found a loop and what it saw of it, as the watch knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::run) struct RuleHit {
    pub(in crate::run) rule: RepeatRule,
    pub(in crate::run) period: usize,
    pub(in crate::run) copies: usize,
}
