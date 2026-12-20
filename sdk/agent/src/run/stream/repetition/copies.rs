//! How much of a reply makes a loop: the sizes a unit must have, and the
//! copies of it a rule takes, by where the unit stands.

/// A line with fewer non-space characters than this may repeat freely: a
/// heading, a bullet, a table cell, a `}`. A block of short lines must say at
/// least this much together to be read as a loop.
pub(super) const MIN_LINE_CHARS: usize = 60;

/// A repeating unit made of fewer different words than this is a rule, a run
/// of one word or a row of numbers, not a thought said again.
pub(super) const MIN_UNIT_WORDS: usize = 5;

/// Copies of a block, back to back, that make a loop.
pub(super) const COPIES: usize = 3;

/// Copies that make a loop inside a fenced code block, whatever the shape (a
/// block, a line, a unit on one unended line), and of a block with a line of
/// fenced code in it (a fence marker is one) and no prose line of its own long
/// enough to count. Far more than outside one, because a cut there costs the
/// rest of the answer (the fence reads as open to the end of the cut, and what
/// follows it, an analysis of the output, is lost) while a loop is not hurt by
/// being let run: it goes on to the length limit, the reply budget (a share of
/// the window: about 2048 tokens, 8 KB, on an 8K window, up to 32,768), and may
/// be continued once. Fifty copies of the smallest unit (a 60-character line,
/// about 15 tokens) is about 3 KB, well inside that, and it is more than a
/// fixture, a requested log, a list of identical entries or a table of cases
/// has. The price is that a block of more than about a fiftieth of the reply
/// budget (160 bytes at 2048 tokens, 2.6 KB at 32,768; twice that with the
/// continuation) looped inside a fence never reaches fifty copies before the
/// limit and is not cut.
pub(super) const COPIES_IN_FENCE: usize = 50;

/// Copies of one short line, back to back, that make a loop outside a fenced
/// code block.
pub(super) const SINGLE_LINE_COPIES: usize = 12;

/// Copies of a light block (a line, or a few, in fewer than
/// [`MIN_UNIT_WORDS`] different words: a bullet of one name, a `}`, a rule),
/// back to back, that make a loop outside a fenced code block. A list of one
/// item thirty times is a refrain someone asked for, and code closes no more
/// than a few dozen braces in a row (each differently indented, but the words
/// are compared, not the spaces, so to this they are one `}` said again); a
/// hundred copies of one short line is a kilobyte or so, a few hundred
/// tokens, where session 1ead766d's loop ran to 40,960.
pub(super) const LIGHT_COPIES: usize = 100;

/// [`LIGHT_COPIES`] inside a fenced code block, where a fixture or a quoted
/// log may hold the same short row hundreds of times (a table of 512 zeros,
/// one to a line); a thousand copies of a ten-byte row is still only ten
/// kilobytes or so.
pub(super) const LIGHT_COPIES_IN_FENCE: usize = 1000;

/// Bytes of whitespace back to back that make a loop wherever they stand:
/// blank lines, spaces, tabs. Code keeps a few blank lines between blocks and
/// indents a line by a few dozen spaces at most; two kilobytes of nothing is
/// a model stuck emitting newlines (about 500 tokens of them, seconds at a
/// local model's speed, where the length limit took ten minutes).
pub(super) const MAX_BLANK_RUN: usize = 2048;

/// Copies of a unit on one unended line that make a loop outside a fenced code
/// block. More than for lines: such a loop costs only the tokens it takes to
/// say them again.
pub(super) const UNBROKEN_COPIES: usize = 5;

/// The most bytes a block of lines may have (the words of its lines, spaced
/// singly). The block is the unit of a loop, and one that says more than 4 KB
/// is a listing or a table more than a thought said again: three copies of it
/// would be 12 KB, a quarter of a long reply's budget, said before it is cut.
/// A model that loops on a unit that long is stopped by the length limit, as
/// one that loops inside a fence is.
pub(super) const MAX_BLOCK_BYTES: usize = 4096;

/// The most lines a block may have. The search for a block runs at each line
/// that ends and tries each size up to this, and the cost of a size is one
/// comparison of the 64-bit hash of the line just ended with that of the one a
/// block before it (the count of how far it has held is kept from the line
/// before, `BlockRuns`): 256 integer comparisons at a line end, however long
/// the lines are and whatever the reply repeats. 256 lines of 16 bytes fill [`MAX_BLOCK_BYTES`]; a
/// block of shorter lines is a table or a list.
pub(super) const MAX_BLOCK_LINES: usize = 256;

/// Bytes after which a tool call written as text that has not closed
/// (`</function>`, `</tool_call>`) is read as a fence is: its lines take the
/// copies of a fence and a long unended line is searched. A call that long
/// with no end is more likely a loop in its argument than a file written.
pub(super) const CALL_BYTES: usize = 8192;

/// An unended line is searched each time it has grown this many bytes (the
/// verdict is then the same however the stream is cut into pieces).
pub(super) const UNBROKEN_STEP: usize = 16;
