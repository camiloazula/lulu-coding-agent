//! A command's output as it arrives (`ToolProgress`): whole lines, within the
//! tool-output budget, and never the wrapper's own working-directory line.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use capabilities_core::ToolProgress;

use super::CWD_MARKER;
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
}

/// One stream's lines, split as the bytes come.
pub(super) struct Lines {
    reporting: Reporting,
    /// The bytes of the line still being written.
    partial: Vec<u8>,
    /// Blank lines read and not yet reported: the wrapper writes a newline
    /// before its working-directory line, so a blank at the end is never
    /// the command's.
    blanks: usize,
}

impl Lines {
    /// Take the next bytes of the stream and report the lines they finish.
    pub(super) fn push(&mut self, bytes: &[u8]) {
        let mut out = String::new();
        for &byte in bytes {
            if byte == b'\n' {
                self.end_line(&mut out, true);
            } else {
                self.partial.push(byte);
                if self.partial.len() >= LONGEST_LINE {
                    self.end_line(&mut out, false);
                }
            }
        }
        self.report(&out);
    }

    /// The stream ended: a last line without its newline is reported too.
    pub(super) fn finish(&mut self) {
        let mut out = String::new();
        if !self.partial.is_empty() {
            self.end_line(&mut out, true);
        }
        self.report(&out);
    }

    fn end_line(&mut self, out: &mut String, whole: bool) {
        let line = String::from_utf8_lossy(&std::mem::take(&mut self.partial)).into_owned();
        if line.starts_with(CWD_MARKER) {
            return;
        }
        if line.trim().is_empty() && whole {
            self.blanks += 1;
            return;
        }
        for _ in 0..std::mem::take(&mut self.blanks) {
            out.push('\n');
        }
        out.push_str(&line);
        if whole {
            out.push('\n');
        }
    }

    /// Report `text` as far as the budget goes.
    fn report(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        let left = &self.reporting.left;
        let mut take = 0;
        let _ = left.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
            take = text.len().min(left);
            Some(left - take)
        });
        let mut end = take;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        if end > 0 {
            self.reporting.progress.report(&text[..end]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines_of(parts: &[&[u8]]) -> String {
        let (progress, mut chunks) = ToolProgress::channel();
        let mut lines = Reporting::new(progress).lines();
        for part in parts {
            lines.push(part);
        }
        lines.finish();
        drop(lines);
        let mut out = String::new();
        while let Ok(chunk) = chunks.try_recv() {
            out.push_str(&chunk);
        }
        out
    }

    #[test]
    fn whole_lines_are_reported_and_a_split_line_waits_for_its_end() {
        assert_eq!(lines_of(&[b"one\ntw", b"o\nthree"]), "one\ntwo\nthree\n");
    }

    #[test]
    fn the_working_directory_line_and_the_blank_before_it_are_not_output() {
        let wrapped = format!("done\n\n{CWD_MARKER}/work\n");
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
    fn both_streams_stop_at_the_budget_on_a_char_boundary() {
        let (progress, mut chunks) = ToolProgress::channel();
        let reporting = Reporting::new(progress);
        let (mut out, mut err) = (reporting.lines(), reporting.lines());
        let row = format!("{}é\n", "e".repeat(99));
        for _ in 0..(BUDGET / 100) {
            out.push(row.as_bytes());
            err.push(row.as_bytes());
        }
        drop((out, err, reporting));
        let mut total = 0;
        while let Ok(chunk) = chunks.try_recv() {
            total += chunk.len();
        }
        assert!(total <= BUDGET && total > BUDGET - 200, "{total}");
    }
}
