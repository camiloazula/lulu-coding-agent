//! The clean-up passes: escapes, progress bars, folded lines, and JSON envelopes.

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
        "data": {"exit": 0, "output": "a\r b\nx\nx\nx", "lines": ["\x1b[1mE\x1b[0m"]},
    });
    let mut result = envelope.to_string();
    let cleaned = clean_result(&mut result);
    let value: Value = serde_json::from_str(&result).expect("still JSON");
    assert_eq!(value["summary"], "exit=0: ok");
    assert_eq!(value["data"]["output"], " b\nx … (repeated 3 times)");
    assert_eq!(value["data"]["lines"][0], "E");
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
