//! The reasoning-tag splitter: plain text, tags across chunks, held prefixes, flushing.

#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

#[test]
fn passes_plain_text() {
    let mut s = ThinkingSplit::new();
    let (t, th) = s.push("hello world");
    assert_eq!(t, "hello world");
    assert_eq!(th, "");
}

#[test]
fn splits_single_chunk() {
    let mut s = ThinkingSplit::new();
    let (t, th) = s.push("a<thinking>b</thinking>c");
    assert_eq!(t, "ac");
    assert_eq!(th, "b");
}

#[test]
fn splits_across_chunks() {
    let mut s = ThinkingSplit::new();
    let (t1, th1) = s.push("a<thin");
    assert_eq!(t1, "a");
    assert_eq!(th1, "");
    let (t2, th2) = s.push("king>reason</think");
    assert_eq!(t2, "");
    assert_eq!(th2, "reason");
    let (t3, th3) = s.push("ing>tail");
    assert_eq!(t3, "tail");
    assert_eq!(th3, "");
}

#[test]
fn holds_back_only_tag_prefix() {
    let mut s = ThinkingSplit::new();
    // Trailing "<" could be the start of `<thinking>` — must stay pending.
    let (t, th) = s.push("hello <");
    assert_eq!(t, "hello ");
    assert_eq!(th, "");
    let (t2, _) = s.push(" world");
    assert_eq!(t2, "< world");
}

#[test]
fn flushes_partial_on_finish() {
    let mut s = ThinkingSplit::new();
    let _ = s.push("hello <thin");
    let (t, th) = s.finish();
    assert_eq!(t, "<thin");
    assert_eq!(th, "");
}

// The short `<think>` form most local reasoning models emit must route to
// thinking, not leak into the answer text.
#[test]
fn splits_short_think_tag() {
    let mut s = ThinkingSplit::new();
    let (t, th) = s.push("a<think>b</think>c");
    assert_eq!(t, "ac");
    assert_eq!(th, "b");
}

#[test]
fn splits_reasoning_tag() {
    let mut s = ThinkingSplit::new();
    let (t, th) = s.push("x<reasoning>why</reasoning>y");
    assert_eq!(t, "xy");
    assert_eq!(th, "why");
}

// `<think>` must not false-match inside `<thinking>`; the long form still
// pairs with its own `</thinking>` closer.
#[test]
fn long_thinking_tag_still_pairs_correctly() {
    let mut s = ThinkingSplit::new();
    let (t, th) = s.push("p<thinking>q</thinking>r");
    assert_eq!(t, "pr");
    assert_eq!(th, "q");
}

// Ambiguous `<think` tail (could be `<think>` or `<thinking>`) is held
// until the next chunk disambiguates.
#[test]
fn holds_ambiguous_think_prefix() {
    let mut s = ThinkingSplit::new();
    let (t, _) = s.push("hi <think");
    assert_eq!(t, "hi ");
    let (t2, th2) = s.push("ing>deep</thinking> done");
    assert_eq!(t2, " done");
    assert_eq!(th2, "deep");
}
