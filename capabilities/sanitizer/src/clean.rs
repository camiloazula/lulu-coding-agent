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
    #[allow(clippy::unwrap_used, reason = "the regex is a constant literal")]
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
mod tests {
    use super::*;

    fn clean(text: &str) -> (String, Cleaned) {
        let mut cleaned = Cleaned::default();
        let out = clean_text(text, &mut cleaned).unwrap_or_else(|| text.to_string());
        (out, cleaned)
    }

    #[test]
    fn colour_codes_are_removed_and_the_text_around_them_is_unchanged() {
        let text = "\x1b[1m\x1b[32m   Compiling\x1b[0m lulu v0.1.0\n\x1b[31merror[E0308]\x1b[0m: mismatched types  \n";
        let (out, cleaned) = clean(text);
        assert_eq!(
            out,
            "   Compiling lulu v0.1.0\nerror[E0308]: mismatched types  \n"
        );
        assert_eq!(cleaned.colour_codes, 5);
        assert_eq!(cleaned.progress_lines + cleaned.repeated_lines, 0);
    }

    #[test]
    fn cursor_moves_hyperlinks_and_charset_escapes_are_removed() {
        let text = "\x1b[2K\x1b[1Gdone \x1b]8;;https://example.com\x07link\x1b]8;;\x1b\\ \x1b(Bend";
        let (out, cleaned) = clean(text);
        assert_eq!(out, "done link end");
        assert_eq!(cleaned.colour_codes, 5);
    }

    #[test]
    fn progress_bars_collapse_to_their_final_state() {
        let text = "Downloading\n  10% [#   ]\r  50% [##  ]\r 100% [####]\nDone\n";
        let (out, cleaned) = clean(text);
        assert_eq!(out, "Downloading\n 100% [####]\nDone\n");
        assert_eq!(cleaned.progress_lines, 1);
    }

    #[test]
    fn a_cleared_redraw_keeps_its_last_text() {
        // `\x1b[2K\r` (clear line, return) before each redraw, as spinners do.
        let text = "⠋ building\x1b[2K\r⠙ building\x1b[2K\r✓ built\x1b[2K\r\n";
        let (out, cleaned) = clean(text);
        assert_eq!(out, "✓ built\n");
        assert_eq!(cleaned.colour_codes, 3);
        assert_eq!(cleaned.progress_lines, 1);
    }

    #[test]
    fn windows_line_endings_are_not_progress_bars() {
        let text = "one\r\ntwo\r\n";
        let mut cleaned = Cleaned::default();
        assert_eq!(clean_text(text, &mut cleaned), None);
        assert!(cleaned.is_empty());
    }

    #[test]
    fn repeated_lines_fold_into_a_count() {
        let mut text = String::from("start\n");
        for _ in 0..40 {
            text.push_str("waiting for lock on build directory\n");
        }
        text.push_str("ok\nok\nend");
        let (out, cleaned) = clean(&text);
        assert_eq!(
            out,
            "start\nwaiting for lock on build directory … (repeated 40 times)\nok\nok\nend"
        );
        assert_eq!(cleaned.repeated_lines, 39);
    }

    #[test]
    fn repeated_blank_lines_and_crlf_lines_fold_readably() {
        let (out, cleaned) = clean("a\n\n\n\n\nb\r\nb\r\nb\r\n");
        assert_eq!(
            out,
            "a\n(blank line) … (repeated 4 times)\nb … (repeated 3 times)\r\n"
        );
        assert_eq!(cleaned.repeated_lines, 5);
    }

    #[test]
    fn clean_text_is_left_alone() {
        let text = "fn main() {\n    println!(\"hi\");\n}\n";
        let mut cleaned = Cleaned::default();
        assert_eq!(clean_text(text, &mut cleaned), None);
        assert!(cleaned.is_empty());
    }

    #[test]
    fn a_json_envelope_is_cleaned_string_by_string() {
        let envelope = serde_json::json!({
            "code": "ok",
            "summary": "exit=0: \x1b[32mok\x1b[0m",
            "data": {"exit": 0, "output": "a\r b\nx\nx\nx", "key_lines": ["\x1b[1mE\x1b[0m"]},
        });
        let mut result = envelope.to_string();
        let cleaned = clean_result(&mut result);
        let value: Value = serde_json::from_str(&result).expect("still JSON");
        assert_eq!(value["summary"], "exit=0: ok");
        assert_eq!(value["data"]["output"], " b\nx … (repeated 3 times)");
        assert_eq!(value["data"]["key_lines"][0], "E");
        assert_eq!(value["data"]["exit"], 0);
        assert_eq!(
            cleaned,
            Cleaned {
                colour_codes: 4,
                progress_lines: 1,
                repeated_lines: 2
            }
        );
    }

    #[test]
    fn an_unchanged_envelope_keeps_its_exact_bytes() {
        // Not re-serialized when nothing changed: spacing and key order stay.
        let mut result = String::from("{ \"b\": 1,  \"a\": \"plain\" }");
        assert!(clean_result(&mut result).is_empty());
        assert_eq!(result, "{ \"b\": 1,  \"a\": \"plain\" }");
    }

    #[test]
    fn plain_text_results_are_cleaned_as_text() {
        let mut result = String::from("\x1b[33mwarning\x1b[0m: x");
        assert_eq!(clean_result(&mut result).colour_codes, 2);
        assert_eq!(result, "warning: x");
    }
}
