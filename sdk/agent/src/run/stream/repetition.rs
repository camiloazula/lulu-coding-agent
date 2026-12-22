//! Spotting a reply that has started to repeat itself while it streams.
//!
//! A weak local model sometimes says one paragraph again and again, word for
//! word, until the length limit ends it (the 2026-10-04 session). The rule is
//! on lines, the unit such a loop is made of: a block of lines the reply has
//! said and says again, back to back, a third time, is a loop. A line said
//! again elsewhere in a reply (a log line in unfenced output, a shared bullet)
//! is not one: what stands between the copies must be the same each time.
//!
//! A thought is read by the thought watch (`thought_watch.rs`), whose first
//! layer is this watch, with the reply's exemptions, and whose two others
//! (the stale meter and the wordless run) read the raw thought.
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
//! one. Nemotron on oMLX once wrote 163,624 newlines and nothing else,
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
//! The words of a reply's prose lines (not fenced, not in a call, not a
//! table row) are also read by a stale meter ([`StaleMeter`], reply policy),
//! which never cuts: what its three bars counted at most, and where, is in the
//! request's report, so that a loop of the kind no rule here reads can be seen
//! in the record.
//!
//! A watch can be primed with the text a length-limit continuation carries
//! ([`RepeatWatch::after`]): a loop whose copies straddle the two streams is
//! one block coming round all the same.
//!
//! The values are conservative choices, not fitted to data: a unit must be at
//! least [`MIN_LINE_CHARS`] long to count (a heading, a bullet or a label may
//! repeat) and must come round three times (the first copy is the model saying
//! it, the second may be it quoting itself, the third is a loop). The
//! repository's own markdown was run through the rule (and the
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

use std::collections::HashMap;

use repeat_lines::{
    fence_mark, is_substantial, opens_call, size_of, solid_chars, without_containers,
};

use super::stale_meter::{StaleMeter, StalePolicy};
use super::watch_report::{
    RepeatRule, RuleHit, TopLine, WatchOff, WatchOffWhy, WatchView, TOP_LINE_CHARS,
};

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
struct FinishedLine {
    words: String,
    at: usize,
    fenced: bool,
}

/// Feeds on the text deltas of one stream, in order, and says when the reply
/// has become a loop.
#[derive(Default)]
pub(in crate::run) struct RepeatWatch {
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
    lines: Vec<FinishedLine>,
    /// For each line of prose long enough to count, where it has been said
    /// (indices into `lines`).
    said: HashMap<String, Vec<usize>>,
    /// What only the request's report reads.
    notes: ReportNotes,
}

/// What a watch notes for the request's report and no rule reads: the longest
/// run of whitespace seen, where the line that opened the latest tool call
/// written as text began, the rule that found a loop, and the stale meter of
/// a reply.
#[derive(Default)]
struct ReportNotes {
    longest_blank: usize,
    call_at: usize,
    fired: Option<RuleHit>,
    /// The bytes and the finished lines of the text a continuation carries,
    /// which the rules read and the report does not count.
    carried_bytes: usize,
    carried_lines: usize,
    /// The stale meter on the finished prose lines of a reply (not fenced,
    /// not in a call, not a table row), which only records and never cuts;
    /// the thinking's watch has none (its meter is the thought watch's).
    prose_meter: Option<StaleMeter>,
}

impl RepeatWatch {
    /// A watch for the stream that continues `prior`, the text of the reply
    /// cut off at the length limit before it: the two are one reply, and what
    /// `feed` returns counts from the start of `prior`.
    pub(in crate::run) fn after(prior: &str) -> Self {
        let mut watch = Self {
            notes: ReportNotes {
                prose_meter: Some(StaleMeter::new(StalePolicy::REPLY)),
                ..ReportNotes::default()
            },
            ..Self::default()
        };
        watch.take(prior, false);
        watch.reopens = watch.fence.is_some();
        watch.completes = !watch.line.trim().is_empty();
        // A loop in the carried text was cut by the stream that wrote it, and
        // what the report says of the stream is the stream's own.
        let mut prose_meter = watch.notes.prose_meter.take();
        if let Some(meter) = &mut prose_meter {
            meter.forget_peak();
        }
        watch.notes = ReportNotes {
            carried_bytes: watch.seen_bytes,
            carried_lines: watch.lines.len(),
            prose_meter,
            ..ReportNotes::default()
        };
        watch
    }

    /// Bytes read so far, the prior text included.
    pub(in crate::run) fn bytes_read(&self) -> usize {
        self.seen_bytes
    }

    /// Take the next piece of the reply. `Some(keep)` once the reply is a
    /// loop: the first `keep` bytes of it (counting from the start of the
    /// prior text, when there is one) are the reply without the loop; they end
    /// where the block's second copy began.
    pub(in crate::run) fn feed(&mut self, delta: &str) -> Option<usize> {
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
        let run = self.seen_bytes - from;
        let counted = self.seen_bytes - from.max(self.notes.carried_bytes);
        self.notes.longest_blank = self.notes.longest_blank.max(counted);
        let in_call = self.in_call || self.fenced_call || self.line_opens_call;
        if in_call || run < MAX_BLANK_RUN {
            return None;
        }
        self.note(RuleHit {
            rule: RepeatRule::BlankRun,
            period: run,
            copies: 1,
        });
        Some(from)
    }

    /// Remember the rule that found the first loop.
    fn note(&mut self, hit: RuleHit) {
        self.notes.fired.get_or_insert(hit);
    }

    /// The rule that found the loop `feed` returned, and what it saw of it;
    /// `None` while the reply is not one.
    pub(in crate::run) fn fired(&self) -> Option<RuleHit> {
        self.notes.fired
    }

    /// What the watch has seen, for the request's report: read only.
    pub(in crate::run) fn view(&self) -> WatchView {
        let call = |why: WatchOffWhy, at: usize| Some(WatchOff { why, at });
        let off = if self.in_call {
            call(WatchOffWhy::ToolCallText, self.notes.call_at)
        } else if self.fenced_call {
            call(WatchOffWhy::FencedCallText, self.notes.call_at)
        } else if self.line_opens_call {
            call(WatchOffWhy::ToolCallText, self.line_at)
        } else {
            None
        };
        // The most said, the earliest said first when two tie; only the lines
        // the stream said itself, not the text a continuation carries.
        let carried = self.notes.carried_lines;
        let top_line = self
            .said
            .iter()
            .filter_map(|(words, places)| {
                let own = places.iter().filter(|place| **place >= carried);
                let (said, first) = (own.clone().count(), own.clone().next());
                (said >= 2).then_some((said, first, words))
            })
            .max_by_key(|(said, first, _)| (*said, std::cmp::Reverse(*first)))
            .map(|(said, _, words)| TopLine {
                copies: said,
                text: words.chars().take(TOP_LINE_CHARS).collect(),
                cut: words.chars().nth(TOP_LINE_CHARS).is_some(),
            });
        WatchView {
            off,
            in_fence: self.fence.is_some() || self.unsure,
            top_line,
            blank_run: self.notes.longest_blank,
            stale: self.notes.prose_meter.as_ref().and_then(StaleMeter::peak),
        }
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
        // (The line is read without its indentation: its words begin after it.)
        let indent = line.len() - line.trim_start().len();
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
            if self.in_call {
                self.notes.call_at = at;
            }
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
            self.notes.call_at = at;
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
        if !at_fence && !was_in_fence && !self.unsure && !line.starts_with('|') {
            if let Some(meter) = &mut self.notes.prose_meter {
                meter.skip_to(at + indent);
                meter.feed(line);
                meter.feed("\n");
            }
        }
        let counts = !at_fence
            && !was_in_fence
            && !self.unsure
            && !line.starts_with('|')
            && solid_chars(&words) >= MIN_LINE_CHARS;
        let index = self.lines.len();
        self.lines.push(FinishedLine {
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
                    self.note(RuleHit {
                        rule: RepeatRule::Paragraph,
                        period: self.lines[second].at - self.lines[first].at,
                        copies: COPIES,
                    });
                    return Some(keep);
                }
            }
        }
        let (keep, hit) = self.short_block_loop()?;
        self.note(hit);
        Some(keep)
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
    fn loop_start(&self, first: usize, second: usize, third: usize) -> Option<usize> {
        let words =
            |range: std::ops::Range<usize>| self.lines[range].iter().map(|line| &line.words);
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
    fn short_block_loop(&self) -> Option<(usize, RuleHit)> {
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
            let keep = self.loop_start(first, first + block, first + 2 * block)?;
            let hit = RuleHit {
                rule: RepeatRule::ShortBlock,
                period: self.lines[first + block].at - self.lines[first].at,
                copies: needed,
            };
            Some((keep, hit))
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
        let from = self
            .line
            .ceil_char_boundary(len.saturating_sub(UNBROKEN_WINDOW));
        let window = &self.line[from..];
        let bytes = window.as_bytes();
        let end = bytes.len();
        // The last MIN_LINE_CHARS bytes, where they last appeared before.
        let needle = window.ceil_char_boundary(end - MIN_LINE_CHARS);
        let found = window[..needle]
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
                let start = window.ceil_char_boundary(start);
                if end - start < copies * period
                    || !is_substantial([&window[start..start + period]])
                {
                    return None;
                }
                // The smallest unit the run is made of.
                let unit = (1..=period)
                    .filter(|unit| period.is_multiple_of(*unit))
                    .find(|unit| {
                        window.get(..start + unit).is_some()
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
                let hit = RuleHit {
                    rule: RepeatRule::UnendedLine,
                    period: unit,
                    copies: (end - start) / unit,
                };
                Some((self.line_at + from + cut, hit))
            });
        let (keep, hit) = found?;
        self.note(hit);
        Some(keep)
    }
}

mod repeat_lines;

#[cfg(test)]
mod tests;
