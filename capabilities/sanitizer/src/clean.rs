//! The clean-up passes, as pure functions over text. Each pass counts what it
//! changed, so the capability can log every clean-up with its size.

use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

/// A run of identical consecutive lines at least this long is folded into
/// one line and a count. Two in a row are left alone: folding them saves
/// nothing, and short runs are common in real output.
pub(crate) const MIN_REPEAT_RUN: usize = 3;

/// What one clean-up changed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cleaned {
    /// Terminal escape sequences removed: colour codes, cursor moves, line
    /// clears and hyperlinks.
    pub colour_codes: usize,
    /// Lines redrawn with carriage returns (a progress bar or spinner),
    /// collapsed to their final state.
    pub progress_lines: usize,
    /// Repeated lines removed by folding runs of identical lines.
    pub repeated_lines: usize,
}

impl Cleaned {
    pub(crate) fn is_empty(self) -> bool {
        self == Self::default()
    }

    fn add(&mut self, other: Self) {
        self.colour_codes += other.colour_codes;
        self.progress_lines += other.progress_lines;
        self.repeated_lines += other.repeated_lines;
    }
}

/// Clean a tool result in place. A JSON result (every built-in tool's
/// envelope) is cleaned string by string and written back only when something
/// changed; anything else (an MCP server's plain text) is cleaned as text.
pub(crate) fn clean_result(result: &mut String) -> Cleaned {
    let mut cleaned = Cleaned::default();
    if let Ok(mut value) = serde_json::from_str::<Value>(result) {
        clean_strings(&mut value, &mut cleaned);
        if !cleaned.is_empty() {
            if let Ok(text) = serde_json::to_string(&value) {
                *result = text;
            }
        }
    } else if let Some(text) = clean_text(result, &mut cleaned) {
        *result = text;
    }
    cleaned
}

fn clean_strings(value: &mut Value, cleaned: &mut Cleaned) {
    match value {
        Value::String(text) => {
            if let Some(clean) = clean_text(text, cleaned) {
                *text = clean;
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| clean_strings(item, cleaned)),
        Value::Object(fields) => fields
            .values_mut()
            .for_each(|field| clean_strings(field, cleaned)),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// Run every pass over `text`, adding what changed to `cleaned`. `None` when
/// nothing did.
pub(crate) fn clean_text(text: &str, cleaned: &mut Cleaned) -> Option<String> {
    let mut this = Cleaned::default();
    let (text, colour_codes) = strip_escapes(text);
    this.colour_codes = colour_codes;
    let lines: Vec<&str> = text.split('\n').collect();
    let (lines, progress_lines) = collapse_redraws(&lines);
    this.progress_lines = progress_lines;
    let (lines, repeated_lines) = fold_repeats(&lines);
    this.repeated_lines = repeated_lines;
    if this.is_empty() {
        return None;
    }
    cleaned.add(this);
    Some(lines.join("\n"))
}

/// `text` without terminal escape sequences, and how many were removed: CSI
/// sequences (colours, cursor moves, line clears), OSC sequences (titles,
/// hyperlinks) and two-character escapes.
pub(crate) fn strip_escapes(text: &str) -> (String, usize) {
    static ESCAPE: OnceLock<Regex> = OnceLock::new();
    #[expect(clippy::unwrap_used, reason = "the regex is a constant literal")]
    let escape = ESCAPE.get_or_init(|| {
        Regex::new(concat!(
            r"\x1b(?:",
            r"\[[0-?]*[ -/]*[@-~]",
            r"|\][^\x07\x1b]*(?:\x07|\x1b\\)",
            r"|[ -/]*[0-~]",
            r")",
        ))
        .unwrap()
    });
    if !text.contains('\x1b') {
        return (text.to_string(), 0);
    }
    let count = escape.find_iter(text).count();
    (escape.replace_all(text, "").into_owned(), count)
}

/// Each line redrawn with carriage returns, reduced to what a terminal would
/// finally show: the last non-empty redraw. Only a carriage return inside a
/// line is a redraw, so `\r\n` output is left alone.
fn collapse_redraws(lines: &[&str]) -> (Vec<String>, usize) {
    let mut collapsed = 0;
    let lines = lines
        .iter()
        .map(|line| {
            if !split_ending(line).0.contains('\r') {
                return (*line).to_string();
            }
            collapsed += 1;
            line.split('\r')
                .rfind(|redraw| !redraw.is_empty())
                .unwrap_or("")
                .to_string()
        })
        .collect();
    (lines, collapsed)
}

/// Runs of [`MIN_REPEAT_RUN`] or more identical lines folded into the line
/// once, followed by `… (repeated N times)`, and how many lines were removed.
fn fold_repeats(lines: &[String]) -> (Vec<String>, usize) {
    let mut out = Vec::with_capacity(lines.len());
    let mut removed = 0;
    let mut i = 0;
    while i < lines.len() {
        let line = &lines[i];
        let run = lines[i..].iter().take_while(|other| *other == line).count();
        if run >= MIN_REPEAT_RUN {
            let (body, ending) = split_ending(line);
            let body = if body.trim().is_empty() {
                "(blank line)"
            } else {
                body
            };
            out.push(format!("{body} … (repeated {run} times){ending}"));
            removed += run - 1;
        } else {
            out.extend(lines[i..i + run].iter().cloned());
        }
        i += run;
    }
    (out, removed)
}

/// A line and its carriage-return ending, if it has one (`\r\n` output).
fn split_ending(line: &str) -> (&str, &str) {
    match line.strip_suffix('\r') {
        Some(body) => (body, "\r"),
        None => (line, ""),
    }
}

#[cfg(test)]
mod tests;
