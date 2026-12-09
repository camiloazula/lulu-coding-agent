//! Watching a tool call's arguments as they stream (#889).
//!
//! A model that opens a call and then loops inside an argument never closes
//! it: session 1ead766d's model wrote `grep -rn --include=*.rs -E "` and went
//! on to the length limit, 40,960 tokens, 81,500 characters, twice. The text
//! watch is off once a call has begun (a call's arguments legitimately
//! repeat), so this one watches the arguments themselves for the one shape a
//! loop has: the arguments end in one unit said [`ARGS_LOOP_COPIES`] times or
//! more, back to back, over at least [`ARGS_LOOP_MIN_BYTES`] bytes. A unit of
//! one character needs 512 copies; one of 64 bytes needs 8.
//!
//! What is written into a file (the tools that write one, by identity) is not
//! watched: a fixture, a table or a long run of one character is a good
//! argument there, and a write that loops is ended by the length limit and the
//! silence watch. Nor is a `bash` call with a here-document in it (`<<`): the
//! heredoc is how a file is written from the shell. A tool the run does not
//! know by identity (an MCP tool) is not watched either.

/// The copies of one unit, back to back, that make a loop.
pub(super) const ARGS_LOOP_COPIES: usize = 8;

/// The bytes a loop must span, whatever the size of its unit.
pub(super) const ARGS_LOOP_MIN_BYTES: usize = 512;

/// The longest unit looked for. A loop of a bigger unit is the length limit's
/// to end: it takes `ARGS_LOOP_COPIES` copies of it to be one.
const MAX_UNIT: usize = 2048;

/// How much of the end of the arguments is kept to search: room for
/// [`ARGS_LOOP_COPIES`] copies of the longest unit.
const WINDOW: usize = MAX_UNIT * ARGS_LOOP_COPIES;

/// New bytes between one search and the next. A loop is found a few dozen
/// bytes late at most.
const SEARCH_STEP: usize = 64;

/// One call's arguments, read for a loop as the pieces arrive.
#[derive(Debug, Default)]
pub(super) struct ArgsRepeatWatch {
    /// The end of the arguments so far, at most about two windows.
    tail: Vec<u8>,
    /// New bytes since the last search.
    unsearched: usize,
    /// A `bash` call: a here-document stands the watch down.
    shell: bool,
    stood_down: bool,
}

impl ArgsRepeatWatch {
    /// A watch on the arguments of a call; `shell` for the shell tool.
    pub(super) fn new(shell: bool) -> Self {
        Self {
            shell,
            ..Self::default()
        }
    }

    /// The next piece of the arguments. `Some((copies, bytes))` when they now
    /// end in a loop: the unit's copies and the bytes the loop spans.
    pub(super) fn feed(&mut self, fragment: &str) -> Option<(usize, usize)> {
        if self.stood_down || fragment.is_empty() {
            return None;
        }
        let before = self.tail.len();
        self.tail.extend_from_slice(fragment.as_bytes());
        if self.shell && has_heredoc(&self.tail, before) {
            self.stood_down = true;
            self.tail = Vec::new();
            return None;
        }
        if self.tail.len() > 2 * WINDOW {
            self.tail.drain(..self.tail.len() - WINDOW);
        }
        self.unsearched += fragment.len();
        if self.unsearched < SEARCH_STEP {
            return None;
        }
        self.unsearched = 0;
        loop_at_end(&self.tail)
    }
}

/// Whether the bytes from `before` (less one, a `<<` may straddle the
/// boundary) hold a here-document operator.
fn has_heredoc(bytes: &[u8], before: usize) -> bool {
    bytes[before.saturating_sub(1)..]
        .windows(2)
        .any(|pair| pair == b"<<")
}

/// The smallest unit the end of `bytes` is made of, said enough times to be a
/// loop: `(copies, bytes spanned)`.
fn loop_at_end(bytes: &[u8]) -> Option<(usize, usize)> {
    let end = bytes.len();
    for unit in 1..=MAX_UNIT {
        if ARGS_LOOP_COPIES * unit > end {
            break;
        }
        // The bytes a loop of this unit has to span: eight copies, and 512
        // bytes however small the unit.
        let wanted = ARGS_LOOP_COPIES.max(ARGS_LOOP_MIN_BYTES.div_ceil(unit)) * unit;
        if wanted > end {
            continue;
        }
        // How far back from the end each byte repeats the one a unit before it.
        let mut run = 0;
        while run + unit < end && bytes[end - 1 - run] == bytes[end - 1 - run - unit] {
            run += 1;
        }
        let span = run + unit;
        if span >= wanted {
            return Some((span / unit, span));
        }
    }
    None
}

#[cfg(test)]
mod tests {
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
}
