//! Spotting a reply that has started to repeat itself while it streams (#207,
//! #321).
//!
//! A weak local model sometimes says one paragraph again and again, word for
//! word, until the length limit ends it (the 2026-10-04 session). The rule is
//! on lines, the unit such a loop is made of: a block of lines the reply has
//! said and says again, back to back, a third time, is a loop. A line said
//! again elsewhere in a reply (a log line in unfenced output, a shared bullet)
//! is not one: what stands between the copies must be the same each time.
//!
//! Three shapes are read, all as a block coming round:
//!
//! - a line of prose of at least [`MIN_LINE_CHARS`] said a third time with the
//!   same lines between its copies (the paragraph loop);
//! - a block of lines too short to count one by one (the smallest that
//!   repeats) in at least [`MIN_UNIT_WORDS`] different words, coming round
//!   three times when it says at least [`MIN_LINE_CHARS`] characters (a loop of
//!   short lines); a lighter block, a line or a line and a blank, takes
//!   [`SINGLE_LINE_COPIES`] of them, since it is also a log, a list or a
//!   refrain the person asked for;
//! - one line that never ends, whose tail is a unit of that size said
//!   [`UNBROKEN_COPIES`] times running (a loop with no newline in it); a line
//!   that is encoded data (JSON, with an escape in it) is not searched.
//!
//! A block in fewer different words than that (one bullet, a `}`, a rule)
//! says too little to be a thought said again, and a list of one item or a
//! refrain may be what the person asked for; but said [`LIGHT_COPIES`] times
//! back to back it is a loop all the same. Session 1ead766d's model thought
//! ``- `eval` `` again and again for 40,960 tokens, 226 seconds, until the
//! length limit, and the shapes above, which want five different words, never
//! saw it.
//!
//! A fourth shape is not a block coming round but says nothing at all: a run
//! of [`MAX_BLANK_RUN`] bytes of whitespace back to back, in a fence or out of
//! one (#780). Nemotron on oMLX once wrote 163,624 newlines and nothing else,
//! 40,960 tokens over ten minutes, until the length limit; a line of nothing
//! but spaces is never searched by the shapes above. The reply is kept up to
//! where the run began. A tool call written as text is exempt, as it is from
//! every shape.
//!
//! Inside a fenced code block lines repeat for good reasons (a fixture, a
//! table of cases, a requested log), so every shape needs [`COPIES_IN_FENCE`]
//! copies there (a light block [`LIGHT_COPIES_IN_FENCE`]), and so does a block with a line of fenced code in it and no
//! line of prose long enough to count of its own (three identical short code
//! blocks in a row are not a loop; a block with such a line is found by it at
//! three copies, a code block in it or not). A fence is opened (on a list item's
//! or a quote's line too; a backtick line with a backtick in its info string
//! is inline code) and closed as `CommonMark` has it: it closes only on a bare
//! line of the same character with a run at least as long as the opener's, so
//! a `~~~` fence can hold a backtick one, and a four-backtick fence a
//! three-backtick one; the lines inside a fence are not read for list items. A
//! quoted fence ends with its quote, a closing tag of a tool call with a run of
//! the fence glued to it closes the fence that held the call, and a
//! continuation that opens with a bare marker may reopen the fence the carried
//! text ends in or close it: it cannot be told, so the rest of the stream takes
//! the copies of a fence (when the carried text ends mid-line, the first line
//! it ends is that line, and the continuation's own first line is the next).
//! A list item's line that mentions fences in prose
//! (`- ``` starts a code block`) opens none.
//! A fence that holds a tool call written as text (an opener such as
//! `<function=…>`) is not watched at all: its body is the call's argument,
//! which the tool recovery reads all the same.
//!
//! A watch can be primed with the text a length-limit continuation carries
//! ([`RepeatWatch::after`]): a loop whose copies straddle the two streams is
//! one block coming round all the same.
//!
//! The values are conservative choices, not fitted to data: a unit must be at
//! least [`MIN_LINE_CHARS`] long to count (a heading, a bullet or a label may
//! repeat) and must come round three times (the first copy is the model saying
//! it, the second may be it quoting itself, the third is a loop). The
//! repository's own markdown was run through the rule (and, for #207, the
//! replies kept in a developer's session store) and none trips it; the
//! markdown is kept as a guard (see the corpus test) so that a change to the rule that makes it
//! cut real prose fails. A widening that cuts legitimate text is worse than
//! the blindness it cures: each shape has a test that it leaves its look-alike
//! alone. What the rule cannot tell is a loop from text the person asked to
//! have repeated, said in full that many times.
//!
//! One shape of a real looping reply is deliberately not read: a numbered list
//! restarted from 1 again and again, with different prose between the restarts,
//! and two lines taking turns under a rising number
//! (see `tests/looping_replies/README.md`). Widening the rule
//! to it cut legitimate replies (rotas, answer keys, a checklist said under
//! several headings), so the recording is kept as a fixture and the blind spot
//! is pinned by a test (`tests/recorded_loop.rs`).

use std::collections::{HashMap, HashSet};

/// A line with fewer non-space characters than this may repeat freely: a
/// heading, a bullet, a table cell, a `}`. A block of short lines must say at
/// least this much together to be read as a loop.
const MIN_LINE_CHARS: usize = 60;

/// A repeating unit made of fewer different words than this is a rule, a run
/// of one word or a row of numbers, not a thought said again.
const MIN_UNIT_WORDS: usize = 5;

/// Copies of a block, back to back, that make a loop.
const COPIES: usize = 3;

/// Copies that make a loop inside a fenced code block, whatever the shape (a
/// block, a line, a unit on one unended line), and of a block with a line of
/// fenced code in it (a fence marker is one) and no prose line of its own long
/// enough to count. Far more than outside one, because a cut there costs the
/// rest of the answer (the fence reads as open to the end of the cut, and what
/// follows it, an analysis of the output, is lost) while a loop is not hurt by
/// being let run: it goes on to the length limit, the reply budget (a share of
/// the window: about 2048 tokens, 8 KB, on an 8K window, up to 32,768), and may
/// be continued once. Fifty copies of the smallest unit (a 60-character line,
/// about 15 tokens) is about 3 KB, well inside that, and it is more than a
/// fixture, a requested log, a list of identical entries or a table of cases
/// has. The price is that a block of more than about a fiftieth of the reply
/// budget (160 bytes at 2048 tokens, 2.6 KB at 32,768; twice that with the
/// continuation) looped inside a fence never reaches fifty copies before the
/// limit and is not cut.
const COPIES_IN_FENCE: usize = 50;

/// Copies of one short line, back to back, that make a loop outside a fenced
/// code block.
const SINGLE_LINE_COPIES: usize = 12;

/// Copies of a light block (a line, or a few, in fewer than
/// [`MIN_UNIT_WORDS`] different words: a bullet of one name, a `}`, a rule),
/// back to back, that make a loop outside a fenced code block. A list of one
/// item thirty times is a refrain someone asked for, and code closes no more
/// than a few dozen braces in a row (each differently indented, but the words
/// are compared, not the spaces, so to this they are one `}` said again); a
/// hundred copies of one short line is a kilobyte or so, a few hundred
/// tokens, where session 1ead766d's loop ran to 40,960.
const LIGHT_COPIES: usize = 100;

/// [`LIGHT_COPIES`] inside a fenced code block, where a fixture or a quoted
/// log may hold the same short row hundreds of times (a table of 512 zeros,
/// one to a line); a thousand copies of a ten-byte row is still only ten
/// kilobytes or so.
const LIGHT_COPIES_IN_FENCE: usize = 1000;

/// Bytes of whitespace back to back that make a loop wherever they stand:
/// blank lines, spaces, tabs. Code keeps a few blank lines between blocks and
/// indents a line by a few dozen spaces at most; two kilobytes of nothing is
/// a model stuck emitting newlines (about 500 tokens of them, seconds at a
/// local model's speed, where the length limit took ten minutes).
const MAX_BLANK_RUN: usize = 2048;

/// Copies of a unit on one unended line that make a loop outside a fenced code
/// block. More than for lines: such a loop costs only the tokens it takes to
/// say them again.
const UNBROKEN_COPIES: usize = 5;

/// The most lines a block of short lines may have.
const MAX_BLOCK_LINES: usize = 24;

/// The tail of an unended line that is searched for a repeating unit, in
/// bytes: a unit of up to a fifth of it (a fiftieth in a fence) is found.
const UNBROKEN_WINDOW: usize = 8192;

/// An unended line is searched each time it has grown this many bytes (the
/// verdict is then the same however the stream is cut into pieces).
const UNBROKEN_STEP: usize = 16;

/// The earlier places the tail of an unended line is tried against.
const MAX_CANDIDATES: usize = 8;

/// A finished line: its words, spaced singly, where it began in the reply, and
/// whether it is in a fenced code block or is a fence marker.
struct Line {
    words: String,
    at: usize,
    fenced: bool,
}

/// Feeds on the text deltas of one stream, in order, and says when the reply
/// has become a loop.
#[derive(Default)]
pub(super) struct RepeatWatch {
    /// The line being streamed, up to its newline.
    line: String,
    /// Where that line began in the reply, in bytes.
    line_at: usize,
    /// The length at which the line being streamed is next searched for a
    /// repeating unit.
    next_search: usize,
    /// What the line being streamed holds so far: backticks, a tool call
    /// opener outside inline code, and an escape (`\n`, `\"`) of the kind only
    /// encoded data carries.
    line_ticks: usize,
    line_opens_call: bool,
    line_encoded: bool,
    /// Bytes of the reply seen so far.
    seen_bytes: usize,
    /// Where the run of whitespace the reply now ends in began, in bytes;
    /// `None` when its last character is not whitespace.
    blank_from: Option<usize>,
    /// The open fenced code block, where lines repeat for good reasons: its
    /// fence character and the length of its opening run.
    fence: Option<(char, usize)>,
    /// That block was opened on a quoted line, so it closes on one, or where
    /// the quote ends (a blank line that is not quoted).
    fence_quoted: bool,
    /// The text a continuation carries ended inside a fence, and the
    /// continuation has not said a line of its own yet: a bare marker that is
    /// its first line reopens that fence (a model told to continue restarts
    /// its code block) rather than closing it. The carried text may end in
    /// the middle of a line (the limit falls anywhere): the continuation's
    /// first line then ends that one (`completes`), and its own first line is
    /// the next.
    reopens: bool,
    completes: bool,
    /// That marker was read as a reopening, and may have been a close: what
    /// follows, in or out of a fence, takes the copies of a fence.
    unsure: bool,
    /// A tool call written as text has opened inside the fenced block that is
    /// open: until the block closes, it is a call's argument, not prose. The
    /// fences inside it (a markdown file being written) do not close the
    /// block; the first bare one after the call has closed (`call_closed`)
    /// does. A call that never closes keeps the watch off for the stream.
    fenced_call: bool,
    call_closed: bool,
    /// The first character of the line being streamed that is not a space.
    line_first: Option<char>,
    /// A tool call written as text has opened (`<function=…>`, `<tool_call>`):
    /// its body is the call's argument, a file's lines say what they say, and
    /// the call is the point of the reply, as a native one is. The watch is
    /// off for the rest of the stream.
    in_call: bool,
    /// Every finished line of the reply.
    lines: Vec<Line>,
    /// For each line of prose long enough to count, where it has been said
    /// (indices into `lines`).
    said: HashMap<String, Vec<usize>>,
}

/// Whether `line` opens a tool call written as text. An opener inside inline
/// code (an odd number of backticks before it) is a mention, not a call; so is
/// one inside a fenced block, which the caller rules out.
fn opens_call(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    ["<function=", "<tool_call"].iter().any(|opener| {
        lower
            .match_indices(opener)
            .any(|(at, _)| lower[..at].matches('`').count().is_multiple_of(2))
    })
}

/// `line` without the quote marks (`>`) and, with `lists`, the bullets and
/// numbers of list items (`- `, `* `, `+ `, `1. `, `2) `) it starts with,
/// however deeply nested; and whether a quote mark was among them. A fence may
/// open there, and a quoted fence closes on a quoted line.
fn without_containers(mut line: &str, lists: bool) -> (&str, bool) {
    let mut quoted = false;
    loop {
        if let Some(rest) = line.strip_prefix('>') {
            quoted = true;
            line = rest.trim_start();
            continue;
        }
        let rest = if !lists {
            return (line, quoted);
        } else if let Some(rest) = line.strip_prefix(['-', '*', '+']) {
            rest
        } else {
            let digits = line.bytes().take_while(u8::is_ascii_digit).count();
            match line[digits..].strip_prefix(['.', ')']) {
                Some(rest) if (1..=9).contains(&digits) => rest,
                _ => return (line, quoted),
            }
        };
        if !rest.starts_with(char::is_whitespace) {
            return (line, quoted);
        }
        line = rest.trim_start();
    }
}

/// The fence a marker line `line` (trimmed) makes: its character, the length of
/// its run (at least three) and whether nothing but spaces follows the run.
/// A backtick fence whose info string holds a backtick is inline code, not a
/// marker.
fn fence_mark(line: &str) -> Option<(char, usize, bool)> {
    let mark = line.chars().next().filter(|ch| matches!(ch, '`' | '~'))?;
    let rest = line.trim_start_matches(mark);
    let run = line.len() - rest.len();
    if run < 3 || (mark == '`' && rest.contains('`')) {
        return None;
    }
    Some((mark, run, rest.trim().is_empty()))
}

/// Non-space characters in `text`.
fn solid_chars(text: &str) -> usize {
    text.chars().filter(|ch| !ch.is_whitespace()).count()
}

/// Whether `unit` is enough to be a thought said again: long enough, in enough
/// different words.
fn is_substantial<'a>(lines: impl IntoIterator<Item = &'a str>) -> bool {
    let (chars, words) = size_of(lines);
    chars >= MIN_LINE_CHARS && words >= MIN_UNIT_WORDS
}

/// The non-space characters of the different lines, and the different words,
/// of `lines`. A line said twice in a block is counted once: a block that
/// repeats one short line says no more than that line.
fn size_of<'a>(lines: impl IntoIterator<Item = &'a str>) -> (usize, usize) {
    let mut chars = 0;
    let mut seen = HashSet::new();
    let mut words = HashSet::new();
    for line in lines {
        if seen.insert(line) {
            chars += solid_chars(line);
        }
        words.extend(line.split_whitespace());
    }
    (chars, words.len())
}

impl RepeatWatch {
    /// A watch for the stream that continues `prior`, the text of the reply
    /// cut off at the length limit before it: the two are one reply, and what
    /// `feed` returns counts from the start of `prior`.
    pub(super) fn after(prior: &str) -> Self {
        let mut watch = Self::default();
        watch.take(prior, false);
        watch.reopens = watch.fence.is_some();
        watch.completes = !watch.line.trim().is_empty();
        watch
    }

    /// Take the next piece of the reply. `Some(keep)` once the reply is a
    /// loop: the first `keep` bytes of it (counting from the start of the
    /// prior text, when there is one) are the reply without the loop; they end
    /// where the block's second copy began.
    pub(super) fn feed(&mut self, delta: &str) -> Option<usize> {
        self.take(delta, true)
    }

    /// Read `delta`; with `stop`, return at the first loop found.
    fn take(&mut self, delta: &str, stop: bool) -> Option<usize> {
        let mut found = None;
        for ch in delta.chars() {
            let at = self.seen_bytes;
            self.seen_bytes += ch.len_utf8();
            let blank_cut = self.blank_run(ch, at);
            if blank_cut.is_some() {
                if stop {
                    return blank_cut;
                }
                found = found.or(blank_cut);
            }
            let cut = if ch == '\n' {
                self.end_line()
            } else {
                self.push(ch);
                self.search_line()
            };
            if cut.is_some() {
                if stop {
                    return cut;
                }
                found = found.or(cut);
            }
        }
        found
    }

    /// Note `ch`, which began at byte `at` of the reply, in the run of
    /// whitespace the reply ends in. `Some(start)` when that run has reached
    /// [`MAX_BLANK_RUN`]: the reply is kept up to where it began. A tool call
    /// written as text is not watched.
    fn blank_run(&mut self, ch: char, at: usize) -> Option<usize> {
        if !ch.is_whitespace() {
            self.blank_from = None;
            return None;
        }
        let from = *self.blank_from.get_or_insert(at);
        let in_call = self.in_call || self.fenced_call || self.line_opens_call;
        (!in_call && self.seen_bytes - from >= MAX_BLANK_RUN).then_some(from)
    }

    /// Add `ch` to the line being streamed and note what it holds.
    fn push(&mut self, ch: char) {
        if self.line_first.is_none() && !ch.is_whitespace() {
            self.line_first = Some(ch);
        }
        if ch == '`' {
            self.line_ticks += 1;
        }
        if (ch == 'n' || ch == '"') && self.line.ends_with('\\') {
            self.line_encoded = true;
        }
        self.line.push(ch);
        let tail = self.line.as_bytes();
        if let Some(tail) = tail.len().checked_sub(10).map(|from| &tail[from..]) {
            if (tail.eq_ignore_ascii_case(b"<function=")
                || tail.eq_ignore_ascii_case(b"<tool_call"))
                && self.line_ticks.is_multiple_of(2)
            {
                self.line_opens_call = true;
            }
        }
    }

    fn end_line(&mut self) -> Option<usize> {
        let line = std::mem::take(&mut self.line);
        self.next_search = 0;
        self.line_ticks = 0;
        self.line_opens_call = false;
        self.line_encoded = false;
        self.line_first = None;
        let at = std::mem::replace(&mut self.line_at, self.seen_bytes);
        let line = line.trim();
        let words = line.split_whitespace().collect::<Vec<_>>().join(" ");
        // A quoted fence ends where its quote does: at a line that is not
        // quoted (a blank one, or text), unless it is a bare marker, which is
        // read as a sloppy close.
        if self.fence.is_some()
            && self.fence_quoted
            && !self.fenced_call
            && !line.starts_with('>')
            && !fence_mark(line).is_some_and(|(_, _, bare)| bare)
        {
            self.fence = None;
        }
        let was_in_fence = self.fence.is_some();
        if !self.in_call && !was_in_fence {
            self.in_call = opens_call(line);
        }
        // A fence is opened on a list item or quote, but a content line of an
        // open fence is not read as one (`- ```` in markdown shown in a fence
        // is content), except a quoted fence's own lines, which are quoted.
        let (marked, quoted) = match self.fence {
            None => without_containers(line, true),
            Some(_) if self.fence_quoted => without_containers(line, false),
            Some(_) => (line, false),
        };
        // (Prose after the marker of a list item's line, `- ```` starts a code
        // block, is a mention of fences, not an opener: the item ends soon.)
        let listed = !quoted && marked.len() < line.len();
        let opens_prose = self.fence.is_none()
            && listed
            && marked
                .trim_start_matches(['`', '~'])
                .trim()
                .contains(char::is_whitespace);
        let at_fence = fence_mark(marked).is_some() && !opens_prose;
        if was_in_fence && !at_fence && !self.fenced_call && opens_call(line) {
            self.fenced_call = true;
            self.call_closed = false;
        }
        if self.fenced_call {
            let lower = line.to_ascii_lowercase();
            self.call_closed |= lower.contains("</function>") || lower.contains("</tool_call>");
        }
        // A closing tag with the fence glued to it (`</tool_call>```) closes it.
        if self.fenced_call && self.call_closed && !at_fence && self.closes_glued(line) {
            self.fenced_call = false;
            self.call_closed = false;
            self.fence = None;
        }
        let completing = std::mem::take(&mut self.completes);
        let reopen = self.reopens && !completing && !line.is_empty();
        self.reopens &= completing || line.is_empty();
        if reopen && at_fence && self.closes_fence(marked) {
            // Read as the carried fence reopening, but it may be its close:
            // the fence is then not known, so the rest of the stream takes the
            // copies a fence does, whichever it is.
            self.unsure = true;
        } else if at_fence {
            self.toggle_fence(marked, quoted);
        }
        if self.in_call || self.fenced_call {
            return None;
        }
        let counts = !at_fence
            && !was_in_fence
            && !self.unsure
            && !line.starts_with('|')
            && solid_chars(&words) >= MIN_LINE_CHARS;
        let index = self.lines.len();
        self.lines.push(Line {
            words: words.clone(),
            at,
            fenced: was_in_fence || at_fence || self.unsure,
        });
        if counts {
            let places = self.said.entry(words).or_default();
            places.push(index);
            // The third copy of the line, the last three places it was said.
            if let [.., first, second, third] = places.as_slice() {
                let (first, second, third) = (*first, *second, *third);
                if let Some(keep) = self.loop_start(first, second, third) {
                    return Some(keep);
                }
            }
        }
        self.short_block_loop()
    }

    /// Whether the marker line `line` closes the open fence: it is bare, of
    /// the opener's character and a run at least as long.
    fn closes_fence(&self, line: &str) -> bool {
        let Some((open_mark, open_run)) = self.fence else {
            return false;
        };
        fence_mark(line)
            .is_some_and(|(mark, run, bare)| bare && mark == open_mark && run >= open_run)
    }

    /// Whether `line` ends the open fence with a closing tag of a tool call
    /// written as text and a run of the fence's character glued to it.
    fn closes_glued(&self, line: &str) -> bool {
        let Some((open_mark, open_run)) = self.fence else {
            return false;
        };
        let line = line.trim_end();
        let rest = line.trim_end_matches(open_mark);
        let lower = rest.trim_end().to_ascii_lowercase();
        line.len() - rest.len() >= open_run
            && (lower.ends_with("</function>") || lower.ends_with("</tool_call>"))
    }

    /// A fence marker line: opens a fenced block, or closes the open one as
    /// `CommonMark` has it: only a bare line (a line with an info string,
    /// ```` ```rust ````, is content of an open block) of the opener's
    /// character and with a run at least as long. Any other marker is content,
    /// so a `~~~` block can hold a backtick fence and a four-backtick block a
    /// three-backtick one. In a block that holds a tool call written as text
    /// the markers are the file's own until the call has closed
    /// (`</function>`): then the next marker that closes the block does.
    fn toggle_fence(&mut self, line: &str, quoted: bool) {
        let Some((mark, run, _)) = fence_mark(line) else {
            return;
        };
        if self.fence.is_none() {
            self.fence = Some((mark, run));
            self.fence_quoted = quoted;
            return;
        }
        if !self.closes_fence(line) {
            return;
        }
        if self.fenced_call {
            if self.call_closed {
                self.fenced_call = false;
                self.call_closed = false;
                self.fence = None;
            }
        } else {
            self.fence = None;
        }
    }

    /// Where the loop began, when the line said at `first`, `second` and
    /// `third` is a block coming round: the lines between its first and second
    /// copies are the lines between its second and third. The cut is at the
    /// block's second copy, taken back over the non-blank lines just before it
    /// that the first copy also has (a heading), so no heading is left over.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn loop_start(&self, first: usize, second: usize, third: usize) -> Option<usize> {
        let words = |range: std::ops::Range<usize>| self.lines[range].iter().map(|l| &l.words);
        if second - first != third - second || !words(first..second).eq(words(second..third)) {
            return None;
        }
        let block = second - first;
        let mut back = 0;
        while back + 1 < block
            && first > back
            && !self.lines[second - 1 - back].words.is_empty()
            && self.lines[first - 1 - back].words == self.lines[second - 1 - back].words
        {
            back += 1;
        }
        Some(self.lines[second - back].at)
    }

    /// A block of up to [`MAX_BLOCK_LINES`] lines that has just come round,
    /// however short its lines: a block (the smallest that repeats, not a
    /// smaller one said several times) with no table row and not all blank. A
    /// block of at least [`MIN_UNIT_WORDS`] different words that says
    /// [`MIN_LINE_CHARS`] characters needs the copies a loop takes; a lighter
    /// one (a line, or a line and a blank, of a log or a refrain) needs
    /// [`SINGLE_LINE_COPIES`]; one in fewer words (a bullet of one name)
    /// needs [`LIGHT_COPIES`]. (A paragraph that has a line of its own to
    /// count is found before this by its third copy; a run of blank lines is
    /// the blank-run shape.) The cut is at the block's second copy.
    fn short_block_loop(&self) -> Option<usize> {
        let end = self.lines.len();
        let same = |from: usize, period: usize| {
            (from..end - period).all(|at| self.lines[at].words == self.lines[at + period].words)
        };
        (1..=MAX_BLOCK_LINES.min(end)).find_map(|block| {
            // The line just ended has to be one the block already had.
            if end == block || self.lines[end - 1].words != self.lines[end - 1 - block].words {
                return None;
            }
            let last = &self.lines[end - block..];
            // A block that is a smaller one said again was tried at its size.
            if (1..block).any(|root| block.is_multiple_of(root) && same(end - block, root)) {
                return None;
            }
            let (chars, words) = size_of(last.iter().map(|line| line.words.as_str()));
            if words == 0 || last.iter().any(|line| line.words.starts_with('|')) {
                return None;
            }
            // A block with a line of fenced code in it (a fence marker is one,
            // whichever way the fence is open when this copy of it comes) is
            // fenced code, whole or in part: three identical short code blocks
            // in a row are not three copies of prose.
            let fenced = last.iter().any(|line| line.fenced);
            let needed = match (words < MIN_UNIT_WORDS, fenced) {
                (true, true) => LIGHT_COPIES_IN_FENCE,
                (true, false) => LIGHT_COPIES,
                (false, true) => COPIES_IN_FENCE,
                (false, false) if chars >= MIN_LINE_CHARS => COPIES,
                (false, false) => SINGLE_LINE_COPIES,
            };
            let first = end.checked_sub(needed * block)?;
            if !same(first, block) {
                return None;
            }
            self.loop_start(first, first + block, first + 2 * block)
        })
    }

    /// A line that has not ended, searched for a tail made of one unit said
    /// the copies a loop takes running: the loop that never breaks a line.
    /// Where the second copy began is where the reply is cut.
    fn search_line(&mut self) -> Option<usize> {
        let copies = if self.fence.is_some() || self.unsure {
            COPIES_IN_FENCE
        } else {
            UNBROKEN_COPIES
        };
        let len = self.line.len();
        // (A line of nothing but spaces has no first character: it is never
        // searched, however long, since a unit of it says nothing.)
        let first = self.line_first?;
        if self.in_call
            || self.fenced_call
            || self.line_opens_call
            || self.line_encoded
            || len < copies * MIN_LINE_CHARS
            || len < self.next_search
        {
            return None;
        }
        self.next_search = len + UNBROKEN_STEP;
        if matches!(first, '|' | '{' | '[' | '`' | '~') {
            return None;
        }
        let mut from = len.saturating_sub(UNBROKEN_WINDOW);
        while !self.line.is_char_boundary(from) {
            from += 1;
        }
        let window = &self.line[from..];
        let bytes = window.as_bytes();
        let end = bytes.len();
        // The last MIN_LINE_CHARS bytes, where they last appeared before.
        let mut needle = end - MIN_LINE_CHARS;
        while !window.is_char_boundary(needle) {
            needle += 1;
        }
        window[..needle]
            .rmatch_indices(&window[needle..])
            .take(MAX_CANDIDATES)
            .find_map(|(earlier, _)| {
                let period = needle - earlier;
                if period * copies > end {
                    return None;
                }
                // How far back the text keeps repeating with this period.
                let mut start = end - period;
                while start > 0 && bytes[start - 1] == bytes[start - 1 + period] {
                    start -= 1;
                }
                // (The run may have begun inside a multi-byte character whose
                // last bytes match another's: it begins at the next boundary.)
                while !window.is_char_boundary(start) {
                    start += 1;
                }
                if end - start < copies * period
                    || !is_substantial([&window[start..start + period]])
                {
                    return None;
                }
                // The smallest unit the run is made of.
                let unit = (1..=period)
                    .filter(|unit| period.is_multiple_of(*unit))
                    .find(|unit| {
                        window.is_char_boundary(start + unit)
                            && (start..end - unit).all(|at| bytes[at] == bytes[at + unit])
                    })
                    .unwrap_or(period);
                // The run may have begun a few characters early, where the text
                // before it happens to end as the unit does (a sentence's
                // full stop and space): the first copy then ends that much
                // short, so the cut takes in the stops and spaces after it.
                let mut cut = start + unit;
                let limit = start + 2 * unit;
                while cut < limit.min(end)
                    && matches!(bytes[cut], b' ' | b'\t' | b'.' | b'!' | b'?')
                {
                    cut += 1;
                }
                Some(self.line_at + from + cut)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARAGRAPH: &str = "The configuration file is read once at startup and never reloaded, so a change needs a restart.";
    const OTHER: &str =
        "A second paragraph, as long as the first, saying something quite different.";

    /// The reply, fed in pieces of `step` characters; where it became a loop.
    fn loops_at(reply: &str, step: usize) -> Option<usize> {
        let mut watch = RepeatWatch::default();
        let chars: Vec<char> = reply.chars().collect();
        chars
            .chunks(step)
            .find_map(|piece| watch.feed(&piece.iter().collect::<String>()))
    }

    /// The loop in the shape the 2026-10-04 session had: a paragraph said
    /// again and again after the reply had made its point.
    fn looping_reply() -> String {
        format!(
            "Here is the answer.\n\n{PARAGRAPH}\n\n{PARAGRAPH}\n\n{PARAGRAPH}\n\n{PARAGRAPH}\n\n"
        )
    }

    /// A paragraph said a third time, back to back, is a loop, and what is
    /// kept is the reply up to the second copy.
    #[test]
    fn a_paragraph_said_a_third_time_is_a_loop() {
        let reply = looping_reply();
        let keep = loops_at(&reply, reply.len()).expect("a loop");
        assert_eq!(
            &reply[..keep],
            format!("Here is the answer.\n\n{PARAGRAPH}\n\n")
        );
    }

    /// A reply that turns into nothing but newlines is a loop once the run
    /// reaches the limit, however it streams in, and what is kept ends where
    /// the run began (#780: 163,624 newlines, ten minutes, until the length
    /// limit).
    #[test]
    fn a_flood_of_newlines_is_a_loop() {
        let reply = format!("The answer is 42.{}", "\n".repeat(5_000));
        for step in [1, 3, 64, reply.len()] {
            let keep = loops_at(&reply, step).expect("a loop");
            assert_eq!(&reply[..keep], "The answer is 42.", "pieces of {step}");
        }
        // Mixed blank space counts the same; a reply of nothing keeps nothing.
        let spaces = " \t\n ".repeat(MAX_BLANK_RUN);
        assert_eq!(loops_at(&spaces, 7), Some(0));
    }

    /// Blank space that real text has is never a loop: blank lines between
    /// blocks, deep indentation, a run just under the limit, in a fence or
    /// out of one, and any amount inside a tool call written as text.
    #[test]
    fn blank_space_short_of_the_limit_or_in_a_call_is_not_a_loop() {
        let code = format!(
            "```rust\nfn main() {{{}let x = 1;\n}}\n```\n",
            format!("\n{}", " ".repeat(200)).repeat(5)
        );
        assert_eq!(loops_at(&code, 5), None);
        let under = format!("a{}b", "\n".repeat(MAX_BLANK_RUN - 1));
        assert_eq!(loops_at(&under, 11), None);
        let call = format!(
            "<function=write>\n<parameter=content>{}</parameter>\n</function>",
            " ".repeat(3 * MAX_BLANK_RUN)
        );
        assert_eq!(loops_at(&call, 13), None);
    }

    /// Where the pieces break does not change the verdict.
    #[test]
    fn the_verdict_does_not_depend_on_how_the_reply_is_cut_into_pieces() {
        let reply = looping_reply();
        let whole = loops_at(&reply, reply.len());
        assert!(whole.is_some());
        for step in [1, 2, 7, 64] {
            assert_eq!(loops_at(&reply, step), whole, "pieces of {step}");
        }
    }

    /// The model may quote itself once: two copies are not a loop.
    #[test]
    fn a_paragraph_said_twice_is_not_a_loop() {
        let reply = format!("{PARAGRAPH}\n\n{OTHER}\n\n{PARAGRAPH}\n\n");
        assert_eq!(loops_at(&reply, 5), None);
    }

    /// A line said three times in a reply is not a loop when the copies are
    /// not a block coming round: the same line in unfenced test output, a
    /// bullet shared by three entries. What stands between the copies is
    /// different each time, and none of it may be dropped.
    #[test]
    fn a_line_said_three_times_among_other_things_is_not_a_loop() {
        let reply = format!(
            "{PARAGRAPH}\n\nFirst, {OTHER}\n\n{PARAGRAPH}\n\nThen, a third thing, said at some length here.\n\n{PARAGRAPH}\n\nThat is all.\n\n"
        );
        assert_eq!(loops_at(&reply, 9), None);
    }

    /// The loop can be a pair of paragraphs; the kept text ends before the
    /// first one's second copy.
    #[test]
    fn two_paragraphs_said_again_and_again_are_a_loop() {
        let reply = format!("{PARAGRAPH}\n{OTHER}\n{PARAGRAPH}\n{OTHER}\n{PARAGRAPH}\n");
        let keep = loops_at(&reply, 9).expect("a loop");
        assert_eq!(&reply[..keep], format!("{PARAGRAPH}\n{OTHER}\n"));
    }

    /// A block that opens with a short line (a heading) is cut back to its
    /// heading, so the saved reply does not end on a heading with nothing
    /// under it.
    #[test]
    fn the_cut_takes_back_the_heading_the_block_opens_with() {
        let block = format!("## Summary\n{PARAGRAPH}\n");
        let reply = format!("Intro.\n\n{block}{block}{block}");
        let keep = loops_at(&reply, 13).expect("a loop");
        assert_eq!(&reply[..keep], format!("Intro.\n\n{block}"));
    }

    /// The same words with other spacing are the same line.
    #[test]
    fn spacing_does_not_hide_a_loop() {
        let spaced = PARAGRAPH.replace(' ', "   ");
        let reply = format!("{PARAGRAPH}\n  {spaced}  \n{PARAGRAPH}\n");
        assert!(loops_at(&reply, 3).is_some());
    }

    /// Short lines, code and tables repeat for good reasons.
    #[test]
    fn short_lines_code_and_tables_may_repeat() {
        let table_row = format!("| {PARAGRAPH} | {PARAGRAPH} |");
        let fenced = format!("```\n{PARAGRAPH}\n{PARAGRAPH}\n{PARAGRAPH}\n```\n");
        let reply = format!(
            "- one item\n- one item\n- one item\n- one item\n{table_row}\n{table_row}\n{table_row}\n{fenced}"
        );
        assert_eq!(loops_at(&reply, 4), None);
    }

    /// A tool call written as text carries a file's lines, which may repeat: the
    /// watch stands down for the rest of the stream once one opens.
    #[test]
    fn a_tool_call_written_as_text_is_not_watched() {
        let body = format!("{PARAGRAPH}\n").repeat(4);
        let reply = format!(
            "Writing it.\n<function=write_file>\n<parameter=content>\n{body}</parameter>\n</function>\n"
        );
        assert_eq!(loops_at(&reply, 7), None);
        let call = reply.replace("<function=write_file>", "<tool_call>");
        assert_eq!(loops_at(&call, 7), None);
    }

    /// Mentioning a call's opener (in inline code, or in a fenced example) is
    /// not opening one: the watch stays on, and a loop after it is cut.
    #[test]
    fn a_mention_of_a_tool_call_opener_does_not_stand_the_watch_down() {
        let mention = "Models sometimes write `<function=write_file>` or `<tool_call>` as text.\n";
        let fenced = "```\n<function=write_file>\n</function>\n```\n";
        let looping = format!("{PARAGRAPH}\n").repeat(4);
        for before in [mention.to_string(), fenced.to_string()] {
            let reply = format!("{before}{looping}");
            assert!(loops_at(&reply, 7).is_some(), "{before:?}");
        }
    }

    /// A line that is not ended yet is not counted: a loop shows once it has
    /// lines.
    #[test]
    fn a_line_still_streaming_is_not_counted() {
        let reply = format!("{PARAGRAPH}\n{PARAGRAPH}\n{PARAGRAPH}");
        assert_eq!(loops_at(&reply, 11), None);
    }

    /// A guard, not a fit: nothing the repository itself says in markdown (its
    /// docs, the crates' folders and the files at its top) is a loop, so a change
    /// to the rule that cuts real prose fails here. The loop fixtures are
    /// `.txt`, so they are not among the files.
    #[test]
    fn the_repositorys_own_prose_is_never_a_loop() {
        fn markdown(dir: &std::path::Path, deep: bool, found: &mut Vec<std::path::PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if deep {
                        markdown(&path, true, found);
                    }
                } else if path.extension().is_some_and(|ext| ext == "md") {
                    found.push(path);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files = Vec::new();
        markdown(&root, false, &mut files);
        for dir in ["docs", "sdk", "clients", "capabilities", "examples"] {
            markdown(&root.join(dir), true, &mut files);
        }
        assert!(
            files.len() > 10,
            "found the repository's markdown: {files:?}"
        );
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            assert_eq!(loops_at(&text, 61), None, "{}", file.display());
        }
    }

    // The loop shapes of #321. The fixtures used here, in
    // `tests/looping_replies/`, are written by hand to the shapes the ticket
    // names, in the voice of a weak local model. The one recorded reply (a
    // real one, kept on 2026-10-08) is a shape the watch does not read; it is
    // pinned as a blind spot in `tests/recorded_loop.rs`.
    const UNBROKEN: &str = include_str!("tests/looping_replies/unbroken_line.txt");
    const SHORT_LINES: &str = include_str!("tests/looping_replies/short_lines.txt");
    const FENCED_BLOCK: &str = include_str!("tests/looping_replies/fenced_block.txt");
    const STRADDLE: &str = include_str!("tests/looping_replies/straddle.txt");
    const FENCED_CALL: &str = include_str!("tests/looping_replies/fenced_call.txt");

    /// The reply is a loop whatever the size of the pieces it arrives in, and
    /// what is kept is the same: returns it.
    fn kept_of(reply: &str) -> &str {
        let whole = loops_at(reply, reply.len()).expect("a loop");
        for step in [1, 5, 16, 17, 64] {
            assert_eq!(loops_at(reply, step), Some(whole), "pieces of {step}");
        }
        &reply[..whole]
    }

    /// One line that never ends, whose sentence comes round again and again, is
    /// a loop; what is kept is the reply with the sentence once.
    #[test]
    fn a_sentence_said_again_and_again_on_one_line_is_a_loop() {
        assert!(!UNBROKEN.trim_end().contains("\n\n\n"));
        assert_eq!(
            UNBROKEN.matches('\n').count(),
            2,
            "one line after the intro"
        );
        let kept = kept_of(UNBROKEN);
        let sentence = "The retry budget is read from the session settings when a turn starts, so changing it mid-turn has no effect until the next one. ";
        assert_eq!(kept.matches(sentence.trim_end()).count(), 1, "{kept}");
        assert!(kept.ends_with(sentence), "{kept}");
        assert!(kept.starts_with("The setting lives in the session state"));
    }

    /// What looks like such a loop and is not is left alone.
    #[test]
    fn a_long_line_that_only_looks_repetitive_is_not_a_loop() {
        let sentence = "The retry budget is read from the session settings when a turn starts, so changing it mid-turn has no effect until the next one. ";
        let numbered = (0..30)
            .map(|n| format!("Item {n} is processed by the worker pool in the order it arrived. "))
            .collect::<Vec<_>>()
            .concat();
        for (what, reply) in [
            ("twice", format!("{sentence}{sentence}")),
            ("a rule", "=".repeat(600)),
            ("one word", "ab ".repeat(200)),
            ("a few words", "0000 0000 ffff ffff ".repeat(30)),
            ("a table row", format!("| {} |", sentence.repeat(4))),
            (
                "a JSON array",
                format!(
                    "[{}]",
                    r#"{{"name": "the same record, repeated here as it was", "kind": "plain"}}, "#
                        .repeat(8)
                ),
            ),
            ("numbered items", numbered),
            ("a fence line", format!("```{}", sentence.repeat(4))),
            (
                "a call",
                format!("<function=write_file>{}", sentence.repeat(5)),
            ),
        ] {
            assert_eq!(loops_at(&reply, 16), None, "{what}");
        }
    }

    /// A tool call written as JSON text carries its file as one line of
    /// escaped text, whose repeated lines are the file's: not a loop. Nor is
    /// the same text in a JSON fence.
    #[test]
    fn a_json_tool_call_with_a_repeated_body_is_not_a_loop() {
        let card = r#"<div class=\"card\"><h2>Title of the card</h2><p>Some words to fill it out.</p></div>\n"#;
        let call = format!(
            r#"{{"name": "write_file", "arguments": {{"path": "a.html", "content": "{}"}}}}"#,
            card.repeat(8)
        );
        assert_eq!(loops_at(&call, 16), None, "bare");
        assert_eq!(
            loops_at(&format!("```json\n{call}\n```\n"), 16),
            None,
            "fenced"
        );
        assert_eq!(
            loops_at(&format!("Writing it:\n\n{}", card.repeat(8)), 16),
            None,
            "an escape in the line"
        );
    }

    /// An unended line needs five copies of its unit to be a loop, fifty in a
    /// fenced block, and it is found whichever bytes the unit starts with.
    #[test]
    fn an_unended_line_needs_more_copies_than_lines_do() {
        let sentence = "The retry budget is read from the session settings when a turn starts, so changing it mid-turn has no effect. ";
        let said = |copies: usize| format!("{}The retry budget", sentence.repeat(copies));
        assert_eq!(loops_at(&said(4), 16), None);
        assert!(loops_at(&said(5), 16).is_some());
        let fenced = |copies: usize| format!("```\n{}", said(copies));
        assert_eq!(loops_at(&fenced(49), 16), None);
        assert!(loops_at(&fenced(50), 16).is_some());
    }

    /// A unit that begins with a character whose last byte is also the last
    /// byte of the character before the run is still found, and cut on a
    /// character boundary.
    #[test]
    fn a_loop_after_a_character_that_shares_a_byte_is_found() {
        let unit = "¡Cuidado, el valor se lee una sola vez al arrancar el servicio y no se vuelve a leer nunca¡";
        let reply = format!("á{}", unit.repeat(6));
        let kept = kept_of(&reply);
        assert_eq!(kept, format!("á{unit}"));
    }

    /// A short unit said many times is cut back to one copy of it, not to the
    /// several that make up the 60 characters a unit needs.
    #[test]
    fn a_short_unit_is_cut_back_to_one_copy() {
        let unit = "The quick brown fox jumps over. ";
        let reply = format!("Intro. {}", unit.repeat(40));
        let kept = kept_of(&reply);
        assert_eq!(kept, format!("Intro. {unit}"));
        let line = "The quick brown fox jumps over.\n";
        let lines = format!("Intro.\n{}", line.repeat(40));
        assert_eq!(kept_of(&lines), format!("Intro.\n{line}"));
    }

    /// One short line said again and again takes twelve copies to be a loop
    /// (a log line, a refrain, a list the person asked for), fifty in a
    /// fenced block.
    #[test]
    fn one_short_line_needs_many_copies() {
        let line = "WARN retrying connection to the database in 5 seconds\n";
        let said = |copies: usize| format!("Intro.\n{}", line.repeat(copies));
        assert_eq!(loops_at(&said(11), 7), None);
        assert!(loops_at(&said(12), 7).is_some());
        let fenced = |copies: usize| format!("```\n{}", line.repeat(copies));
        assert_eq!(loops_at(&fenced(49), 7), None);
        assert!(loops_at(&fenced(50), 7).is_some());
    }

    /// Short lines that together make a block, said again and again, are a
    /// loop; the kept reply has the block once.
    #[test]
    fn a_block_of_short_lines_said_again_and_again_is_a_loop() {
        let block = "Let me check the lockfile first.\nThe versions there may not match the manifest.\nThen I will run the build again and compare.\n";
        assert!(block.lines().all(|line| line.len() < MIN_LINE_CHARS));
        let kept = kept_of(SHORT_LINES);
        assert_eq!(
            kept,
            format!("I looked into why the build fails on a clean checkout.\n\n{block}")
        );
    }

    /// Short lines that repeat for good reasons are left alone: a list, a
    /// block that says too little, a block that comes round only twice, a
    /// block with something else between its copies, a table.
    #[test]
    fn short_lines_that_only_look_repetitive_are_not_a_loop() {
        let block = "Let me check the lockfile first.\nThe versions there may not match the manifest.\nThen I will run the build again and compare.\n";
        let list = "- one item\n".repeat(30);
        let small = "Yes.\nNo.\nMaybe so.\n".repeat(10);
        let twice = format!("Intro.\n\n{block}{block}Done.\n");
        let apart = format!("{block}First, a note.\n{block}Second, a note.\n{block}Last.\n");
        let table = "| a | b |\n| the first cell here | the second cell here |\n".repeat(6);
        // Twelve lines make sixty characters, and three of them are too many
        // for a block.
        let words = "- item a\n- item b\n- item c\n".repeat(8);
        for (what, reply) in [
            ("a list", list),
            ("a small block", small),
            ("twice", twice),
            ("apart", apart),
            ("a table", table),
            ("a block too long to be one", words),
        ] {
            assert_eq!(loops_at(&reply, 7), None, "{what}");
        }
    }

    /// A block of lines in a fenced block comes round: a loop once it has
    /// done so fifty times, and what is kept is the reply with it once.
    #[test]
    fn a_block_inside_a_fence_said_fifty_times_is_a_loop() {
        let block = "    let table: Table = toml::from_str(&text)?;\n    validate(&table)?;\n    log::debug!(\"loaded the table from {}\", path.display());\n";
        let kept = kept_of(FENCED_BLOCK);
        assert!(kept.ends_with(block), "{kept}");
        assert_eq!(kept.matches("validate(&table)").count(), 1, "{kept}");
        // Forty-nine copies of it are a fixture, not a loop.
        let fixture = format!("```\n{}", block.repeat(49));
        assert_eq!(loops_at(&fixture, 9), None);
    }

    /// Placeholder markup, a fixture of identical records and a quoted
    /// traceback repeat inside a fence for good reasons, and a log line or a
    /// line and a blank repeats outside one; none is a loop at the count a
    /// block of prose is.
    #[test]
    fn repeats_that_only_look_like_loops_are_left_alone() {
        let card = "<div class=\"card\">\n  <h2>Title of the card</h2>\n  <p>Some words to fill the card out.</p>\n  <a href=\"#\">Read more about it</a>\n</div>\n";
        let html = format!("```html\n{}```\n", card.repeat(9));
        let trace = "Traceback (most recent call last):\n  File \"app.py\", line 12, in main\n    run(config)\n  File \"app.py\", line 7, in run\n    raise ValueError(\"bad config\")\nValueError: bad config\n";
        let quoted = format!("```\n{}```\n", trace.repeat(6));
        let wait = "Waiting for postgres...\npostgres:5432 - no response\n".repeat(6);
        let retry = "Retrying the connection to the server now.\n\n".repeat(6);
        // Spaces are not a block coming round; a run of them long enough is
        // the blank-run shape, tested on its own.
        let spaces = " ".repeat(MAX_BLANK_RUN - 1);
        for (what, reply) in [
            ("cards", html),
            ("a traceback", quoted),
            ("a two-line log", wait),
            ("a line and a blank", retry),
            ("a line of spaces", spaces),
        ] {
            assert_eq!(loops_at(&reply, 11), None, "{what}");
        }
        // The same lines, twelve times, are a loop outside a fence.
        let wait = "Waiting for postgres...\npostgres:5432 - no response\n";
        assert!(loops_at(&wait.repeat(12), 11).is_some());
        let retry = "Retrying the connection to the server now.\n\n";
        assert!(loops_at(&retry.repeat(12), 11).is_some());
    }

    /// A fence may open on a list item's line; read otherwise, its closing
    /// marker would open one and the reply after it would be read inside out
    /// (the requested log below, cut through the code block it is in).
    #[test]
    fn a_fence_opened_on_a_list_item_is_a_fence() {
        let log = "connection refused, retrying in five seconds now\n".repeat(30);
        for item in ["1. ```sh", "- ```sh", "  2) ~~~", "* - ```"] {
            let close = if item.contains('~') { "~~~" } else { "```" };
            let reply = format!(
                "{item}\n   docker compose up\n   {close}\n\nThe output:\n\n```\n{log}```\n\nThe database never came up.\n"
            );
            assert_eq!(loops_at(&reply, 7), None, "{item}");
        }
        // A rule, a bold run or a number are not list items.
        assert_eq!(without_containers("---", true), ("---", false));
        assert_eq!(
            without_containers("**bold** ```x", true),
            ("**bold** ```x", false)
        );
        assert_eq!(without_containers("2024. ```x", true), ("```x", false));
        assert_eq!(
            without_containers("1234567890. ```", true),
            ("1234567890. ```", false)
        );
        // A bullet or number needs its digits and a space after it.
        assert_eq!(without_containers(". ```", true), (". ```", false));
        assert_eq!(without_containers(") ```", true), (") ```", false));
        assert_eq!(without_containers("-```", true), ("-```", false));
    }

    /// A block with a line of prose long enough to count is found by that
    /// line at three copies, a code block in it or not.
    #[test]
    fn a_loop_of_prose_and_a_code_block_is_cut_at_three_copies() {
        let block = format!("{PARAGRAPH}\n```sh\ncargo build\n```\n");
        assert!(loops_at(&block.repeat(3), 7).is_some());
        assert_eq!(loops_at(&block.repeat(2), 7), None);
    }

    /// A list marker or a quote mark opens a fence, but a content line of an
    /// open fence is not read as one: markdown or a diff shown in a fence has
    /// lines such as `- ``` ` that must not close it.
    #[test]
    fn a_container_marker_in_an_open_fence_is_content() {
        let wait = "Waiting for the database to be ready to accept connections on port 5432\n";
        let diff = format!(
            "Here is the change:\n\n```diff\n 1. Start the stack:\n \n-   ```\n{}-   ```\n```\n\nThat tags the log block as text.\n",
            wait.repeat(20)
        );
        let shown = format!("```markdown\n- ```\n{}```\n\nDone.\n", wait.repeat(20));
        // A quoted fence is a fence, closed by a quoted marker.
        let quote = format!(
            "> ```\n{}> ```\n\nThe database never came up.\n",
            wait.repeat(30).replace("Waiting", "> Waiting")
        );
        for (what, reply) in [("a diff", diff), ("markdown", shown), ("a quote", quote)] {
            for step in [7, 1_000] {
                assert_eq!(loops_at(&reply, step), None, "{what}, pieces of {step}");
            }
            // The fence is closed where it should be: a loop after it is cut.
            let looping = format!("{PARAGRAPH}\n").repeat(4);
            let closed = format!("{reply}\n{looping}");
            assert!(loops_at(&closed, 7).is_some(), "{what}, closed");
        }
    }

    /// A unit with one fence marker (an odd number of them) opens the fence
    /// one copy and closes it the next; it takes the copies of a fence every
    /// time, not every other.
    #[test]
    fn a_unit_with_one_fence_marker_takes_the_copies_of_a_fence_every_time() {
        let unit = "Let me try a different approach to this.\n```\n";
        let said = |copies: usize| format!("Intro.\n{}", unit.repeat(copies));
        for copies in [12, 13, 49] {
            assert_eq!(loops_at(&said(copies), 7), None, "{copies} copies");
        }
        assert!(loops_at(&said(50), 7).is_some());
    }

    const WAIT: &str = "Waiting for the database to be ready to accept connections on port 5432\n";

    /// A continuation told to go on may restart the code block it was in, or
    /// close it: a bare marker on its first line is read as a reopening, and
    /// since it may be a close, everything after it takes the copies of a fence
    /// (a long requested log is what meets the length limit).
    #[test]
    fn a_continuation_that_reopens_the_fence_does_not_close_it() {
        let prior = format!("Here is the full log:\n\n```\n{}", WAIT.repeat(30));
        let rest = format!(
            "```\n{}```\n\nThe database never came up.\n",
            WAIT.repeat(15)
        );
        let mut watch = RepeatWatch::after(&prior);
        assert_eq!(watch.feed(&rest), None);
        // Which it was is not known, so a loop after it takes fifty copies.
        let looping = format!("{PARAGRAPH}\n");
        assert_eq!(watch.feed(&looping.repeat(4)), None);
        assert!(watch.feed(&looping.repeat(60)).is_some());
        // Blank lines before the marker do not make it a closer either, and a
        // continuation that goes on with the log has no marker to read.
        let mut blank = RepeatWatch::after(&prior);
        assert_eq!(blank.feed(&format!("\n{rest}")), None);
        let mut plain = RepeatWatch::after(&prior);
        assert_eq!(plain.feed(&WAIT.repeat(15)), None);
        // A marker that is not the continuation's first line closes the fence.
        let mut later = RepeatWatch::after(&prior);
        assert!(later
            .feed(&format!("{WAIT}```\n{}", WAIT.repeat(14)))
            .is_some());
    }

    /// A quoted fence ends where the quote does, and a tool call's closing tag
    /// with the fence glued to it closes its fence: the log after either is
    /// fenced code of its own, not prose.
    #[test]
    fn a_fence_that_ends_with_its_quote_or_its_glued_call_is_closed() {
        let log = format!("```\n{}```\n\nDone.\n", WAIT.repeat(30));
        let quote =
            format!("You wrote:\n\n> ```\n> error: the build failed\n\nThe output:\n\n{log}");
        let call = format!(
            "```\n<tool_call>\n{{\"name\": \"bash\"}}\n</tool_call>```\n\nOutput:\n\n{log}"
        );
        for (what, reply) in [("a quote", quote), ("a glued call", call)] {
            assert_eq!(loops_at(&reply, 7), None, "{what}");
        }
    }

    /// Inline code at the start of a line is prose: a loop of such a line is
    /// cut at three copies.
    #[test]
    fn a_line_that_starts_with_inline_code_is_prose() {
        let line =
            "```cargo test``` fails again, so I will rerun it with more logging enabled now.\n";
        assert!(loops_at(&line.repeat(3), 7).is_some());
    }

    /// The other reading of a continuation'"'"'s first bare marker: it closes the
    /// fence the carried text ended in, and the model goes on to a fence of its
    /// own, a log. Read as a reopening it would turn every later marker inside
    /// out and cut that log; the rest of the stream is not read as prose.
    #[test]
    fn a_continuation_that_closes_the_fence_and_opens_another_is_not_cut() {
        let prior = "Here is the script:\n\n```sh\n#!/bin/sh\nset -eu\ndocker compose up -d db\n";
        let rest = format!(
            "```\n\nRun it and you will see:\n\n```\n{}```\n\nThe database never came up.\n",
            WAIT.repeat(30)
        );
        let mut watch = RepeatWatch::after(prior);
        assert_eq!(watch.feed(&rest), None);
    }

    /// The marker a continuation starts with may complete one the carried text
    /// ended in the middle of, and the carried text may end in spaces.
    #[test]
    fn a_continuation_marker_is_read_as_a_marker_only_at_the_start_of_a_line() {
        let looping = format!("{PARAGRAPH}\n").repeat(4);
        // The marker is split by the length limit: it closes the fence.
        let prior = format!("Log:\n\n```\n{}``", WAIT.repeat(3));
        let mut split = RepeatWatch::after(&prior);
        assert!(split.feed(&format!("`\n\nThen:\n{looping}")).is_some());
        // The carried text ends in spaces: the line is still blank.
        let prior = format!("Here is the full log:\n\n```\n{}  ", WAIT.repeat(30));
        let mut spaced = RepeatWatch::after(&prior);
        let rest = format!(
            "```\n{}```\n\nThe database never came up.\n",
            WAIT.repeat(15)
        );
        assert_eq!(spaced.feed(&rest), None);
    }

    /// A quoted fence ends where its quote does, text or a blank line; a bare
    /// marker is read as its close. A bullet that mentions fences opens none.
    #[test]
    fn a_fence_that_ends_with_its_quote_or_its_item_is_not_left_open() {
        let log = format!("```\n{}```\n\nDone.\n", WAIT.repeat(30));
        let quote = format!("> ```\n> error: the build failed\nThe output:\n{log}");
        let item =
            format!("- ``` starts a code block in markdown.\n- ~~~ also does.\n\nHere:\n\n{log}");
        for (what, reply) in [("a quote with text after", quote), ("bullets", item)] {
            assert_eq!(loops_at(&reply, 7), None, "{what}");
        }
        // A quoted fence sloppily closed by a bare marker, and quoted content
        // that has a list marker and a marker in it.
        let sloppy = format!(
            "> ```\n> x y z\n```\n\n{}",
            format!("{PARAGRAPH}\n").repeat(4)
        );
        assert!(loops_at(&sloppy, 7).is_some());
        let content = format!(
            "> ```\n> - ```\n{}> ```\n\nDone.\n",
            WAIT.repeat(30).replace("Waiting", "> Waiting")
        );
        assert_eq!(loops_at(&content, 7), None);
    }

    /// The fence that held a call is closed by a closing tag with a run of its
    /// own length glued to it, not a shorter one; a quoted fence holding a call
    /// is not ended by a blank line in it.
    #[test]
    fn a_fence_that_held_a_call_is_closed_by_a_run_as_long_as_its_own() {
        let looping = format!("{PARAGRAPH}\n").repeat(4);
        let shorter = format!("````\n<tool_call>\n{{}}\n</tool_call>```\n\n{looping}");
        assert_eq!(
            loops_at(&shorter, 7),
            None,
            "a shorter run does not close it"
        );
        let equal = shorter.replace("</tool_call>```", "</tool_call>````");
        assert!(loops_at(&equal, 7).is_some(), "an equal one does");
        let quoted = format!("> ```\n> <tool_call>\n\n> </tool_call>\n> ```\n\n{looping}");
        assert!(loops_at(&quoted, 7).is_some());
    }

    /// The length limit falls anywhere, a log line's end as likely as its
    /// start: a continuation that restarts the fence on its next line is read
    /// the same whether the carried text ended on a line or in the middle of
    /// one (and whether the continuation adds to that line or only ends it).
    #[test]
    fn a_continuation_that_restarts_the_fence_after_a_partial_line_is_not_cut() {
        let head = "Here is the full log:\n\n```\n";
        let tail = format!(
            "```\n{}```\n\nThe database never came up.\n",
            WAIT.repeat(15)
        );
        let whole = format!("{head}{}", WAIT.repeat(30));
        // Cut before the newline of the last line; the continuation only ends it.
        let prior = whole.strip_suffix('\n').unwrap();
        let mut ends = RepeatWatch::after(prior);
        assert_eq!(ends.feed(&format!("\n{tail}")), None, "ends the line");
        // Cut inside the last line; the continuation finishes it.
        let (prior, finish) = whole.split_at(whole.len() - 12);
        let mut finishes = RepeatWatch::after(prior);
        assert_eq!(
            finishes.feed(&format!("{finish}{tail}")),
            None,
            "finishes it"
        );
        // The same, a line of the log between the carried text and the marker
        // is the model going on with the log, and the marker closes the fence.
        let mut goes_on = RepeatWatch::after(prior);
        let more = format!("{finish}{WAIT}{tail}");
        assert!(goes_on.feed(&more).is_some(), "a line in between");
    }

    /// Once a continuation'"'"'s first marker could have been a close, the rest of
    /// the stream is not read as prose in or out of a fence: not a loop of
    /// copies of a unit on one unended line either.
    #[test]
    fn after_an_ambiguous_marker_an_unended_line_takes_a_fences_copies() {
        let sentence = "The retry budget is read from the session settings when a turn starts, so changing it mid-turn has no effect. ";
        let mut watch = RepeatWatch::after("```sh\nrun it\n");
        assert_eq!(watch.feed("```\n\nThe log:\n\n```\n"), None);
        assert_eq!(watch.feed(&sentence.repeat(10)), None);
        let mut plain = RepeatWatch::after("Intro.\n");
        assert!(plain.feed(&sentence.repeat(10)).is_some());
    }

    /// A quoted fence whose info string has a space opens: only a list item's
    /// line that says prose after its marker does not.
    #[test]
    fn a_quoted_fence_with_an_info_string_of_two_words_is_a_fence() {
        let quote = format!(
            "> ```text title=run.log\n{}> ```\n\nDone.\n",
            WAIT.repeat(30).replace("Waiting", "> Waiting")
        );
        assert_eq!(loops_at(&quote, 7), None);
    }

    /// A tool call written as text inside a fence carries a file's lines,
    /// which may repeat, and fences of its own: the fenced block is not
    /// watched until it closes after the call has, and the watch is back then.
    #[test]
    fn a_tool_call_written_in_a_fence_is_not_watched() {
        assert_eq!(FENCED_CALL.matches("Remember to bump").count(), 56);
        // Outside the stand-down the repeated lines are a loop (fifty-six
        // two-line copies in a fence), and the fixture holds fences that
        // would end it early.
        let body = FENCED_CALL
            .split("</parameter>\n</function>")
            .next()
            .unwrap();
        assert!(loops_at(
            &format!("```\n{}", &body[body.find("Remember").unwrap()..]),
            7
        )
        .is_some());
        assert_eq!(loops_at(FENCED_CALL, 7), None);
        let looping = format!("{PARAGRAPH}\n").repeat(4);
        let after = format!("{FENCED_CALL}{looping}");
        assert!(loops_at(&after, 7).is_some(), "the watch is back");
    }

    // The false positives of the review of #337: a cut that is wrong costs a
    // legitimate reply (inside a fence, the rest of it), so each is pinned.

    /// A fence closes only on a bare marker of its own character and at least
    /// its own length: a `~~~` block holds a backtick fence, a four-backtick
    /// block a three-backtick one, and what is said three times inside is
    /// still inside.
    #[test]
    fn a_fence_is_closed_only_by_its_own_kind_of_marker() {
        let tilde = format!("~~~\n```\n{PARAGRAPH}\n{PARAGRAPH}\n{PARAGRAPH}\n~~~\n");
        let longer = format!(
            "````markdown\n```rust\nfn a() {{}}\n```\n{PARAGRAPH}\n{PARAGRAPH}\n{PARAGRAPH}\n````\n"
        );
        let nested = format!("~~~\n```\nx\n```\n{PARAGRAPH}\n{PARAGRAPH}\n{PARAGRAPH}\n~~~\n");
        for (what, reply) in [
            ("a backtick marker in a tilde fence", tilde),
            ("a three-backtick block in a four-backtick fence", longer),
            ("a block closed inside a tilde fence", nested),
        ] {
            assert_eq!(loops_at(&reply, 7), None, "{what}");
        }
        // The reply goes on after the fence closes, and is read right: a loop
        // after it is a loop, and so is one after a longer closing marker.
        let looping = format!("{PARAGRAPH}\n").repeat(4);
        for (what, fence) in [
            ("tilde", "~~~\n```\nx\n```\n~~~\n"),
            ("longer", "````markdown\n```rust\nx\n```\n`````\n"),
        ] {
            let reply = format!("{fence}{looping}");
            assert!(loops_at(&reply, 7).is_some(), "{what}");
        }
    }

    /// A marker with an info string is content of the open fence; it does
    /// not close it.
    #[test]
    fn a_marker_with_an_info_string_does_not_close_a_fence() {
        let reply = format!("```\n```rust\n{PARAGRAPH}\n{PARAGRAPH}\n{PARAGRAPH}\n```\n");
        assert_eq!(loops_at(&reply, 7), None);
    }

    /// Backticks that open and close on one line are inline code, not a fence
    /// that would hide a loop after it.
    #[test]
    fn inline_code_at_the_start_of_a_line_does_not_open_a_fence() {
        let looping = format!("{PARAGRAPH}\n").repeat(4);
        let reply = format!("```inline``` is how it is written.\n{looping}");
        assert!(loops_at(&reply, 7).is_some());
    }

    /// Output the person asked for repeats a line for good reasons, and the
    /// analysis after it must not be lost to a cut inside the fence.
    #[test]
    fn a_requested_log_or_list_in_a_fence_is_not_cut() {
        let wait = "Waiting for the database to be ready to accept connections on port 5432\n";
        let log = format!(
            "Here is the output:\n\n```\n{}```\n\nThe database never came up.\n",
            wait.repeat(30)
        );
        let entry = "    \"Lorem ipsum dolor sit amet, consectetur\",\n";
        let list = format!(
            "```python\nWORDS = [\n{}]\n```\n\nThat is thirty entries.\n",
            entry.repeat(30)
        );
        for (what, reply) in [("a log", log), ("a list", list)] {
            for step in [7, 1_000] {
                assert_eq!(loops_at(&reply, step), None, "{what}, pieces of {step}");
            }
        }
    }

    /// The start of session 1ead766d's looping thought, as the trace kept it.
    const FISHY: &str = "Let me think about what \"fishy\" patterns to look for:\n\
        - `eval`, `eval_command`, `eval_string`\n- `Command::new` with shell\n\
        - `unsafe` blocks\n- `process::Command`\n- `system()`\n";

    /// Session 1ead766d's model thought ``- `eval` `` again and again until
    /// the length limit: one name is too few words for a block of prose, but
    /// a hundred copies back to back are a loop, and what is kept has the
    /// bullet once. Two such bullets taking turns are one block.
    #[test]
    fn a_bullet_of_one_name_said_a_hundred_times_is_a_loop() {
        let looped = format!("{FISHY}{}", "- `eval`\n".repeat(2_000));
        assert_eq!(kept_of(&looped), format!("{FISHY}- `eval`\n"));
        let said = |unit: &str, copies: usize| format!("{FISHY}{}", unit.repeat(copies));
        for unit in ["- `eval`\n", "- `eval`\n- `exec`\n", "}\n", "---\n\n"] {
            assert_eq!(loops_at(&said(unit, LIGHT_COPIES - 1), 7), None, "{unit:?}");
            assert!(loops_at(&said(unit, LIGHT_COPIES), 7).is_some(), "{unit:?}");
        }
        // A fixture's row in a fence takes a thousand.
        let fixture = |copies: usize| {
            format!(
                "```rust\nconst ZEROS: [u8; 512] = [\n{}",
                "    0,\n".repeat(copies)
            )
        };
        assert_eq!(loops_at(&fixture(LIGHT_COPIES_IN_FENCE - 1), 7), None);
        assert!(loops_at(&fixture(LIGHT_COPIES_IN_FENCE), 7).is_some());
    }

    /// Light lines that repeat for good reasons are left alone: a table of
    /// empty rows, the braces that close deeply nested code (in a fence or
    /// not), a test run's output for many crates, a list of one item asked
    /// for thirty times, a lookup table of zeros (512 of them one to a line).
    #[test]
    fn light_lines_that_repeat_for_good_reasons_are_not_a_loop() {
        let table = format!("| Day | Hours |\n|---|---|\n{}", "|  |  |\n".repeat(300));
        use std::fmt::Write as _;
        let mut closing = String::new();
        for depth in (0..80).rev() {
            let _ = writeln!(closing, "{}}}", "    ".repeat(depth));
        }
        let fenced_closing = format!("```rust\n{closing}```\n");
        let mut crates = String::new();
        for n in 0..150 {
            let _ = write!(
                crates,
                "     Running unittests src/lib.rs (target/debug/deps/crate_{n}-0123abcd)\n\n\
                 running 0 tests\n\n\
                 test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n\n"
            );
        }
        let fenced_crates = format!("```\n{crates}```\n");
        let dots = format!("```\n{}```\n", ".\n".repeat(400));
        let refrain = "- one item\n".repeat(LIGHT_COPIES - 1);
        let zeros = format!(
            "```\n{}```\n",
            "0 0 0 0\n".repeat(LIGHT_COPIES_IN_FENCE - 1)
        );
        // A lookup table of 512 entries, one to a line.
        let table_512 = format!(
            "```rust\nconst ZEROS: [u8; 512] = [\n{}];\n```\n",
            "    0,\n".repeat(512)
        );
        for (what, reply) in [
            ("a table of empty rows", table),
            ("closing braces", closing),
            ("closing braces in a fence", fenced_closing),
            ("a test run", crates),
            ("a test run in a fence", fenced_crates),
            ("dots in a fence", dots),
            ("a refrain", refrain),
            ("zeros in a fence", zeros),
            ("a table of 512 zeros, one to a line", table_512),
        ] {
            assert_eq!(loops_at(&reply, 7), None, "{what}");
        }
    }

    /// A block that repeats one short line says no more than that line, so
    /// the copies it takes are those of a light block, not of a loop.
    #[test]
    fn a_block_that_repeats_a_short_line_is_sized_by_its_different_lines() {
        let line = "Retrying the connection to the server.\n";
        let block = format!("{line}{line}\n");
        let said = |copies: usize| format!("Intro.\n{}", block.repeat(copies));
        assert_eq!(loops_at(&said(3), 7), None);
        assert_eq!(loops_at(&said(11), 7), None);
        assert!(loops_at(&said(12), 7).is_some());
    }

    /// The same code block three times running (a snippet shown for three
    /// shells, a command in three steps) is not a loop: the fence's own
    /// lines at the block's edges do not make it prose.
    #[test]
    fn identical_short_code_blocks_in_a_row_are_not_a_loop() {
        let block =
            "```sh\ncargo build --release --all-features\ncargo test --workspace --no-fail-fast\n```\n\n";
        let said = |copies: usize| format!("Run these:\n\n{}", block.repeat(copies));
        for copies in [3, 12, 49] {
            assert_eq!(loops_at(&said(copies), 7), None, "{copies} copies");
        }
        let fifty = said(50);
        let kept = kept_of(&fifty);
        assert_eq!(kept.matches("cargo build").count(), 1, "{kept}");
        assert!(kept.ends_with("```\n"), "{kept}");
    }

    /// A line of nothing but spaces is not even searched for a unit (its unit
    /// says nothing, and a long one would cost a search every few bytes); a
    /// run of it long enough is cut by the blank-run rule instead, which
    /// costs nothing to keep.
    #[test]
    fn a_line_of_spaces_is_never_searched() {
        let mut watch = RepeatWatch::default();
        for _ in 0..10 {
            assert_eq!(watch.feed(&" ".repeat(MAX_BLANK_RUN / 10)), None);
        }
        assert_eq!(watch.next_search, 0, "no search was made");
        assert_eq!(
            watch.feed(&" ".repeat(MAX_BLANK_RUN)),
            Some(0),
            "the run is cut"
        );
        // The same length of text is searched.
        let mut text = RepeatWatch::default();
        assert_eq!(text.feed(&"ab ".repeat(2_000)), None);
        assert!(text.next_search > 0);
    }

    /// A loop whose copies straddle a length-limit continuation is seen by a
    /// watch primed with the text before it, and the cut falls where it would
    /// have in one stream.
    #[test]
    fn copies_that_straddle_a_continuation_are_one_loop() {
        let copy = "Entries are evicted in the order they were written, oldest first, once the cache is full.\n\n";
        let two = STRADDLE.find(copy).expect("a copy") + 2 * copy.len();
        let (prior, rest) = STRADDLE.split_at(two);
        let whole = loops_at(STRADDLE, STRADDLE.len()).expect("a loop in one stream");
        let mut watch = RepeatWatch::after(prior);
        let keep = watch.feed(rest).expect("a loop across the two");
        assert_eq!(keep, whole);
        assert!(keep < prior.len(), "it began in the earlier text");
        assert_eq!(&STRADDLE[..keep].matches(copy.trim_end()).count(), &1);
        // Unprimed, the continuation's first copy is the first the watch sees.
        let mut cold = RepeatWatch::default();
        assert_eq!(cold.feed(&rest[..copy.len()]), None);
    }

    /// Text before a continuation that is not a block coming round with the
    /// continuation is not a loop.
    #[test]
    fn a_continuation_that_does_not_repeat_the_text_before_it_is_not_a_loop() {
        let copy = "Entries are evicted in the order they were written, oldest first, once the cache is full.\n\n";
        let prior = format!("Intro.\n\n{copy}");
        let mut watch = RepeatWatch::after(&prior);
        assert_eq!(watch.feed(copy), None, "twice is not a loop");
        assert_eq!(
            watch.feed("And that is all there is to say about it.\n"),
            None
        );
        // Mid-line: the prior text ends in the middle of a sentence and the
        // continuation finishes it.
        let mut split =
            RepeatWatch::after("The cache is keyed on the request hash, so two requests with");
        assert_eq!(split.feed(" the same body share an entry.\n"), None);
    }
}
