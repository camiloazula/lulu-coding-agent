//! The fenced code blocks of Markdown, as lulu reads them.
//!
//! The sanitizer capability cleans a final answer outside its code, and the
//! agent's live stream filter hides leaked markup as it streams; both must
//! agree on where a fence opens and closes, so the rule is kept here, once.

/// An open code fence: its character and how long its run is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeFence {
    marker: char,
    len: usize,
}

impl CodeFence {
    /// The fence `line` opens: three or more backticks or tildes after any
    /// indentation (a fence inside a list item is indented). A backtick
    /// fence's info string cannot hold a backtick.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn opening(line: &str) -> Option<Self> {
        let body = line.trim_start();
        let marker = body.chars().next().filter(|c| matches!(c, '`' | '~'))?;
        let len = body.chars().take_while(|c| *c == marker).count();
        let info = &body[len..];
        (len >= 3 && !(marker == '`' && info.contains('`'))).then_some(Self { marker, len })
    }

    /// Whether `line` closes this fence: a run of its character at least as
    /// long, and nothing after it but whitespace.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn closes(self, line: &str) -> bool {
        let body = line.trim();
        let len = body.chars().take_while(|c| *c == self.marker).count();
        len >= self.len && len == body.chars().count()
    }
}

#[cfg(test)]
mod tests {
    use super::CodeFence;

    #[test]
    fn a_fence_opens_on_three_markers_after_any_indentation() {
        assert!(CodeFence::opening("```rust\n").is_some());
        assert!(CodeFence::opening("   ~~~\n").is_some());
        assert!(CodeFence::opening("``\n").is_none());
        assert!(CodeFence::opening("text ```\n").is_none());
    }

    #[test]
    fn a_backtick_fence_has_no_backtick_in_its_info_string() {
        assert!(CodeFence::opening("```a`b\n").is_none());
        assert!(CodeFence::opening("~~~a`b\n").is_some());
    }

    #[test]
    fn a_fence_closes_on_a_run_at_least_as_long_and_nothing_else() {
        let fence = CodeFence::opening("````\n").expect("opens");
        assert!(fence.closes("````\n"));
        assert!(fence.closes("  `````  \n"));
        assert!(!fence.closes("```\n"));
        assert!(!fence.closes("```` x\n"));
        assert!(!fence.closes("~~~~\n"));
    }
}
