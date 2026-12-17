//! The reasoning-tag splitter: plain text, tags across chunks, held prefixes, flushing.

use super::*;

/// The text and the thinking of `pieces`, each joined.
fn joined(pieces: Vec<Piece>) -> (String, String) {
    let mut text = String::new();
    let mut thinking = String::new();
    for piece in pieces {
        match piece {
            Piece::Text(run) => text.push_str(&run),
            Piece::Thinking(run) => thinking.push_str(&run),
        }
    }
    (text, thinking)
}

#[test]
fn passes_plain_text() {
    let mut split = ThinkingSplit::new();
    let (text, thinking) = joined(split.push("hello world"));
    assert_eq!(text, "hello world");
    assert_eq!(thinking, "");
}

#[test]
fn splits_single_chunk() {
    let mut split = ThinkingSplit::new();
    let (text, thinking) = joined(split.push("a<thinking>b</thinking>c"));
    assert_eq!(text, "ac");
    assert_eq!(thinking, "b");
}

#[test]
fn splits_across_chunks() {
    let mut split = ThinkingSplit::new();
    let (t1, th1) = joined(split.push("a<thin"));
    assert_eq!(t1, "a");
    assert_eq!(th1, "");
    let (t2, th2) = joined(split.push("king>reason</think"));
    assert_eq!(t2, "");
    assert_eq!(th2, "reason");
    let (t3, th3) = joined(split.push("ing>tail"));
    assert_eq!(t3, "tail");
    assert_eq!(th3, "");
}

#[test]
fn holds_back_only_tag_prefix() {
    let mut split = ThinkingSplit::new();
    // Trailing "<" could be the start of `<thinking>` — must stay pending.
    let (text, thinking) = joined(split.push("hello <"));
    assert_eq!(text, "hello ");
    assert_eq!(thinking, "");
    let (t2, _) = joined(split.push(" world"));
    assert_eq!(t2, "< world");
}

#[test]
fn flushes_partial_on_finish() {
    let mut split = ThinkingSplit::new();
    let _ = split.push("hello <thin");
    let (text, thinking) = split.finish();
    assert_eq!(text, "<thin");
    assert_eq!(thinking, "");
}

// The short `<think>` form most local reasoning models emit must route to
// thinking, not leak into the answer text.
#[test]
fn splits_short_think_tag() {
    let mut split = ThinkingSplit::new();
    let (text, thinking) = joined(split.push("a<think>b</think>c"));
    assert_eq!(text, "ac");
    assert_eq!(thinking, "b");
}

#[test]
fn splits_reasoning_tag() {
    let mut split = ThinkingSplit::new();
    let (text, thinking) = joined(split.push("x<reasoning>why</reasoning>y"));
    assert_eq!(text, "xy");
    assert_eq!(thinking, "why");
}

// `<think>` must not false-match inside `<thinking>`; the long form still
// pairs with its own `</thinking>` closer.
#[test]
fn long_thinking_tag_still_pairs_correctly() {
    let mut split = ThinkingSplit::new();
    let (text, thinking) = joined(split.push("p<thinking>q</thinking>r"));
    assert_eq!(text, "pr");
    assert_eq!(thinking, "q");
}

// Ambiguous `<think` tail (could be `<think>` or `<thinking>`) is held
// until the next chunk disambiguates.
#[test]
fn holds_ambiguous_think_prefix() {
    let mut split = ThinkingSplit::new();
    let (text, _) = joined(split.push("hi <think"));
    assert_eq!(text, "hi ");
    let (t2, th2) = joined(split.push("ing>deep</thinking> done"));
    assert_eq!(t2, " done");
    assert_eq!(th2, "deep");
}

/// What a chunk held comes back in the order it was written; an empty
/// thought leaves the text on its two sides one piece.
#[test]
fn a_chunk_is_split_in_the_order_it_was_written() {
    let mut split = ThinkingSplit::new();
    assert!(split.push("<think>").is_empty());
    assert_eq!(
        split.push("a</think>b<think>c"),
        [
            Piece::Thinking("a".into()),
            Piece::Text("b".into()),
            Piece::Thinking("c".into()),
        ]
    );
    let mut split = ThinkingSplit::new();
    assert_eq!(split.push("a<think></think>b"), [Piece::Text("ab".into())]);
}

/// A tag's start is looked for at each character, never inside one.
#[test]
fn a_partial_tag_starts_on_a_character() {
    let starts =
        ["é<", "€<thi", "😀", "a😀<", "<é", "é<think"].map(|buf| partial_tag_start(buf, "<think>"));
    assert_eq!(starts, [2, 3, 4, 5, 3, 2]);
}
