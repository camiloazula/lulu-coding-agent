//! Cleaning the model's final answer. Only prose is cleaned: a fenced code
//! block (whitespace matters in Python, YAML, Makefiles and diffs) comes out
//! byte for byte as the model wrote it, fences included, and an inline code
//! span such as `Vec<Parameter>` keeps its characters.

use std::ops::Range;
use std::sync::OnceLock;

use regex::Regex;

use capabilities_core::TURN_MARKER_TAGS;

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
    let mut open: Option<Fence> = None;
    let mut offset = 0;
    for line in answer.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        match open {
            None => {
                if let Some(fence) = Fence::opening(line) {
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

/// An open code fence: its character and how long its run is.
#[derive(Debug, Clone, Copy)]
struct Fence {
    marker: char,
    len: usize,
}

impl Fence {
    /// The fence `line` opens: three or more backticks or tildes after any
    /// indentation (a fence inside a list item is indented). A backtick
    /// fence's info string cannot hold a backtick.
    fn opening(line: &str) -> Option<Self> {
        let body = line.trim_start();
        let marker = body.chars().next().filter(|c| matches!(c, '`' | '~'))?;
        let len = body.chars().take_while(|c| *c == marker).count();
        let info = &body[len..];
        (len >= 3 && !(marker == '`' && info.contains('`'))).then_some(Self { marker, len })
    }

    /// Whether `line` closes this fence: a run of its character at least as
    /// long, and nothing after it but whitespace.
    fn closes(self, line: &str) -> bool {
        let body = line.trim();
        let len = body.chars().take_while(|c| *c == self.marker).count();
        len >= self.len && len == body.chars().count()
    }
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
    #[allow(
        clippy::unwrap_used,
        reason = "the pattern is built from constant tag names"
    )]
    let blocks = BLOCKS.get_or_init(|| {
        // lulu's own turn markers go as whole blocks too: a small model
        // echoes the markup it was shown.
        let turn_markers = TURN_MARKER_TAGS
            .map(|tag| {
                let tag = regex::escape(tag);
                format!(r"|<{tag}\b[^>]*>.*?</{tag}\s*>")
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
    #[allow(clippy::unwrap_used, reason = "the pattern is built from constant tag names")]
    let markup = MARKUP.get_or_init(|| {
        Regex::new(&format!(
            concat!(
                r"</?\s*(?:tool_call|function_calls|function|invoke|parameter|thinking|think|reasoning|{})\b[^>]*>",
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
mod tests {
    use super::*;

    fn clean(answer: &str) -> (String, AnswerCleaned) {
        clean_answer(answer).unwrap_or_else(|| (answer.to_string(), AnswerCleaned::default()))
    }

    /// A fenced block whose blank lines, indentation, trailing spaces, tabs
    /// and markup-looking text all matter.
    const CODE: &str = "```python\ndef f():\n    x = 1   \n\n\n\n\n    return x\t\n# <tool_call>x</tool_call>\n```\n";

    #[test]
    fn a_code_block_with_blank_lines_comes_out_byte_for_byte_identical() {
        let answer = format!("Here it is:   \n\n\n\n\n{CODE}\n\n\n\nDone.  ");
        let (out, cleaned) = clean(&answer);
        assert_eq!(out, format!("Here it is:\n\n{CODE}\nDone."));
        assert!(out.contains(CODE));
        assert_eq!(cleaned.blank_lines, 3 + 3);
        assert_eq!(cleaned.trailing_spaces, 2);
        assert_eq!(cleaned.markup, 0, "the code block's markup is kept");
    }

    #[test]
    fn an_answer_that_is_all_code_is_untouched() {
        assert_eq!(clean_answer(CODE), None);
        // Unclosed, it runs to the end, as Markdown renders it.
        let unclosed = "Run:\n~~~~\na  \n\n\n\n\nb\n~~~\n";
        assert_eq!(clean_answer(unclosed), None);
    }

    #[test]
    fn indented_and_tilde_fences_protect_their_blocks() {
        let answer =
            "1. Step:\n\n     ```yaml\n     a:  \n\n\n\n       b: 1\n     ```\n\n\n\n2. Next";
        let (out, cleaned) = clean(answer);
        assert_eq!(
            out,
            "1. Step:\n\n     ```yaml\n     a:  \n\n\n\n       b: 1\n     ```\n\n2. Next"
        );
        assert_eq!(cleaned.blank_lines, 2);
        assert_eq!(cleaned.trailing_spaces, 0);
    }

    #[test]
    fn a_longer_or_other_fence_does_not_close_a_block() {
        // Inside a four-backtick block, a three-backtick line is code.
        let answer = "````md\n```\n\n\n\n```\n````\n\n\n\nafter";
        let (out, _) = clean(answer);
        assert_eq!(out, "````md\n```\n\n\n\n```\n````\n\nafter");
    }

    #[test]
    fn blank_runs_of_three_or_more_collapse_and_shorter_ones_stay() {
        let (out, cleaned) = clean("a\n\nb\n\n\nc\n \t\n\n\n\n\nd\n");
        assert_eq!(out, "a\n\nb\n\n\nc\n\nd\n");
        assert_eq!(cleaned.blank_lines, 4);
        assert_eq!(cleaned.trailing_spaces, 1);
    }

    #[test]
    fn the_blank_lines_of_issue_38_collapse_into_one() {
        let answer = format!(
            "Reading the files.{}The crate has 3 modules.",
            "\n".repeat(37)
        );
        let (out, cleaned) = clean(&answer);
        assert_eq!(out, "Reading the files.\n\nThe crate has 3 modules.");
        assert_eq!(cleaned.blank_lines, 35);
    }

    #[test]
    fn trailing_spaces_are_trimmed_and_leading_ones_kept() {
        let (out, cleaned) = clean("  indented  \nplain\ntab\t\n");
        assert_eq!(out, "  indented\nplain\ntab\n");
        assert_eq!(cleaned.trailing_spaces, 2);
    }

    #[test]
    fn control_characters_and_escape_sequences_are_removed() {
        let (out, cleaned) = clean("a\x07b\x1b[31mred\x1b[0m\r\nc\x7f\u{85}d\te");
        assert_eq!(out, "abred\ncd\te");
        assert_eq!(cleaned.control_chars, 2 + 1 + 1 + 1 + 1);
    }

    #[test]
    fn zero_width_characters_are_removed_but_emoji_and_scripts_keep_their_joiners() {
        let (out, cleaned) = clean("\u{FEFF}ze\u{200B}ro wi\u{2060}dth\u{200D} x");
        assert_eq!(out, "zero width x");
        assert_eq!(cleaned.zero_width, 4);
        // A family emoji and a Persian word keep their joiners.
        let kept = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} \u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}";
        assert_eq!(clean_answer(kept), None);
    }

    #[test]
    fn leftover_tool_markup_is_dropped_and_its_blank_lines_collapse() {
        let answer = "Done.\n\n<tool_call>{\"name\": \"read\", \"arguments\": {}}</tool_call>\n\n<function=read>\n<parameter=path>\na\n</parameter>\n</function>\n\nAll good. [Calling tool read] </parameter><|tool_call_end|>[TOOL_CALLS]";
        let (out, cleaned) = clean(answer);
        assert_eq!(out, "Done.\n\nAll good.");
        assert_eq!(cleaned.markup, 2 + 4);
        assert!(cleaned.blank_lines > 0);
    }

    #[test]
    fn leaked_reasoning_blocks_and_stray_closers_are_dropped() {
        let (out, cleaned) = clean("<thinking>plan</thinking>Answer.</think></reasoning>");
        assert_eq!(out, "Answer.");
        assert_eq!(cleaned.markup, 3);
    }

    #[test]
    fn inline_code_that_looks_like_markup_is_kept() {
        for answer in [
            "It returns `Vec<Parameter>` now.",
            "Use `Option<Think>`.",
            "Use `Vec<parameter>` or `Box<think>`.",
            "the `<invoke>` tag",
            "the `<invoke>` element wraps each call, closed by `</invoke>`.",
            "Write ``<tool_call>`x`</tool_call>`` literally.",
            "A span `a <think>\nb` may cross a line.",
        ] {
            assert_eq!(clean_answer(answer), None, "{answer:?}");
        }
    }

    #[test]
    fn a_block_holding_inline_code_is_dropped_whole() {
        for (answer, kept) in [
            (
                "Answer.<thinking>I should check `foo` first</thinking>",
                "Answer.",
            ),
            (
                "Done.\n<tool_call>{\"name\":\"bash\",\"arguments\":{\"command\":\"ls `pwd`\"}}</tool_call>",
                "Done.\n",
            ),
            (
                "Done.<function=bash><parameter=command>echo `date`</parameter></function>",
                "Done.",
            ),
            ("A<think>`x` and `y`</think>B", "AB"),
            ("A<reasoning>\n`a`\n\n`b`\n</reasoning>B", "AB"),
        ] {
            let (out, cleaned) = clean(answer);
            assert_eq!(out, kept, "{answer:?}");
            assert_eq!(cleaned.markup, 1, "{answer:?}");
        }
    }

    #[test]
    fn a_tag_inside_inline_code_neither_opens_nor_closes_a_block() {
        // The `<think>` in the span opens nothing, so the block after it is
        // still found whole.
        let (out, cleaned) = clean("Use `<think>` tags.<think>plan</think> Done.");
        assert_eq!(out, "Use `<think>` tags. Done.");
        assert_eq!(cleaned.markup, 1);
        // A closer in a span is text: the block ends at the real closer.
        let (out, cleaned) = clean("A<think>see `</think>` here</think>B `</think>`");
        assert_eq!(out, "AB `</think>`");
        assert_eq!(cleaned.markup, 1);
    }

    #[test]
    fn markup_is_matched_case_sensitively() {
        // A type in prose is not markup.
        assert_eq!(clean_answer("It returns Vec<Parameter> now."), None);
        assert_eq!(clean_answer("<Thinking>kept</Thinking>"), None);
    }

    #[test]
    fn markup_around_inline_code_is_still_dropped() {
        let (out, cleaned) =
            clean("Use `Vec<Parameter>`.<tool_call>{}</tool_call> Then `x`</parameter>\u{200B}.");
        assert_eq!(out, "Use `Vec<Parameter>`. Then `x`.");
        assert_eq!(cleaned.markup, 2);
        assert_eq!(cleaned.zero_width, 1);
    }

    #[test]
    fn a_span_never_crosses_a_blank_line_and_an_unmatched_backtick_is_prose() {
        // The first backtick has no match before the blank line, so the
        // markup after it is prose and goes.
        let (out, cleaned) = clean("a ` <think>x</think>\n\nb ` c");
        assert_eq!(out, "a `\n\nb ` c");
        assert_eq!(cleaned.markup, 1);
        // A line end inside a span keeps its trailing spaces.
        assert_eq!(clean_answer("`a  \nb` done"), None);
        assert_eq!(code_spans("x ``a`b`` `c` ``d"), [2..9, 10..13]);
    }

    #[test]
    fn a_clean_answer_is_left_alone() {
        let answer = "The fix:\n\n- trim `x`\n- keep <b>bold</b>\n\n```rust\nlet a = 1;\n```\n";
        assert_eq!(clean_answer(answer), None);
        assert_eq!(clean_answer(""), None);
    }

    #[test]
    fn segments_cover_the_whole_answer() {
        let answer = "a\n```\nb\n```\nc\n```x\nd";
        let parts = segments(answer);
        assert_eq!(
            parts,
            [
                Segment::Prose("a\n"),
                Segment::Code("```\nb\n```\n"),
                Segment::Prose("c\n"),
                Segment::Code("```x\nd"),
            ]
        );
    }
}
