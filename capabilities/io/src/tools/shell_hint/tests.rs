//! The hint to use the structured tools: once a turn, and never for a line a read asked for.

use super::*;

fn same(word: &str) -> String {
    word.to_string()
}

/// The first command that reads or searches gets it, in a turn; the rest
/// do not, and a new turn gets it again. A command that does not only read
/// or search never does, and does not use the turn's one up. What it says
/// is what the line did.
#[test]
fn the_hint_is_said_once_a_turn() {
    let hint = ShellHint::default();
    assert_eq!(hint.hint_for("a", "cargo test", same), None);
    assert_eq!(hint.hint_for("a", "cat > f << 'EOF'\nx\nEOF", same), None);
    // Not "only reads": a redirect to a file, scratch or not, and a line
    // that also removes. None of them uses the turn's one up.
    for line in [
        "ls > /tmp/x",
        "cat a | tee /tmp/copy",
        "ls && rm x",
        "cat f | awk '{print $1}'",
        "ls $(pwd)",
        "echo \"=== poll ===\"; pgrep -f cargo",
    ] {
        assert_eq!(hint.hint_for("a", line, same), None, "{line}");
    }
    let reads = hint.hint_for("a", "cat Cargo.toml", same).expect("reads");
    assert!(reads.contains("only reads"), "{reads}");
    for later in ["ls", "grep -rn x .", "cd /ws\nfind . -name '*.rs'"] {
        assert_eq!(hint.hint_for("a", later, same), None, "{later}");
    }
    // The next turn's first is a search, through a `cd` on its own line and
    // a banner, which the line's first word used to hide.
    let search = hint
        .hint_for(
            "b",
            "cd /ws\necho \"=== x ===\"; grep -rn x . | head -30",
            same,
        )
        .expect("a search through a banner");
    assert!(
        search.contains("`text_search`") && search.contains("`| head -N`"),
        "{search}"
    );
    assert!(!search.contains("only reads"), "{search}");
    assert_eq!(hint.hint_for("b", "ls", same), None);
    // A search that is only part of a line is told too.
    assert!(hint
        .hint_for("c", "cargo build && grep -rn TODO src", same)
        .is_some_and(|said| said.contains("searches files")));
    // Back to an earlier turn: the notes are the latest turn's alone.
    assert!(hint.hint_for("a", "ls", same).is_some());
}

/// A command that names a file the last `read` of which sent the model to
/// the shell is that line, however it is quoted or spelled, and gets no
/// hint and uses none up; a later `read` of the file that went whole lifts
/// it.
#[test]
fn a_line_a_read_asked_for_gets_no_hint() {
    let hint = ShellHint::default();
    hint.record_read("a", "/ws/it's big.log", true);
    let line = "head -n 400 '/ws/it'\\''s big.log' | tail -n 200";
    assert_eq!(hint.hint_for("a", line, same), None);
    assert_eq!(
        hint.hint_for("a", "grep -n ERROR \"/ws/it's big.log\"", same),
        None
    );
    // A relative spelling of it, placed as `read` places a path.
    let place = |word: &str| format!("/ws/{word}");
    hint.record_read("a", "/ws/big.log", true);
    assert_eq!(hint.hint_for("a", "tail -n 20 big.log", place), None);
    // Other files are not covered, and the turn's hint was not spent.
    assert!(hint.hint_for("a", "cat other.txt", place).is_some());
    // Read again, whole: the shell line is no longer what it asked for.
    hint.record_read("b", "/ws/big.log", true);
    hint.record_read("b", "/ws/big.log", false);
    assert!(hint.hint_for("b", "cat /ws/big.log", same).is_some());
    // A new turn forgets what the last one's reads told.
    hint.record_read("c", "/ws/old.log", true);
    assert!(hint.hint_for("d", "cat /ws/old.log", same).is_some());
}
