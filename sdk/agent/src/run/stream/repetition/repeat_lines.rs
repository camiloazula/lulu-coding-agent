//! What a line of a reply is, for the repetition watch: whether it opens a
//! call written as text or a fence, what it says without its quote marks and
//! list markers, and how much it says.

use std::collections::HashSet;

use super::{MIN_LINE_CHARS, MIN_UNIT_WORDS};

/// Whether `line` opens a tool call written as text. An opener inside inline
/// code (an odd number of backticks before it) is a mention, not a call; so is
/// one inside a fenced block, which the caller rules out.
pub(super) fn opens_call(line: &str) -> bool {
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
pub(super) fn without_containers(mut line: &str, lists: bool) -> (&str, bool) {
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
pub(super) fn fence_mark(line: &str) -> Option<(char, usize, bool)> {
    let mark = line.chars().next().filter(|ch| matches!(ch, '`' | '~'))?;
    let rest = line.trim_start_matches(mark);
    let run = line.len() - rest.len();
    if run < 3 || (mark == '`' && rest.contains('`')) {
        return None;
    }
    Some((mark, run, rest.trim().is_empty()))
}

/// Non-space characters in `text`.
pub(super) fn solid_chars(text: &str) -> usize {
    text.chars().filter(|ch| !ch.is_whitespace()).count()
}

/// Whether `unit` is enough to be a thought said again: long enough, in enough
/// different words.
pub(super) fn is_substantial<'a>(lines: impl IntoIterator<Item = &'a str>) -> bool {
    let (chars, words) = size_of(lines);
    chars >= MIN_LINE_CHARS && words >= MIN_UNIT_WORDS
}

/// The non-space characters of the different lines, and the different words,
/// of `lines`. A line said twice in a block is counted once: a block that
/// repeats one short line says no more than that line.
pub(super) fn size_of<'a>(lines: impl IntoIterator<Item = &'a str>) -> (usize, usize) {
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

/// Whether `line` closes a tool call written as text: it ends with the
/// closing tag (`</function>`, `</tool_call>`). A line that only mentions one
/// (in code, in a sentence) does not.
pub(super) fn closes_call(line: &str) -> bool {
    let lower = line.trim_end().to_ascii_lowercase();
    lower.ends_with("</function>") || lower.ends_with("</tool_call>")
}

/// Punctuation at the edge of a word that does not make it another word:
/// sentence marks, quotes, brackets and the marks of emphasis and code. Not
/// the signs a number or a path carries (`-`, `+`, `$`, `%`, `/`, `#`).
const EDGE_PUNCTUATION: &[char] = &[
    '.', ',', ';', ':', '!', '?', '\'', '"', '`', '*', '_', '~', '(', ')', '[', ']', '{', '}', '<',
    '>', '…', '‘', '’', '“', '”', '«', '»', '¿', '¡', '。', '、', '，', '！', '？', '：', '；',
];

/// The words of a trimmed line as lines are compared: lower case, spaced
/// singly, without the punctuation at the edge of each word. Digits are kept
/// as they are (a rota's days, an answer key's numbers say something); a word
/// of nothing but punctuation (`-`, `|`, `}`) stays as it is.
pub(super) fn folded_words(line: &str) -> String {
    let mut words = String::with_capacity(line.len());
    for word in line.split_whitespace() {
        if !words.is_empty() {
            words.push(' ');
        }
        let lower = word.to_lowercase();
        let edge = lower.trim_matches(EDGE_PUNCTUATION);
        words.push_str(if edge.is_empty() { &lower } else { edge });
    }
    words
}
