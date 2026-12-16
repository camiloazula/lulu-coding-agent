//! The live filter between the model's text and the screen.
//!
//! Some local models write markup as plain text: reasoning in `<thinking>`
//! tags, a tool call as `<tool_call>` or `<function=…>`, a `[Calling tool …]`
//! marker, or lulu's own turn markers copied from the conversation. The run
//! loop recovers a call into a real one; the screen should not show the raw
//! markup. The filter hides it as the text streams, and the sanitizer
//! capability removes markup from the final answer; the sanitizer is the
//! authority on what is markup, and the filter follows it for the cases it
//! knows: only prose is. Text in a fenced code block or an inline code span
//! (a reply working on lulu's own source quotes these tags) passes through as
//! it is, and a mention of a tag that never closes takes nothing with it.
//!
//! That needs a view of the text the stream has not shown yet, so the filter
//! holds back what it cannot tell yet: the start of a tag, the line of a
//! possible fence, a block waiting for its closing tag, and, after a lone
//! backtick, a tag that is hidden only if the span turns out not to close.
//! What it holds goes out at [`StreamFilter::flush`]: a block that never
//! closed is released minus its opening tag, and what is in it is read again,
//! so a block that does close inside it is still hidden. The output does not
//! depend on how the stream was cut into pieces.

use std::mem;

use capabilities_core::CodeFence;

use markup_block::Release;
use scan::{Angle, FenceLine, Leak, Tag};
mod scan;

mod markup_block;

/// The most a block waiting for its closing tag, or a tag held after a lone
/// backtick, may hold before it is let go as a mention that never closes:
/// the cap on memory and on how long a reply can stall. Checked as text
/// arrives, so a closing tag in the same piece as the cap's overrun is late.
const MAX_HELD_LEN: usize = 128 * 1024;

/// A fence's closing line is a run of fence characters; a longer line is
/// code.
const MAX_FENCE_LINE_LEN: usize = 4096;

/// The longest run of backticks read as one; a longer one is read as several.
const MAX_TICKS: usize = 256;

/// Where the text the filter has passed stands.
#[derive(Clone, Copy)]
enum FilterState {
    /// Prose: markup is hidden.
    Prose,
    /// Inside what may be an inline code span, opened by a run of `ticks`
    /// backticks. It is code if the same run comes again before the paragraph
    /// ends, and a stray backtick if not, so a tag met inside it is held
    /// until that is known.
    Span { ticks: usize },
    /// Inside a fenced code block: everything passes to its closing line.
    Fence(CodeFence),
    /// Inside a block of leaked markup, held until its closing tag.
    Suppress(&'static Tag),
}

/// Text held back from the screen until it is known what it is.
struct Held {
    text: String,
    /// Whether it began a line, which decides whether a fence can start in it
    /// when it is read again as prose.
    line_start: bool,
    /// Of a hidden block: how long its opening tag at the start of `text` is.
    open_len: usize,
    /// Of a hidden block: the run of backticks of the inline span now open in
    /// it. A closing tag met inside a span is code, not the block's end.
    span: Option<usize>,
    /// Of a hidden block: where the first closing tag met inside an open span
    /// ends in `text`. If the span never closes, the block ended there.
    closer: Option<usize>,
}

impl Held {
    fn new(line_start: bool) -> Self {
        Self {
            text: String::new(),
            line_start,
            open_len: 0,
            span: None,
            closer: None,
        }
    }

    fn of(text: String, line_start: bool) -> Self {
        Self {
            text,
            ..Self::new(line_start)
        }
    }
}

/// What a step of [`StreamFilter::run`] leaves to do.
enum FilterNext {
    Again,
    /// More text is needed to decide what is at the front.
    Stop,
}

/// The text a run works through, and the output it has made.
struct Cursor {
    text: String,
    at: usize,
    out: String,
    /// The stream is over: decide with what there is.
    last: bool,
    /// The position whose line was last checked for a fence.
    checked: usize,
}

impl Cursor {
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }
}

pub struct StreamFilter {
    /// Text received and not yet decided: read again from its start.
    work: String,
    mode: FilterState,
    held: Option<Held>,
    /// Whether the text before `work` ended a line (or there is none).
    line_start: bool,
    /// The line of the open fence so far, to tell its closing line.
    fence_line: String,
    /// The line outgrew [`MAX_FENCE_LINE_LEN`]: it is no closing line.
    fence_line_long: bool,
    /// A block ran to [`MAX_HELD_LEN`] without closing: for the rest of the
    /// stream a tag that opens one is hidden alone.
    gave_up_blocks: bool,
    /// Blocks known to have no closing tag in the text left, in the prose they
    /// were in (the stream's end or a fence cut it short): a tag that opens
    /// one is hidden alone, as the text left is read again.
    unclosed: Vec<&'static Tag>,
    pub had_leaked: bool,
}

impl StreamFilter {
    pub fn new() -> Self {
        Self {
            work: String::new(),
            mode: FilterState::Prose,
            held: None,
            line_start: true,
            fence_line: String::new(),
            fence_line_long: false,
            gave_up_blocks: false,
            unclosed: Vec::new(),
            had_leaked: false,
        }
    }

    /// The text of `delta` that is safe to show, with what came before it.
    pub fn push(&mut self, delta: &str) -> String {
        self.work.push_str(delta);
        self.run(false)
    }

    /// The stream is over (or a new response starts): everything held is
    /// decided and let go, and the filter starts clean.
    pub fn flush(&mut self) -> String {
        let out = self.run(true);
        *self = Self {
            had_leaked: self.had_leaked,
            ..Self::new()
        };
        out
    }

    fn run(&mut self, last: bool) -> String {
        let mut cursor = Cursor {
            text: mem::take(&mut self.work),
            at: 0,
            out: String::new(),
            last,
            checked: usize::MAX,
        };
        loop {
            if cursor.at == cursor.text.len() {
                if last && self.settle(&mut cursor) {
                    continue;
                }
                break;
            }
            let step = match self.mode {
                FilterState::Prose => self.prose(&mut cursor),
                FilterState::Span { ticks } => self.span(&mut cursor, ticks),
                FilterState::Fence(fence) => self.fence(&mut cursor, fence),
                FilterState::Suppress(tag) => self.suppress(&mut cursor, tag),
            };
            if matches!(step, FilterNext::Stop) {
                break;
            }
        }
        if cursor.at > 0 {
            self.line_start = cursor.text.as_bytes()[cursor.at - 1] == b'\n';
        }
        self.work = cursor.text.split_off(cursor.at);
        cursor.out
    }

    /// Whether the position of the cursor starts a line.
    fn starts_line(&self, cursor: &Cursor) -> bool {
        match cursor.at {
            0 => self.line_start,
            at => cursor.text.as_bytes()[at - 1] == b'\n',
        }
    }

    /// Move `len` bytes at the cursor on: to the screen, or to what is held.
    fn sink(&mut self, cursor: &mut Cursor, len: usize) {
        let piece = &cursor.text[cursor.at..cursor.at + len];
        match &mut self.held {
            Some(held) => held.text.push_str(piece),
            None => cursor.out.push_str(piece),
        }
        cursor.at += len;
    }

    /// Hide `len` bytes at the cursor.
    fn hide(&mut self, cursor: &mut Cursor, len: usize) {
        cursor.at += len;
        self.had_leaked = true;
    }

    /// Read what was held again as prose, ahead of the text still to come.
    fn reread(&mut self, cursor: &mut Cursor, held: Held) {
        let rest = cursor.text.split_off(cursor.at);
        cursor.text = held.text + &rest;
        cursor.at = 0;
        cursor.checked = usize::MAX;
        self.line_start = held.line_start;
    }

    /// The stream is over at the end of the text: resolve what is held.
    /// `true` when there is more to read.
    fn settle(&mut self, cursor: &mut Cursor) -> bool {
        match self.mode {
            FilterState::Span { .. } if self.held.is_some() => {
                self.end_span(cursor);
                true
            }
            FilterState::Suppress(_) => {
                self.settle_block(cursor);
                true
            }
            _ => false,
        }
    }

    /// The span was a stray backtick: what was held in it is prose.
    fn end_span(&mut self, cursor: &mut Cursor) {
        self.mode = FilterState::Prose;
        cursor.checked = usize::MAX;
        if let Some(held) = self.held.take() {
            self.reread(cursor, held);
        }
    }

    /// Give up on what is held if it has outgrown its cap.
    fn cap_held(&mut self, cursor: &mut Cursor) -> FilterNext {
        if self
            .held
            .as_ref()
            .is_some_and(|held| held.text.len() > MAX_HELD_LEN)
        {
            match self.mode {
                FilterState::Suppress(_) => self.release_block(cursor, Release::Cap),
                _ => self.end_span(cursor),
            }
        }
        FilterNext::Again
    }

    /// At the start of a line outside a fence, whether it opens one.
    fn opens_fence(&self, cursor: &mut Cursor) -> Result<Option<(usize, CodeFence)>, FilterNext> {
        if !self.starts_line(cursor) || cursor.checked == cursor.at {
            return Ok(None);
        }
        cursor.checked = cursor.at;
        match scan::fence_line(cursor.rest(), cursor.last) {
            FenceLine::Wait => Err(FilterNext::Stop),
            FenceLine::No => Ok(None),
            FenceLine::Opens(len, fence) => Ok(Some((len, fence))),
        }
    }

    fn prose(&mut self, cursor: &mut Cursor) -> FilterNext {
        match self.opens_fence(cursor) {
            Err(step) => return step,
            Ok(Some((len, fence))) => {
                self.sink(cursor, len);
                self.unclosed.clear();
                self.mode = FilterState::Fence(fence);
                self.fence_line.clear();
                self.fence_line_long = false;
                return FilterNext::Again;
            }
            Ok(None) => {}
        }
        let rest = cursor.rest();
        let Some(event) = rest.find(['`', '<', '[', '\n']) else {
            self.sink(cursor, rest.len());
            return FilterNext::Again;
        };
        self.sink(cursor, event);
        let rest = cursor.rest();
        match rest.as_bytes()[0] {
            b'`' => {
                let ticks = tick_run(rest);
                if ticks == rest.len() && ticks < MAX_TICKS && !cursor.last {
                    return FilterNext::Stop;
                }
                self.sink(cursor, ticks);
                self.mode = FilterState::Span { ticks };
            }
            b'<' => match scan::angle(rest, cursor.last) {
                Angle::Plain => self.sink(cursor, 1),
                Angle::Partial => return FilterNext::Stop,
                Angle::Cut => {
                    let len = rest.len();
                    self.hide(cursor, len);
                }
                Angle::Close(_, len) => self.hide(cursor, len),
                Angle::Open(tag, len) if !tag.opens_block() => self.hide(cursor, len),
                Angle::Open(tag, len)
                    if self.gave_up_blocks
                        || self
                            .unclosed
                            .iter()
                            .any(|unclosed_tag| unclosed_tag.is(tag)) =>
                {
                    self.hide(cursor, len);
                }
                Angle::Open(tag, len) => {
                    self.held = Some(Held {
                        open_len: len,
                        ..Held::new(self.starts_line(cursor))
                    });
                    self.mode = FilterState::Suppress(tag);
                    self.sink(cursor, len);
                }
            },
            b'[' => match scan::leak(rest, cursor.last) {
                Leak::Plain => self.sink(cursor, 1),
                Leak::Partial => return FilterNext::Stop,
                Leak::Marker(len) => self.hide(cursor, len),
                Leak::Cut => {
                    let len = rest.len();
                    self.hide(cursor, len);
                }
            },
            _ => self.sink(cursor, 1),
        }
        FilterNext::Again
    }

    fn span(&mut self, cursor: &mut Cursor, ticks: usize) -> FilterNext {
        // A fence line ends the paragraph: what is held was never code.
        match self.opens_fence(cursor) {
            Err(step) => return step,
            Ok(Some(_)) => {
                self.end_span(cursor);
                return FilterNext::Again;
            }
            Ok(None) => {}
        }
        let rest = cursor.rest();
        let events: &[char] = if self.held.is_some() {
            &['`', '\n']
        } else {
            &['`', '\n', '<', '[']
        };
        let Some(event) = rest.find(events) else {
            self.sink(cursor, rest.len());
            return self.cap_held(cursor);
        };
        self.sink(cursor, event);
        let rest = cursor.rest();
        match rest.as_bytes()[0] {
            b'`' => {
                let run = tick_run(rest);
                if run == rest.len() && run < MAX_TICKS && !cursor.last {
                    return FilterNext::Stop;
                }
                self.sink(cursor, run);
                if run == ticks {
                    // The span is code: so is what was held in it.
                    self.mode = FilterState::Prose;
                    if let Some(held) = self.held.take() {
                        cursor.out.push_str(&held.text);
                    }
                }
            }
            b'\n' => match scan::blank_line_follows(&rest[1..], cursor.last) {
                None => return FilterNext::Stop,
                Some(blank) => {
                    self.sink(cursor, 1);
                    if blank {
                        self.end_span(cursor);
                    }
                }
            },
            first => {
                // A tag or marker met in what may be code: is it one at all?
                let (partial, marker) = if first == b'<' {
                    let tag = scan::angle(rest, cursor.last);
                    (matches!(tag, Angle::Partial), !matches!(tag, Angle::Plain))
                } else {
                    let leak = scan::leak(rest, cursor.last);
                    (matches!(leak, Leak::Partial), !matches!(leak, Leak::Plain))
                };
                if partial {
                    return FilterNext::Stop;
                }
                if marker {
                    self.held = Some(Held::new(self.starts_line(cursor)));
                }
                self.sink(cursor, 1);
            }
        }
        self.cap_held(cursor)
    }

    fn fence(&mut self, cursor: &mut Cursor, fence: CodeFence) -> FilterNext {
        let rest = cursor.rest();
        let Some(newline) = rest.find('\n') else {
            self.note_fence_line(rest);
            self.sink(cursor, rest.len());
            return FilterNext::Again;
        };
        self.note_fence_line(&rest[..newline]);
        let closes = !self.fence_line_long && fence.closes(&self.fence_line);
        self.sink(cursor, newline + 1);
        self.fence_line.clear();
        self.fence_line_long = false;
        if closes {
            self.mode = FilterState::Prose;
        }
        FilterNext::Again
    }

    fn note_fence_line(&mut self, piece: &str) {
        if self.fence_line.len() + piece.len() > MAX_FENCE_LINE_LEN {
            self.fence_line_long = true;
        } else {
            self.fence_line.push_str(piece);
        }
    }
}

impl Default for StreamFilter {
    fn default() -> Self {
        Self::new()
    }
}

/// How many backticks the run at the front of `rest` has, up to [`MAX_TICKS`].
fn tick_run(rest: &str) -> usize {
    rest.bytes()
        .take(MAX_TICKS)
        .take_while(|byte| *byte == b'`')
        .count()
}

#[cfg(test)]
mod tests;
