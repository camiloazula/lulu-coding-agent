//! Tests of cutting a saved turn's texts to their two ends, and of a shrink's last stage.

#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

fn lines(range: std::ops::Range<usize>) -> String {
    range
        .map(|n| ["line ", &n.to_string(), "\n"].concat())
        .collect()
}

#[test]
fn a_text_the_two_ends_cover_is_kept_whole() {
    let text = lines(0..30);
    assert_eq!(ends(&text, true), (text, false, None));
    let short = lines(0..3);
    assert_eq!(ends(&short, true), (short, false, None));
}

#[test]
fn an_ordinary_text_keeps_only_its_first_lines() {
    let text = lines(0..100);
    let (first, cut, tail) = ends(&text, false);
    assert_eq!((first, cut, tail), (lines(0..HEAD_LINES), true, None));
}

/// A turn that outgrew its line keeps less, in stages; the last takes
/// the arguments of a call a broken stream delivered too, and only the
/// bytes it counted are left of them.
#[test]
fn the_last_stage_of_a_shrink_drops_the_arguments_of_a_broken_call() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/trace-record.jsonl");
    let golden = std::fs::read_to_string(path).unwrap();
    let line: TraceLine = golden
        .lines()
        .filter_map(|line| serde_json::from_str::<TraceLine>(line).ok())
        .find(|line| matches!(&line.entry, TraceEntry::Turn { run, .. } if run == "r8"))
        .expect("the golden record's broken-stream turn");
    let TraceEntry::Turn { body, .. } = line.entry else {
        unreachable!("found as a turn");
    };
    let mut body: TurnBody = serde_json::from_value(body).unwrap();
    let broke = |body: &TurnBody| {
        body.log
            .requests
            .iter()
            .find_map(|request| request.broke.clone())
            .expect("the request that broke")
    };
    assert_eq!(broke(&body).calls[0].args, r#"{"KEY": "VALUE"}"#);
    body.shrink(SHRINK_STAGES - 1);
    let after = broke(&body);
    assert_eq!(after.calls[0].args, "");
    assert_eq!(after.calls[0].bytes, 16, "what arrived is still counted");
    assert_eq!(after.code.as_deref(), Some("invalid_tool_call"));
}

#[test]
fn a_long_text_keeps_its_first_and_its_last_lines_and_counts_the_rest() {
    let text = lines(0..100);
    let (first, cut, tail) = ends(&text, true);
    assert!(cut);
    assert_eq!(first, lines(0..HEAD_LINES));
    let tail = tail.expect("a tail");
    assert_eq!(tail.text, lines(100 - HEAD_LINES..100));
    assert_eq!(tail.skipped, text.len() - first.len() - tail.text.len());
    // Read back it is the two ends and a line between.
    let joined = joined(first, Some(tail));
    assert!(joined.starts_with("line 0\n"));
    assert!(joined.contains("bytes not kept"));
    assert!(joined.ends_with("line 99\n"));
    assert!(!joined.contains("line 50\n"));
}

#[test]
fn the_last_lines_are_cut_by_bytes_as_the_first_are() {
    let long_line = format!("{}\n", "x".repeat(HEAD_BYTES * 3));
    let text = format!("{}{long_line}", lines(0..30));
    let (_, cut, tail) = ends(&text, true);
    assert!(cut);
    let tail = tail.expect("a tail");
    assert_eq!(tail.text.len(), HEAD_BYTES);
    assert!(tail.text.ends_with("x\n"));
    // And on a character boundary.
    let wide = format!("{}{}\n", lines(0..30), "é".repeat(HEAD_BYTES));
    let (_, _, tail) = ends(&wide, true);
    assert!(tail
        .expect("a tail")
        .text
        .chars()
        .all(|c| c == 'é' || c == '\n'));
}

#[test]
fn a_secret_is_scrubbed_before_either_end_is_cut() {
    let key = format!("sk-proj-{}", "A1b2C3d4".repeat(6));
    let text = format!("{}{key}\n", lines(0..100));
    let (first, _, tail) = ends(&text, true);
    let tail = tail.expect("a tail");
    assert!(
        !first.contains(&key) && !tail.text.contains("A1b2C3d4"),
        "{tail:?}"
    );
}
