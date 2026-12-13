//! The watch on streamed arguments: a loop found, ordinary text, here documents, the tail.

use std::fmt::Write as _;

use super::*;

/// The pieces of `text`, `step` bytes at a time, until the watch says a
/// loop; the bytes fed by then and the loop it reports.
fn fed_until_loop(
    watch: &mut ArgsRepeatWatch,
    text: &str,
    step: usize,
) -> Option<(usize, (usize, usize))> {
    let mut fed = 0;
    for piece in text.as_bytes().chunks(step) {
        fed += piece.len();
        let piece = std::str::from_utf8(piece).expect("ascii");
        if let Some(found) = watch.feed(piece) {
            return Some((fed, found));
        }
    }
    None
}

#[test]
fn a_unit_said_over_and_over_in_an_unclosed_argument_is_a_loop() {
    let opening = r#"{"command":"grep -rn --include=*.rs -E \""#;
    let unit = "(eval|exec|run)|";
    let text = format!("{opening}{}", unit.repeat(200));
    let mut watch = ArgsRepeatWatch::new(true);
    let (fed, (copies, bytes)) = fed_until_loop(&mut watch, &text, 7).expect("a loop is found");
    assert!(copies >= ARGS_LOOP_COPIES);
    assert!(bytes >= ARGS_LOOP_MIN_BYTES);
    // Found within a few copies of the minimum, not at the end.
    assert!(
        fed < opening.len() + ARGS_LOOP_MIN_BYTES + 2 * SEARCH_STEP + 3 * unit.len(),
        "{fed}"
    );
}

/// A unit of one byte takes 512 copies, a long one takes eight.
#[test]
fn the_copies_a_loop_needs_fall_as_the_unit_grows() {
    assert_eq!(loop_at_end("a".repeat(511).as_bytes()), None);
    assert_eq!(loop_at_end("a".repeat(512).as_bytes()), Some((512, 512)));
    let unit = "abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-_"; // 64 bytes
    assert_eq!(loop_at_end(unit.repeat(7).as_bytes()), None);
    assert_eq!(loop_at_end(unit.repeat(8).as_bytes()), Some((8, 512)));
    let long = "x".repeat(300) + "y";
    assert_eq!(loop_at_end(long.repeat(8).as_bytes()), Some((8, 2408)));
}

#[test]
fn a_loop_is_found_at_the_end_of_other_text() {
    let text = format!("{{\"command\":\"echo {}", "ab".repeat(300));
    assert_eq!(loop_at_end(text.as_bytes()), Some((300, 600)));
}

#[test]
fn ordinary_arguments_are_not_a_loop() {
    let command = r#"{"command":"cargo test -p agent --lib runtime 2>&1 | tail -40 && git status --short && grep -rn \"TODO\" sdk/ capabilities/ | head -20"}"#;
    assert_eq!(loop_at_end(command.as_bytes()), None);
    // Seven copies of a long unit, then something else.
    let seven = format!("{}end", "a long unit of text, said again. ".repeat(7));
    assert_eq!(loop_at_end(seven.as_bytes()), None);
    // Many different lines.
    let mut lines = String::new();
    for n in 0..400 {
        let _ = write!(lines, "line {n}\\n");
    }
    assert_eq!(loop_at_end(lines.as_bytes()), None);
}

#[test]
fn a_here_document_stands_the_watch_down_even_across_pieces() {
    let mut watch = ArgsRepeatWatch::new(true);
    assert_eq!(watch.feed(r#"{"command":"cat > a.txt <"#), None);
    assert_eq!(watch.feed("<'EOF'\\n"), None);
    let body = "same line of a fixture here\\n".repeat(100);
    assert_eq!(fed_until_loop(&mut watch, &body, 50), None);
    // Another tool's `<<` is only text.
    let mut other = ArgsRepeatWatch::new(false);
    assert_eq!(other.feed(r#"{"pattern":"<<"#), None);
    assert!(fed_until_loop(&mut other, &body, 50).is_some());
}

#[test]
fn the_kept_tail_is_bounded() {
    let mut watch = ArgsRepeatWatch::new(false);
    let mut n = 0_u64;
    for _ in 0..20_000 {
        n += 1;
        // Never periodic: each piece differs.
        assert_eq!(watch.feed(&format!("{n:x},")), None);
    }
    assert!(watch.tail.len() <= 2 * WINDOW, "{}", watch.tail.len());
}
