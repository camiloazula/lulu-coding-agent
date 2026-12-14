//! A command's output as it arrives: whole lines, long ones split, and the budget.

use super::*;
use capabilities_core::ProgressChunk;

fn heard(parts: &[&[u8]]) -> Vec<ProgressChunk> {
    let (progress, mut chunks) = ToolProgress::channel();
    let mut lines = Reporting::new(progress).lines();
    for part in parts {
        lines.push(part);
    }
    lines.finish();
    drop(lines);
    let mut out = Vec::new();
    while let Ok(chunk) = chunks.try_recv() {
        out.push(chunk);
    }
    out
}

fn lines_of(parts: &[&[u8]]) -> String {
    heard(parts).into_iter().map(|chunk| chunk.text).collect()
}

#[test]
fn whole_lines_are_reported_and_a_split_line_waits_for_its_end() {
    assert_eq!(lines_of(&[b"one\ntw", b"o\nthree"]), "one\ntwo\nthree\n");
}

#[test]
fn the_working_directory_line_and_the_blank_before_it_are_not_output() {
    let wrapped = format!("done\n\n{CWD_MARKER}/work\n{PIPE_MARKER}0 0\n");
    assert_eq!(lines_of(&[wrapped.as_bytes()]), "done\n");
    // A blank between two lines of the command stays.
    assert_eq!(lines_of(&[b"a\n\nb\n"]), "a\n\nb\n");
}

#[test]
fn a_long_line_is_reported_without_waiting_for_its_newline() {
    let long = vec![b'x'; LONGEST_LINE + 10];
    let out = lines_of(&[&long]);
    assert!(out.starts_with(&"x".repeat(LONGEST_LINE)), "{}", out.len());
}

#[test]
fn a_long_line_is_split_at_a_space_or_a_character_never_inside_one() {
    // At a space: the token that straddles the limit stays whole.
    let mut line = "a ".repeat(LONGEST_LINE / 2 - 5).into_bytes();
    line.extend(b"SECRET-TOKEN-0123456789");
    let chunks = lines_of(&[&line, b"\n"]);
    assert!(chunks.contains("SECRET-TOKEN-0123456789"), "{chunks:?}");
    // Without one: after a whole character, so no U+FFFD is made.
    let mut bytes = vec![b'x'; LONGEST_LINE - 1];
    bytes.extend("é".as_bytes());
    bytes.extend(b"tail\n");
    let out = lines_of(&[&bytes]);
    assert!(!out.contains('\u{FFFD}'), "{out:?}");
    assert!(out.contains("étail"), "the character is whole: {out:?}");
}

#[test]
fn both_streams_stop_at_the_budget_on_a_line_boundary_and_say_so() {
    let (progress, mut chunks) = ToolProgress::channel();
    let reporting = Reporting::new(progress);
    let (mut out, mut err) = (reporting.lines(), reporting.lines());
    let row = format!("{}é\n", "e".repeat(99));
    for _ in 0..(BUDGET / 100 + 5) {
        out.push(row.as_bytes());
        err.push(row.as_bytes());
    }
    drop((out, err, reporting));
    let (mut total, mut spent) = (0, 0);
    while let Ok(chunk) = chunks.try_recv() {
        assert!(chunk.text.is_empty() || chunk.text.ends_with('\n'));
        total += chunk.text.len();
        spent += usize::from(chunk.spent);
    }
    assert!(total <= BUDGET && total > BUDGET - 200, "{total}");
    assert_eq!(spent, 1, "the budget is spent once");
}

/// A long run of blank lines, then a line: nothing is held for the blanks
/// past the budget, and the bytes after it are not looked at.
#[test]
fn a_run_of_blank_lines_is_bounded_by_the_budget() {
    let (progress, mut chunks) = ToolProgress::channel();
    let mut lines = Reporting::new(progress).lines();
    let blanks = vec![b'\n'; 5_000_000];
    lines.push(&blanks);
    assert!(lines.blanks <= BUDGET, "{}", lines.blanks);
    lines.push(b"x\n");
    let mut text = String::new();
    while let Ok(chunk) = chunks.try_recv() {
        text.push_str(&chunk.text);
    }
    assert!(text.len() <= BUDGET, "{}", text.len());
    // Spent: the next bytes are dropped without being held.
    lines.push(&vec![b'y'; 100_000]);
    assert!(lines.partial.len() < LONGEST_LINE);
}
