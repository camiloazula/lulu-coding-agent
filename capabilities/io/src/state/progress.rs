//! A command's output as it arrives (`ToolProgress`): whole lines, within the
//! tool-output budget, and never the wrapper's own working-directory line.
//!
//! Everything here is bounded by the budget: once it is spent a stream's bytes
//! are not looked at again, and neither a run of blank lines nor a line without
//! its newline is held past it.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use capabilities_core::ToolProgress;

use super::{CWD_MARKER, PIPE_MARKER};
use crate::format::MAX_EXCERPT_CHARS;

/// Bytes of output a command reports while it runs, both streams together:
/// the same budget its result is clamped to. The rest shows when it ends.
const BUDGET: usize = MAX_EXCERPT_CHARS;

/// The longest line held back waiting for its newline; a longer one is
/// reported as it stands (a command that prints bytes, not lines).
const LONGEST_LINE: usize = 4096;

/// What the two streams of one command share: where lines go, and how much of
/// the budget is left.
#[derive(Clone)]
pub(super) struct Reporting {
    progress: ToolProgress,
    left: Arc<AtomicUsize>,
}

impl Reporting {
    pub(super) fn new(progress: ToolProgress) -> Self {
        Self {
            progress,
            left: Arc::new(AtomicUsize::new(BUDGET)),
        }
    }

    /// A reader for one stream of the command.
    pub(super) fn lines(&self) -> Lines {
        Lines {
            reporting: self.clone(),
            partial: Vec::new(),
            blanks: 0,
        }
    }

    fn left(&self) -> usize {
        self.left.load(Ordering::Relaxed)
    }
}

/// One stream's lines, split as the bytes come.
pub(super) struct Lines {
    reporting: Reporting,
    /// The bytes of the line still being written.
    partial: Vec<u8>,
    /// Blank lines read and not yet reported: the wrapper writes a newline
    /// before its working-directory line, so a blank at the end is never
    /// the command's. Never more than the budget has left.
    blanks: usize,
}

impl Lines {
    /// Take the next bytes of the stream and report the lines they finish.
    pub(super) fn push(&mut self, bytes: &[u8]) {
        let mut out = String::new();
        for &byte in bytes {
            if self.reporting.left() == 0 {
                // Nothing more is shown: the bytes are not looked at.
                self.partial.clear();
                self.blanks = 0;
                break;
            }
            if byte == b'\n' {
                self.end_line(&mut out);
            } else {
                self.partial.push(byte);
                if self.partial.len() >= LONGEST_LINE {
                    self.split_long(&mut out);
                }
            }
        }
        self.report(&out);
    }

    /// The stream ended: a last line without its newline is reported too.
    pub(super) fn finish(&mut self) {
        if self.reporting.left() == 0 {
            return;
        }
        let mut out = String::new();
        if !self.partial.is_empty() {
            self.end_line(&mut out);
        }
        self.report(&out);
    }

    /// A line of `LONGEST_LINE` bytes and no newline yet: report it up to its
    /// last space when it has one (a token is never cut in two, so a secret
    /// stays whole for the scrub), else up to its last whole character, and
    /// keep the rest for the next line.
    fn split_long(&mut self, out: &mut String) {
        let cut = self
            .partial
            .iter()
            .rposition(|byte| *byte == b' ' || *byte == b'\t')
            .map_or_else(|| whole_chars(&self.partial), |at| at + 1);
        let rest = self.partial.split_off(cut);
        self.push_line(out, false);
        self.partial = rest;
    }

    fn end_line(&mut self, out: &mut String) {
        let line = String::from_utf8_lossy(&self.partial);
        if line.starts_with(CWD_MARKER) || line.starts_with(PIPE_MARKER) {
            self.partial.clear();
            return;
        }
        if line.trim().is_empty() {
            self.partial.clear();
            self.blanks += 1;
            if self.blanks >= self.reporting.left() {
                // The blanks alone would fill what is left: the budget is
                // spent, and nothing more is held or looked at.
                self.reporting.left.store(0, Ordering::Relaxed);
                self.reporting.progress.report_spent("");
                self.blanks = 0;
            }
            return;
        }
        self.push_line(out, true);
    }

    /// Move the held line (and the blank lines before it) to `out`.
    fn push_line(&mut self, out: &mut String, whole: bool) {
        let line = String::from_utf8_lossy(&std::mem::take(&mut self.partial)).into_owned();
        for _ in 0..std::mem::take(&mut self.blanks) {
            out.push('\n');
        }
        out.push_str(&line);
        if whole {
            out.push('\n');
        }
    }

    /// Report `text` if it fits what is left of the budget, line by line: a
    /// line that does not fit is not cut (a cut secret would escape the
    /// scrub), and the budget is spent.
    fn report(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        let mut shown = 0;
        for line in text.split_inclusive('\n') {
            if line.len() > self.reporting.left() {
                break;
            }
            self.reporting.left.fetch_sub(line.len(), Ordering::Relaxed);
            shown += line.len();
        }
        let spent = shown < text.len() || self.reporting.left() == 0;
        if spent {
            self.reporting.left.store(0, Ordering::Relaxed);
            self.reporting.progress.report_spent(&text[..shown]);
        } else {
            self.reporting.progress.report(&text[..shown]);
        }
    }
}

/// The length of the longest prefix of `bytes` that does not end inside a
/// character (all of it when the bytes are not UTF-8).
fn whole_chars(bytes: &[u8]) -> usize {
    match std::str::from_utf8(bytes) {
        Err(error) if error.error_len().is_none() => error.valid_up_to(),
        _ => bytes.len(),
    }
}

/// The two streams of a run, reported as lines to the call that holds it.
pub(super) struct ProgressSink {
    out: Lines,
    err: Lines,
}

impl ProgressSink {
    pub(super) fn new(progress: ToolProgress) -> Self {
        let reporting = Reporting::new(progress);
        Self {
            out: reporting.lines(),
            err: reporting.lines(),
        }
    }
}

impl capabilities_core::jobs::Sink for ProgressSink {
    fn bytes(&mut self, stream: capabilities_core::jobs::Stream, bytes: &[u8]) {
        match stream {
            capabilities_core::jobs::Stream::Out => self.out.push(bytes),
            capabilities_core::jobs::Stream::Err => self.err.push(bytes),
        }
    }

    fn finish(&mut self) {
        self.out.finish();
        self.err.finish();
    }
}

#[cfg(test)]
mod tests {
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
}
