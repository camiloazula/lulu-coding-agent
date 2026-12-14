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
pub(crate) struct ProgressSink {
    out: Lines,
    err: Lines,
}

impl ProgressSink {
    pub(crate) fn new(progress: ToolProgress) -> Self {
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
mod tests;
