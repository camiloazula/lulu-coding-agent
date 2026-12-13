//! Cleaning the model's final answer. Only prose is cleaned: a fenced code
//! block (whitespace matters in Python, YAML, Makefiles and diffs) comes out
//! byte for byte as the model wrote it, fences included, and an inline code
//! span such as `Vec<Parameter>` keeps its characters.

use std::ops::Range;
use std::sync::OnceLock;

use regex::Regex;

use capabilities_core::{CodeFence, TURN_MARKER_TAGS};

use crate::clean::strip_escapes;

/// A run of blank lines at least this long collapses into one blank line.
/// One or two blank lines in a row are ordinary paragraph spacing.
pub(crate) const MIN_BLANK_RUN: usize = 3;

/// What cleaning one answer changed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AnswerCleaned {
    /// Blank lines removed by collapsing runs of [`MIN_BLANK_RUN`] or more.
    pub blank_lines: usize,
    /// Lines whose trailing spaces or tabs were trimmed.
    pub trailing_spaces: usize,
    /// Control characters removed; a terminal escape sequence counts once.
    pub control_chars: usize,
    /// Invisible zero-width characters removed.
    pub zero_width: usize,
    /// Pieces of tool-call, reasoning or lulu turn-marker markup the model wrote
    /// as text.
    pub markup: usize,
}

impl AnswerCleaned {
    pub(crate) fn is_empty(self) -> bool {
        self == Self::default()
    }

    fn add(&mut self, other: Self) {
        self.blank_lines += other.blank_lines;
        self.trailing_spaces += other.trailing_spaces;
        self.control_chars += other.control_chars;
        self.zero_width += other.zero_width;
        self.markup += other.markup;
    }
}

/// `answer` cleaned outside its code blocks and spans, and what changed. `None`
/// when nothing did.
pub(crate) fn clean_answer(answer: &str) -> Option<(String, AnswerCleaned)> {
    let mut out = String::with_capacity(answer.len());
    let mut cleaned = AnswerCleaned::default();
    for segment in segments(answer) {
        match segment {
            Segment::Code(code) => out.push_str(code),
            Segment::Prose(prose) => {
                let (text, this) = clean_prose(prose);
                cleaned.add(this);
                out.push_str(&text);
            }
        }
    }
    (!cleaned.is_empty()).then_some((out, cleaned))
}

/// A stretch of the answer: prose, or a fenced code block from its opening
/// fence line through its closing one.
#[derive(Debug, PartialEq, Eq)]
enum Segment<'a> {
    Prose(&'a str),
    Code(&'a str),
}

/// The answer split into prose and fenced code blocks, which together are
/// exactly the answer. A block that is never closed runs to the end, as
/// Markdown renders it.
fn segments(answer: &str) -> Vec<Segment<'_>> {
    let mut segments = Vec::new();
    let mut start = 0;
    let mut open: Option<CodeFence> = None;
    let mut offset = 0;
    for line in answer.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        match open {
            None => {
                if let Some(fence) = CodeFence::opening(line) {
                    if line_start > start {
                        segments.push(Segment::Prose(&answer[start..line_start]));
                    }
                    start = line_start;
                    open = Some(fence);
                }
            }
            Some(fence) => {
                if fence.closes(line) {
                    segments.push(Segment::Code(&answer[start..offset]));
                    start = offset;
                    open = None;
                }
            }
        }
    }
    if start < answer.len() {
        let rest = &answer[start..];
        segments.push(match open {
            Some(_) => Segment::Code(rest),
            None => Segment::Prose(rest),
        });
    }
    segments
}

/// Clean one stretch of prose: drop whole markup blocks (a block may hold
/// inline code), then leftover markup, control and zero-width characters
/// outside its inline code spans, trim each line's trailing spaces, then
/// collapse blank runs (last, so the lines markup leaves empty collapse too).
fn clean_prose(prose: &str) -> (String, AnswerCleaned) {
    let mut cleaned = AnswerCleaned::default();
    let (unblocked, blocks) = drop_markup_blocks(prose);
    cleaned.markup = blocks;
    let prose = unblocked.as_str();
    let mut text = String::with_capacity(prose.len());
    let mut at = 0;
    for span in code_spans(prose) {
        let (piece, this) = clean_chars(&prose[at..span.start]);
        cleaned.add(this);
        text.push_str(&piece);
        text.push_str(&prose[span.clone()]);
        at = span.end;
    }
    let (piece, this) = clean_chars(&prose[at..]);
    cleaned.add(this);
    text.push_str(&piece);

    // A line end inside a code span that crosses lines is code, so its
    // trailing spaces stay. The spans are found again in the cleaned text.
    let spans = code_spans(&text);
    let in_span = |at: usize| spans.iter().any(|span| span.start < at && at < span.end);
    // A final newline ends the last line; it is not a blank line of its own.
    let (body, ending) = match text.strip_suffix('\n') {
        Some(body) => (body, "\n"),
        None => (text.as_str(), ""),
    };
    let mut lines: Vec<&str> = Vec::new();
    let mut blank_run = 0;
    let mut line_start = 0;
    for line in body.split('\n') {
        let line_end = line_start + line.len();
        line_start = line_end + 1;
        let trimmed = if in_span(line_end) {
            line
        } else {
            line.trim_end_matches([' ', '\t'])
        };
        if trimmed.len() != line.len() {
            cleaned.trailing_spaces += 1;
        }
        if trimmed.is_empty() {
            blank_run += 1;
        } else {
            close_blank_run(&mut lines, &mut blank_run, &mut cleaned);
        }
        lines.push(trimmed);
    }
    close_blank_run(&mut lines, &mut blank_run, &mut cleaned);
    let mut out = lines.join("\n");
    out.push_str(ending);
    (out, cleaned)
}

/// Clean the characters of a piece of prose that holds no code: drop
/// leftover markup, control and zero-width characters.
fn clean_chars(piece: &str) -> (String, AnswerCleaned) {
    let mut cleaned = AnswerCleaned::default();
    let (text, markup) = drop_stray_markup(piece);
    cleaned.markup = markup;
    let (text, escapes) = strip_escapes(&text);
    let (text, controls) = drop_controls(&text);
    cleaned.control_chars = escapes + controls;
    let (text, zero_width) = drop_zero_width(&text);
    cleaned.zero_width = zero_width;
    (text, cleaned)
}

/// The inline code spans of `prose`, backticks included: a run of backticks
/// up to the next run of the same length, as Markdown reads them. A span
/// never crosses a blank line (a paragraph's end); a run with no match
/// before one is a literal backtick.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn code_spans(prose: &str) -> Vec<Range<usize>> {
    let bytes = prose.as_bytes();
    let run_at = |at: usize| bytes[at..].iter().take_while(|b| **b == b'`').count();
    let mut spans = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'`' {
            at += 1;
            continue;
        }
        let open = run_at(at);
        let limit = paragraph_end(prose, at + open);
        let mut close = at + open;
        let mut span = None;
        while close < limit {
            if bytes[close] == b'`' {
                let run = run_at(close);
                if run == open {
                    span = Some(at..close + run);
                    break;
                }
                close += run;
            } else {
                close += 1;
            }
        }
        match span {
            Some(span) => {
                at = span.end;
                spans.push(span);
            }
            None => at += open,
        }
    }
    spans
}

/// Where the paragraph holding `from` ends: at the next blank line, or at
/// the end of `prose`.
fn paragraph_end(prose: &str, from: usize) -> usize {
    let mut offset = from;
    for (i, line) in prose[from..].split_inclusive('\n').enumerate() {
        if i > 0 && line.trim().is_empty() {
            return offset;
        }
        offset += line.len();
    }
    prose.len()
}

/// At the end of a run of `blank_run` blank lines (the last ones pushed),
/// keep one of them when the run is [`MIN_BLANK_RUN`] or longer.
fn close_blank_run(lines: &mut Vec<&str>, blank_run: &mut usize, cleaned: &mut AnswerCleaned) {
    if *blank_run >= MIN_BLANK_RUN {
        lines.truncate(lines.len() - (*blank_run - 1));
        cleaned.blank_lines += *blank_run - 1;
    }
    *blank_run = 0;
}

/// `prose` without whole tool-call and reasoning blocks a model wrote as
/// plain text instead of through the tool interface (`<tool_call>`,
/// `<function=…>`, `<function_calls>`, `<invoke>`, `<thinking>`, `<think>`,
/// `<reasoning>`), and how many went. The screen already hides the same
/// blocks as they stream. Blocks are matched on the whole prose with its
/// inline code spans masked: a block that holds a span still goes whole,
/// while a tag written inside a span, such as `` `<invoke>` ``, neither opens
/// nor closes a block. Matching is case-sensitive: models write these tags in
/// lowercase, and `<Thinking>` in prose is not markup. The blocks are the
/// tool-call and reasoning kinds and lulu's own turn markers
/// ([`TURN_MARKER_TAGS`]).
fn drop_markup_blocks(prose: &str) -> (String, usize) {
    static BLOCKS: OnceLock<Regex> = OnceLock::new();
    #[expect(
        clippy::unwrap_used,
        reason = "the pattern is built from constant tag names"
    )]
    let blocks = BLOCKS.get_or_init(|| {
        // lulu's own turn markers go as whole blocks too: a small model
        // echoes the markup it was shown.
        let turn_markers = TURN_MARKER_TAGS
            .map(|tag| {
                let tag = regex::escape(tag);
                // Spaces after the `<` and the `/` change nothing to a reader
                // of the markup, so they do not hide it either.
                format!(r"|<\s*{tag}\b[^>]*>.*?<\s*/\s*{tag}\s*>")
            })
            .concat();
        Regex::new(&format!(
            "{}{turn_markers}",
            concat!(
                r"(?s)",
                r"<tool_call\b[^>]*>.*?</tool_call\s*>",
                r"|<function_calls\b[^>]*>.*?</function_calls\s*>",
                r"|<function\b[^>]*>.*?</function\s*>",
                r"|<invoke\b[^>]*>.*?</invoke\s*>",
                r"|<thinking\b[^>]*>.*?</thinking\s*>",
                r"|<think\b[^>]*>.*?</think\s*>",
                r"|<reasoning\b[^>]*>.*?</reasoning\s*>",
            )
        ))
        .unwrap()
    });
    // A span starts and ends at a backtick, so masking it byte for byte with
    // an ASCII letter keeps the text valid UTF-8 and every offset: a match in
    // the masked text is the same range of `prose`.
    let mut masked = prose.as_bytes().to_vec();
    for span in code_spans(prose) {
        masked[span].fill(b'x');
    }
    let masked = String::from_utf8_lossy(&masked);
    let mut out = String::with_capacity(prose.len());
    let mut at = 0;
    let mut count = 0;
    for block in blocks.find_iter(&masked) {
        out.push_str(&prose[at..block.start()]);
        at = block.end();
        count += 1;
    }
    out.push_str(&prose[at..]);
    (out, count)
}

/// Leftover tool-call and reasoning markup in a piece of prose that holds no
/// code, once whole blocks are gone: stray tags of the kinds
/// [`drop_markup_blocks`] drops plus `<parameter>`, `[Calling tool …]`
/// markers and chat-template tool tokens such as `<|tool_call_start|>` or
/// `[TOOL_CALLS]`. Matching is case-sensitive: `Vec<Parameter>` in prose is
/// a type, not markup.
fn drop_stray_markup(text: &str) -> (String, usize) {
    static MARKUP: OnceLock<Regex> = OnceLock::new();
    #[expect(clippy::unwrap_used, reason = "the pattern is built from constant tag names")]
    let markup = MARKUP.get_or_init(|| {
        Regex::new(&format!(
            concat!(
                r"</?\s*(?:tool_call|function_calls|function|invoke|parameter|thinking|think|reasoning)\b[^>]*>",
                r"|<\s*/?\s*(?:{})\b[^>]*>",
                r"|\[Calling tool[^\]]*\]",
                r"|<\|[a-z_]*tool[a-z_]*\|>",
                r"|\[/?TOOL_(?:CALLS|RESULTS)\]",
            ),
            TURN_MARKER_TAGS.map(regex::escape).join("|")
        ))
        .unwrap()
    });
    let count = markup.find_iter(text).count();
    if count == 0 {
        return (text.to_string(), 0);
    }
    (markup.replace_all(text, "").into_owned(), count)
}

/// `text` without control characters, and how many were removed. Newlines
/// and tabs are text; everything else in C0 and C1, `DEL` and a stray
/// carriage return goes (a `\r\n` ending becomes `\n`).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn drop_controls(text: &str) -> (String, usize) {
    let is_control = |c: char| c.is_control() && c != '\n' && c != '\t';
    let count = text.chars().filter(|c| is_control(*c)).count();
    if count == 0 {
        return (text.to_string(), 0);
    }
    (text.chars().filter(|c| !is_control(*c)).collect(), count)
}

/// `text` without invisible zero-width characters, and how many were
/// removed. A zero-width space, word joiner or byte-order mark always goes.
/// A zero-width joiner or non-joiner is part of emoji sequences and of
/// scripts such as Persian and Devanagari, so it goes only next to ASCII or
/// at an edge, where it can mean nothing.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn drop_zero_width(text: &str) -> (String, usize) {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut removed = 0;
    for (i, &c) in chars.iter().enumerate() {
        let drop = match c {
            '\u{200B}' | '\u{2060}' | '\u{FEFF}' | '\u{180E}' => true,
            '\u{200C}' | '\u{200D}' => {
                let before = i.checked_sub(1).and_then(|j| chars.get(j));
                let after = chars.get(i + 1);
                [before, after]
                    .iter()
                    .any(|side| side.is_none_or(char::is_ascii))
            }
            _ => false,
        };
        if drop {
            removed += 1;
        } else {
            out.push(c);
        }
    }
    (out, removed)
}

#[cfg(test)]
mod tests;
