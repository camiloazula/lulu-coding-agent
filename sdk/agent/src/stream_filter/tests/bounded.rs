//! What the filter holds while it waits for more text is small, and waiting
//! costs nothing that grows with how long it waits: a possible fence line, a
//! whitespace-only line, a run of backticks, however long and however finely
//! the stream is cut.

use super::*;
use std::time::{Duration, Instant};

/// Longer than this, and a filter that reads a held line again from its start
/// for each piece is at work.
const LIMIT: Duration = Duration::from_secs(5);

/// `text` streamed in pieces of `size` bytes: what the screen got, and how
/// long the filter took.
fn timed(text: &str, size: usize) -> (String, Duration) {
    let start = Instant::now();
    let mut filter = StreamFilter::new();
    let mut shown = String::new();
    let mut at = 0;
    while at < text.len() {
        let end = (at + size).min(text.len());
        shown.push_str(&filter.push(&text[at..end]));
        assert!(
            start.elapsed() < LIMIT,
            "{} of {} bytes took over {LIMIT:?}",
            end,
            text.len()
        );
        at = end;
    }
    shown.push_str(&filter.flush());
    (shown, start.elapsed())
}

/// Each input is ASCII, 200,000 bytes or more, cut in 4-byte pieces. A filter
/// that read the held line from its start for each piece took a minute on the
/// first of them; this one takes a fraction of a second.
#[test]
fn a_long_candidate_is_not_read_again_from_its_start_for_each_piece() {
    let inputs = [
        format!("\n{}", " ".repeat(200_000)),
        format!("\n{}", "~".repeat(200_000)),
        format!("\n```{}", "x".repeat(200_000)),
        format!("\n```{}", " ".repeat(200_000)),
        "`".repeat(200_000),
        format!("a `b\n{}", " ".repeat(200_000)),
        format!("a `b <thinking>x\n{}", " ".repeat(200_000)),
        format!("{}\n```\n", "x".repeat(200_000)),
    ];
    for input in &inputs {
        let (shown, took) = timed(input, 4);
        assert!(
            took < LIMIT,
            "{} bytes took {took:?}: {:?}",
            input.len(),
            &input[..12]
        );
        // The same text whatever the cut.
        assert_eq!(shown, timed(input, input.len()).0, "{:?}", &input[..12]);
        assert_eq!(shown, timed(input, 1000).0, "{:?}", &input[..12]);
    }
}

/// A line too long to be a fence is code or prose, not held for its newline.
#[test]
fn a_line_too_long_to_be_a_fence_is_let_through_as_it_arrives() {
    let mut filter = StreamFilter::new();
    let line = format!("```{}", "x".repeat(MAX_FENCE_LINE_LEN));
    assert_eq!(filter.push(&line), line);
    // And a backtick fence whose info string holds a backtick is no fence at
    // once: its text is not held for the newline.
    let mut filter = StreamFilter::new();
    assert_eq!(filter.push("```a`b and on"), "```a`b and on");
}
