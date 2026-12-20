//! The finished lines of a reply, and how far each size of block has been
//! coming round, for the search for a block of lines said again.

use std::collections::HashSet;

use super::MAX_BLOCK_LINES;

/// A finished line: its words as lines are compared (lower case, spaced
/// singly, without the punctuation at their edges), where it began in the
/// reply, how many characters it says, whether it is in a fenced code block
/// or is a fence marker, whether a blank line stood before it, and, for a
/// line of prose long enough to count, the words as it said them.
pub(super) struct FinishedLine {
    pub(super) words: String,
    pub(super) at: usize,
    pub(super) solid: usize,
    pub(super) fenced: bool,
    pub(super) after_blank: bool,
    pub(super) said_as: String,
}

/// Every finished line of a reply but the blank ones outside a fence, and how
/// far each size of block has been coming round in them.
#[derive(Default)]
pub(super) struct ReplyLines {
    lines: Vec<FinishedLine>,
    pub(super) runs: BlockRuns,
    /// A blank line stood before the line being streamed (outside a fence).
    pub(super) after_blank: bool,
}

impl ReplyLines {
    /// Add a finished line to the end.
    pub(super) fn push(&mut self, line: FinishedLine) {
        self.lines.push(line);
        self.runs.line_added(&self.lines);
    }
}

impl std::ops::Deref for ReplyLines {
    type Target = [FinishedLine];

    fn deref(&self) -> &[FinishedLine] {
        &self.lines
    }
}

/// A line that has ended: its words as lines are compared, where it began, the
/// indentation it had, and where it stood among the fences.
pub(super) struct EndedLine<'a> {
    pub(super) line: &'a str,
    pub(super) words: String,
    pub(super) at: usize,
    pub(super) indent: usize,
    pub(super) in_fence: bool,
    pub(super) at_fence: bool,
}

/// The non-space characters of the different lines, and the different words,
/// of `lines`. A line said twice in a block is counted once: a block that
/// repeats one short line says no more than that line.
pub(super) fn size_of_block(lines: &[FinishedLine]) -> (usize, usize) {
    let mut chars = 0;
    let mut seen = HashSet::new();
    let mut words = HashSet::new();
    for line in lines {
        if seen.insert(line.words.as_str()) {
            chars += line.solid;
        }
        words.extend(line.words.split_whitespace());
    }
    (chars, words.len())
}

/// For each block size, the lines at the end of the reply that say what the
/// line a block before them said: a block of `size` lines has come round `n`
/// times when this is at least `(n - 1) * size`. One comparison per size at
/// each line that ends, so the search at a line end costs no more than the
/// sizes it tries.
pub(super) struct BlockRuns {
    runs: Vec<usize>,
}

impl Default for BlockRuns {
    fn default() -> Self {
        Self {
            runs: vec![0; MAX_BLOCK_LINES],
        }
    }
}

impl BlockRuns {
    /// A line was added to the end of `lines`.
    pub(super) fn line_added(&mut self, lines: &[FinishedLine]) {
        let Some(last) = lines.last() else {
            return;
        };
        for (index, run) in self.runs.iter_mut().enumerate() {
            let size = index + 1;
            let same = lines.len() > size && lines[lines.len() - 1 - size].words == last.words;
            *run = if same { *run + 1 } else { 0 };
        }
    }

    /// Whether the last `copies` copies of a block of `size` lines are the
    /// same lines (a block of `size` lines ends the reply).
    pub(super) fn comes_round(&self, size: usize, copies: usize) -> bool {
        self.runs[size - 1] >= (copies - 1) * size
    }

    /// Whether the last `size` lines are a block of `root` lines said again
    /// (and again): a block that is a smaller one repeated.
    pub(super) fn is_smaller_block_repeated(&self, root: usize, size: usize) -> bool {
        self.runs[root - 1] + root >= size
    }
}
