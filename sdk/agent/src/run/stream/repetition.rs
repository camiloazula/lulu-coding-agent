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
//! Lines are compared by their words as said: the case each word has and the
//! markdown and code markers on it (`*`, `_`, the backtick, `~`, brackets,
//! braces, `<` and `>`) are kept, and
//! so is a digit; only the quotes and one sentence mark at a word's edge are
//! folded (`Done.`, `Done!` and `"Done"` are one word). A reply cannot be cut
//! back, so lines that may say different things are different lines:
//! `Config.toml` and `config.toml`, `Self` and `self`, `name?:` and `name:`,
//! `*it*` and `_it_` are not copies of each other (folding them would cut look-alike
//! lists and header tables). A blank line outside a fence is not a line of a
//! block, so copies that differ only in the blank lines between them are one
//! block; the cut still does not take a heading back over a blank line.
//!
//! Three shapes are read, all as a block coming round:
//!
//! - a line of prose of at least [`MIN_LINE_CHARS`] said a third time with the
//!   same lines between its copies (the paragraph loop);
//! - a block of lines too short to count one by one (the smallest that
//!   repeats, of up to [`MAX_BLOCK_BYTES`] bytes and [`MAX_BLOCK_LINES`]
//!   lines) in at least [`MIN_UNIT_WORDS`] different words, coming round three
//!   times when it says at least [`MIN_LINE_CHARS`] characters (a loop of
//!   short lines); a lighter block, one that says fewer characters than
//!   that (a log line, a refrain), takes [`SINGLE_LINE_COPIES`] of them, since it is also a log, a list or a
//!   refrain the person asked for;
//! - one line that never ends, whose tail is a unit of that size said
//!   [`UNBROKEN_COPIES`] times running (a loop with no newline in it); a table
//!   row is not searched, nor is a line that is JSON so far (`json_line.rs`:
//!   an array of equal records is what it is; only strict JSON, so a Python
//!   repr or a Rust `Debug` line is searched like prose) or has an escape in
//!   it (`\n`, `\"`), as a tool call written as JSON text carries its file.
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
//! where the run began.
//!
//! Inside a fenced code block lines repeat for good reasons (a fixture, a
//! table of cases, a requested log), so every shape needs [`COPIES_IN_FENCE`]
//! copies there (a light block [`LIGHT_COPIES_IN_FENCE`]), and so does a block
//! with a line of fenced code in it and no line of prose long enough to count
//! of its own (three identical short code blocks in a row are not a loop; a
//! block with such a line is found by it at three copies, a code block in it
//! or not). A fence is opened (on a list item's or a quote's line too; a
//! backtick line with a backtick in its info string is inline code) and closed
//! as `CommonMark` has it: it closes only on a bare line of the same character
//! with a run at least as long as the opener's, so a `~~~` fence can hold a
//! backtick one, and a four-backtick fence a three-backtick one; the lines
//! inside a fence are not read for list items. A quoted fence ends with its
//! quote, a closing tag of a tool call with a run of the fence glued to it
//! closes the fence that held the call, and a continuation that opens with a
//! bare marker may reopen the fence the carried text ends in or close it: it
//! cannot be told, so the rest of the stream takes the copies of a fence (when
//! the carried text ends mid-line, the first line it ends is that line, and
//! the continuation's own first line is the next). A list item's line that
//! mentions fences in prose (`- ``` starts a code block`) opens none.
//!
//! A tool call written as text (an opener such as `<function=…>` or
//! `<tool_call>`, not in inline code) is not watched: its body is the call's
//! argument, which the tool recovery reads all the same, and a file's lines
//! say what they say. That ends at the line that ends with the closing tag
//! (`</function>`, `</tool_call>`) while no `<parameter=…>` is open (the tool
//! recovery reads a parameter's value up to its `</parameter>`, so a file line
//! that ends with the tag is the file's): the same in a fence and out of one,
//! where in a fence the bare fence marker, or the tag with the fence's run
//! glued to it, then closes the block. The reply is read again after it, and a
//! line of its own stands where the call was (where its fence closed, for one
//! in a fence), so no block of lines comes round across a call.
//! A call that has gone [`CALL_BYTES`] with no closing tag is read as a fence
//! is: the copies of a fence, in lines and in an unended line, and a run of
//! whitespace (as `unsure` does after an ambiguous marker).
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
//! repository's own markdown was run through the rule (and the replies kept in
//! a developer's session store) and none trips it; the markdown is kept as a
//! guard (see the corpus test). A widening that cuts legitimate text is worse
//! than the blindness it cures: each shape has a test that it leaves its
//! look-alike alone. What the rule cannot tell is a loop from text the person
//! asked to have repeated, said in full that many times.
//!
//! One shape of a real looping reply is deliberately not read: a numbered list
//! restarted from 1 again and again, with different prose between the
//! restarts, and two lines taking turns under a rising number (see
//! `tests/looping_replies/README.md`). Widening the rule to it cut legitimate
//! replies (rotas, answer keys, a checklist said under several headings), so
//! the recording is kept as a fixture and the blind spot is pinned by a test
//! (`tests/recorded_loop.rs`). Another is spared on purpose: copies whose list
//! marker changes (`-`, then `*`, then `1.`) say a word more than the line
//! does, and are different lines (`tests/holes.rs` pins it).

use std::collections::HashMap;

use call_text::CallText;
use copies::{
    CALL_BYTES, COPIES, COPIES_IN_FENCE, LIGHT_COPIES, LIGHT_COPIES_IN_FENCE, MAX_BLANK_RUN,
    MAX_BLOCK_BYTES, MAX_BLOCK_LINES, MIN_LINE_CHARS, MIN_UNIT_WORDS, SINGLE_LINE_COPIES,
    UNBROKEN_COPIES, UNBROKEN_STEP,
};
use json_line::JsonLine;
use lines::{size_of_block, EndedLine, FinishedLine, ReplyLines};
use repeat_lines::{
    closes_call, fence_mark, folded_words, opens_call, solid_chars, without_containers,
};

use super::stale_meter::{StaleMeter, StalePolicy};
use super::watch_report::{
    RepeatRule, RuleHit, TopLine, WatchOff, WatchOffWhy, WatchView, TOP_LINE_CHARS,
};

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
    /// Whether the line being streamed is JSON so far.
    line_json: JsonLine,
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
    /// The first character of the line being streamed that is not a space.
    line_first: Option<char>,
    /// The tool calls written as text.
    call: CallText,
    /// Every finished line of the reply, but the blank ones outside a fence.
    lines: ReplyLines,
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
        if self.in_call_text() || run < MAX_BLANK_RUN {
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

    /// A tool call written as text is open, or opens on the line being
    /// streamed.
    fn call_is_open(&self) -> bool {
        self.call.open || self.call.fenced || self.line_opens_call
    }

    /// The open call has gone [`CALL_BYTES`] with no closing tag: from here it
    /// is read as a fence is.
    fn call_overrun(&self) -> bool {
        self.call_is_open() && self.seen_bytes - self.call.since >= CALL_BYTES
    }

    /// What is being read is a tool call written as text that the watch
    /// leaves alone: its body is the call's argument.
    fn in_call_text(&self) -> bool {
        self.call_is_open() && !self.call_overrun()
    }

    /// The rule that found the loop `feed` returned, and what it saw of it;
    /// `None` while the reply is not one.
    pub(in crate::run) fn fired(&self) -> Option<RuleHit> {
        self.notes.fired
    }

    /// What the watch has seen, for the request's report: read only.
    pub(in crate::run) fn view(&self) -> WatchView {
        let call = |why: WatchOffWhy, at: usize| Some(WatchOff { why, at });
        let off = if self.call_overrun() {
            None
        } else if self.call.open {
            call(WatchOffWhy::ToolCallText, self.notes.call_at)
        } else if self.call.fenced {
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
            .values()
            .filter_map(|places| {
                let own = places.iter().filter(|place| **place >= carried);
                let (said, first) = (own.clone().count(), own.clone().next());
                (said >= 2).then_some((said, first))
            })
            .max_by_key(|(said, first)| (*said, std::cmp::Reverse(*first)))
            .map(|(said, first)| {
                let said_as = first.map_or("", |first| self.lines[*first].said_as.as_str());
                TopLine {
                    copies: said,
                    text: said_as.chars().take(TOP_LINE_CHARS).collect(),
                    cut: said_as.chars().nth(TOP_LINE_CHARS).is_some(),
                }
            });
        WatchView {
            off,
            in_fence: self.fence.is_some() || self.unsure || self.call_overrun(),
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
        self.line_json.feed(ch);
        let tail = self.line.as_bytes();
        if let Some(tail) = tail.len().checked_sub(10).map(|from| &tail[from..]) {
            if (tail.eq_ignore_ascii_case(b"<function=")
                || tail.eq_ignore_ascii_case(b"<tool_call"))
                && self.line_ticks.is_multiple_of(2)
            {
                if !self.call_is_open() {
                    self.call.since = self.line_at;
                }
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
        self.line_json = JsonLine::default();
        self.line_first = None;
        let at = std::mem::replace(&mut self.line_at, self.seen_bytes);
        // (The line is read without its indentation: its words begin after it.)
        let indent = line.len() - line.trim_start().len();
        let line = line.trim();
        let words = folded_words(line);
        // A quoted fence ends where its quote does: at a line that is not
        // quoted (a blank one, or text), unless it is a bare marker, which is
        // read as a sloppy close.
        if self.fence.is_some()
            && self.fence_quoted
            && !self.call.fenced
            && !line.starts_with('>')
            && !fence_mark(line).is_some_and(|(_, _, bare)| bare)
        {
            self.fence = None;
        }
        let was_in_fence = self.fence.is_some();
        if !self.call.open && !was_in_fence {
            self.call.open = opens_call(line);
            if self.call.open {
                self.notes.call_at = at;
                self.call.begin(at);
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
        if was_in_fence && !at_fence && !self.call.fenced && opens_call(line) {
            self.call.fenced = true;
            self.call.fence_closed = false;
            self.notes.call_at = at;
            self.call.begin(at);
        }
        if self.call.fenced {
            self.call.count_parameters(line);
            self.call.fence_closed |= self.call.parameters == 0 && closes_call(line);
        }
        // A closing tag with the fence glued to it (`</tool_call>```) closes it.
        if self.call.fenced && self.call.parameters == 0 && !at_fence && self.closes_glued(line) {
            self.end_fenced_call(at);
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
            self.toggle_fence(marked, quoted, at);
        }
        self.read_line(EndedLine {
            line,
            words,
            at,
            indent,
            in_fence: was_in_fence,
            at_fence,
        })
    }

    /// Read a line that has ended and is not a tool call's: the rules that read
    /// lines. `Some(keep)` once it makes the reply a loop.
    fn read_line(&mut self, ended: EndedLine<'_>) -> Option<usize> {
        let EndedLine {
            line,
            words,
            at,
            indent,
            in_fence,
            at_fence,
        } = ended;
        // (Measured at the line's end, so that it does not depend on how the
        // stream is cut into pieces.)
        let overrun = self.call_overrun();
        let exempt = (self.call.open || self.call.fenced) && !overrun;
        if self.call.open {
            self.call.count_parameters(line);
            if self.call.parameters == 0 && closes_call(line) {
                self.call.open = false;
                self.push_call_marker(at);
            }
        }
        if exempt {
            return None;
        }
        let prose = !at_fence && !in_fence && !self.unsure && !overrun && !line.starts_with('|');
        if prose {
            if let Some(meter) = &mut self.notes.prose_meter {
                meter.skip_to(at + indent);
                meter.feed(line);
                meter.feed("\n");
            }
        }
        // A blank line outside a fence is not a line of a block: copies of a
        // loop that differ only in the blank lines between them are one block.
        // The line after it is marked, so the cut does not take back over it.
        if words.is_empty() && !in_fence && !at_fence {
            self.lines.after_blank = true;
            return None;
        }
        let solid = solid_chars(line);
        let counts = prose && solid >= MIN_LINE_CHARS;
        let index = self.lines.len();
        let after_blank = std::mem::take(&mut self.lines.after_blank);
        self.push_line(FinishedLine {
            words: words.clone(),
            at,
            solid,
            fenced: in_fence || at_fence || self.unsure || overrun,
            after_blank,
            said_as: if counts {
                line.split_whitespace().collect::<Vec<_>>().join(" ")
            } else {
                String::new()
            },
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

    /// A call written as text has closed: a line no other says stands where it
    /// was, so no block of lines comes round across a call.
    fn push_call_marker(&mut self, at: usize) {
        self.call.closed += 1;
        self.push_line(FinishedLine {
            words: format!("\0call {}", self.call.closed),
            at,
            solid: 0,
            fenced: false,
            after_blank: false,
            said_as: String::new(),
        });
    }

    /// The fenced block that held a call written as text closes with it.
    fn end_fenced_call(&mut self, at: usize) {
        self.call.fenced = false;
        self.call.fence_closed = false;
        self.fence = None;
        self.push_call_marker(at);
    }

    /// Add a finished line to the reply's lines.
    fn push_line(&mut self, line: FinishedLine) {
        self.lines.push(line);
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
    fn toggle_fence(&mut self, line: &str, quoted: bool, at: usize) {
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
        if self.call.fenced {
            if self.call.fence_closed {
                self.end_fenced_call(at);
            }
        } else {
            self.fence = None;
        }
    }

    /// Where the loop began, when the line said at `first`, `second` and
    /// `third` is a block coming round: the lines between its first and second
    /// copies are the lines between its second and third. The cut is at the
    /// block's second copy, taken back over the lines just before it, with no
    /// blank line between, that the first copy also has (a heading), so no
    /// heading is left over.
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
            && !self.lines[second - back].after_blank
            && !self.lines[second - 1 - back].words.is_empty()
            && self.lines[first - 1 - back].words == self.lines[second - 1 - back].words
        {
            back += 1;
        }
        Some(self.lines[second - back].at)
    }

    /// A block of lines that has just come round, however short its lines, of
    /// up to [`MAX_BLOCK_BYTES`] and [`MAX_BLOCK_LINES`]: a block (the smallest
    /// that repeats, not a smaller one said several times) with no table row
    /// and not all blank. A block of at least [`MIN_UNIT_WORDS`] different
    /// words that says [`MIN_LINE_CHARS`] characters needs the copies a loop
    /// takes; a lighter one (a block of fewer characters, of a log or a
    /// refrain) needs [`SINGLE_LINE_COPIES`]; one in fewer words (a bullet of
    /// one name) needs [`LIGHT_COPIES`]. (A paragraph that has a line of its
    /// own to count is found before this by its third copy; a run of blank
    /// lines is the blank-run shape.) The cut is at the block's second copy.
    fn short_block_loop(&self) -> Option<(usize, RuleHit)> {
        let end = self.lines.len();
        let mut bytes = 0;
        for block in 1..=MAX_BLOCK_LINES.min(end) {
            bytes += self.lines[end - block].words.len() + 1;
            if bytes > MAX_BLOCK_BYTES {
                return None;
            }
            // The line just ended has to be one the block already had, and
            // the block to have come round as many times as the fewest
            // copies any block takes.
            if !self.lines.runs.comes_round(block, COPIES) {
                continue;
            }
            // A block that is a smaller one said again was tried at its size.
            if (1..block).any(|root| {
                block.is_multiple_of(root) && self.lines.runs.is_smaller_block_repeated(root, block)
            }) {
                continue;
            }
            let last = &self.lines[end - block..];
            let (chars, words) = size_of_block(last);
            if words == 0 || last.iter().any(|line| line.words.starts_with('|')) {
                continue;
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
            if !self.lines.runs.comes_round(block, needed) {
                continue;
            }
            let first = end - needed * block;
            let Some(keep) = self.loop_start(first, first + block, first + 2 * block) else {
                continue;
            };
            let hit = RuleHit {
                rule: RepeatRule::ShortBlock,
                period: self.lines[first + block].at - self.lines[first].at,
                copies: needed,
            };
            return Some((keep, hit));
        }
        None
    }

    /// A line that has not ended, searched for a tail made of one unit said
    /// the copies a loop takes running: the loop that never breaks a line.
    /// Where the second copy began is where the reply is cut. Not searched:
    /// a table row, a line of nothing but spaces (its unit says nothing), a
    /// tool call's argument (before [`CALL_BYTES`] of it), and data: a line
    /// that is JSON so far, or has an escape in it (`\n`, `\"`), as a call
    /// written as JSON text carries its file.
    fn search_line(&mut self) -> Option<usize> {
        let copies = if self.fence.is_some() || self.unsure || self.call_overrun() {
            COPIES_IN_FENCE
        } else {
            UNBROKEN_COPIES
        };
        let len = self.line.len();
        let first = self.line_first?;
        if self.in_call_text()
            || self.line_encoded
            || len < copies * MIN_LINE_CHARS
            || len < self.next_search
        {
            return None;
        }
        self.next_search = len + UNBROKEN_STEP;
        if first == '|' || self.line_json.is_json() {
            return None;
        }
        let found = unended::find_unit(&self.line, copies)?;
        self.note(found.hit);
        Some(self.line_at + found.cut)
    }
}

mod call_text;
mod copies;
mod json_line;
mod lines;
mod repeat_lines;
mod unended;

#[cfg(test)]
mod tests;
