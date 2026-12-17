//! Tests of cutting a saved turn's texts to their two ends, and of a shrink's last stage.

use capabilities_core::TraceLine;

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
        .all(|ch| ch == 'é' || ch == '\n'));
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

/// The byte lengths `cut` leaves of `count` `a`s, a character and eight
/// `b`s, for a two-, a three- and a four-byte character and each `count`
/// from `from` to `to`: somewhere in the range the character goes across the
/// cut, and somewhere it ends at it.
fn kept(cut: impl Fn(&str) -> usize, from: usize, to: usize) -> String {
    ["é", "€", "😀"]
        .iter()
        .map(|character| {
            let lengths: Vec<String> = (from..=to)
                .map(|count| {
                    let text = format!("{}{character}bbbbbbbb", "a".repeat(count));
                    cut(&text).to_string()
                })
                .collect();
            format!("{character} {}", lengths.join(" "))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The byte lengths `cut` leaves of eight `a`s, a character and `count`
/// `b`s, for a two-, a three- and a four-byte character and each `count`
/// from `from` to `to`: a cut counted from the end goes across the character
/// somewhere in the range, and somewhere ends at it.
fn kept_tail(cut: impl Fn(&str) -> usize, from: usize, to: usize) -> String {
    ["é", "€", "😀"]
        .iter()
        .map(|character| {
            let lengths: Vec<String> = (from..=to)
                .map(|count| {
                    let text = format!("aaaaaaaa{character}{}", "b".repeat(count));
                    cut(&text).to_string()
                })
                .collect();
            format!("{character} {}", lengths.join(" "))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A head grown past the record's 512 bytes, and the first and the last
/// lines of a line longer than [`HEAD_BYTES`], are cut where a character
/// ends.
#[test]
fn a_head_and_the_two_ends_are_cut_where_a_character_ends() {
    let grown = |text: &str| {
        let mut head = String::new();
        super::super::record::grow_head(&mut head, text);
        head.len()
    };
    assert_eq!(
        kept(grown, 508, 512),
        "é 512 512 512 511 512, € 512 512 510 511 512, 😀 512 509 510 511 512"
    );
    assert_eq!(
        kept(|text| first_lines(text).0.len(), HEAD_BYTES - 4, HEAD_BYTES),
        "é 2048 2048 2048 2047 2048, € 2048 2048 2046 2047 2048, 😀 2048 2045 2046 2047 2048"
    );
    assert_eq!(
        kept_tail(|text| last_lines(text).len(), HEAD_BYTES - 4, HEAD_BYTES),
        "é 2048 2048 2048 2047 2048, € 2048 2048 2046 2047 2048, 😀 2048 2045 2046 2047 2048"
    );
}
