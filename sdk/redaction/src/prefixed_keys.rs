//! A private key whose lines each begin with something that is not the key: the
//! line number of a `read` or `cat -n`, the file and line of a `grep`, the `-`
//! of a diff's removed line, a log's prefix. The secrets guard takes for a key's
//! body only lines of base64 (a comment's or a quote's marks aside), so it finds
//! none of these.
//!
//! What stands before a key's opening is the pattern of the lines after it:
//! a run of digits for any run of digits, blanks for any blanks or none (and the
//! `-` or `+` of a diff among them), `:` and `-` for each other, every other
//! byte for itself. Where the first line after the opening follows only the
//! start of it (`5: KEY="-----BEGIN` then `6: MIIE`), that start is the
//! pattern. The lines are read without it, as one text, and the guard says what
//! in that text is a key: only its private-key spans are kept, and put back
//! where they came from. So an opening that no key follows stays, as it does
//! with nothing before it.
//!
//! An opening with nothing before it is read the same way, its lines without
//! their `\r`: the guard takes a `\r\n` for two line ends, and so misses a key
//! with armour headers (`Proc-Type`, `Version`) written with it.
//!
//! A tab is no line end to the guard, but the `\t` a document writes for one
//! is. A text with tabs is read a second time with each as a line end, so that a
//! key in one column of it (`paste`, `diff -y`) is found in a document's string
//! as it is in the document.
//!
//! A line belongs to one block at most, and following a pattern costs no more
//! than [`MAX_PREFIX`] allows, so a text is read in time linear in its length.
//! Not read: prefixed lines joined by a written `\n`, and prefixes that change
//! in more than digits (a `git blame` over several commits).

use std::sync::OnceLock;

use milo_guards::secrets::{find_spans, Rule, Span};
use regex::Regex;

/// The most bytes before an opening that are read as a line's prefix. A line
/// number, a path or a log's stamp is shorter, and the bound keeps each line
/// after it cheap to follow.
const MAX_PREFIX: usize = 512;

/// What `text_search` writes after the line number of a hit in test code, and
/// not after that of a line of context.
const TEST_MARKER: &[u8] = b" [test]";

/// The private keys of `text` that the guard finds once each line's prefix is
/// off, or once each tab ends a line, as spans of `text`: from the opening to
/// the key's end, what stands between included. Two may overlap.
pub(super) fn find(text: &str) -> Vec<Span> {
    if !text.contains("PRIVATE KEY") && !text.contains("Private-Lines") {
        return Vec::new();
    }
    let mut spans = behind_prefixes(text);
    if text.contains('\t') {
        spans.extend(private_keys(&tabs_as_line_ends(text)));
    }
    spans
}

/// The keys behind a prefix.
fn behind_prefixes(text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut open: Option<KeyBlock> = None;
    let mut at = 0;
    for whole in text.split_inclusive('\n') {
        let line = whole.trim_end_matches(['\n', '\r']);
        let opening = opening_in(line);
        let goes_on = opening.is_none() && open.as_mut().is_some_and(|block| block.take(at, line));
        if !goes_on {
            if let Some(done) = open.take() {
                done.judge(&mut spans);
            }
            open = opening
                .filter(|&opening| opening <= MAX_PREFIX)
                .map(|opening| KeyBlock::new(at, line, opening));
        }
        at += whole.len();
    }
    if let Some(done) = open {
        done.judge(&mut spans);
    }
    spans
}

/// `text` with each tab a line end, byte for byte, so that a span of the one is
/// a span of the other. A number before a tab is blanked: it is what `cat -n`
/// writes, and as a line of base64 it would take a key cut short on into the
/// lines after it.
fn tabs_as_line_ends(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for column in text.split_inclusive('\t') {
        let Some(cell) = column.strip_suffix('\t') else {
            out.push_str(column);
            continue;
        };
        let (above, last) = cell.split_at(cell.rfind('\n').map_or(0, |end| end + 1));
        if last.trim_start().bytes().all(|byte| byte.is_ascii_digit()) {
            out.push_str(above);
            out.extend(std::iter::repeat_n(' ', last.len()));
        } else {
            out.push_str(cell);
        }
        out.push('\n');
    }
    out
}

/// The private keys the guard finds in `text` as it stands.
fn private_keys(text: &str) -> impl Iterator<Item = Span> {
    find_spans(text)
        .into_iter()
        .filter(|span| span.rule == Rule::PrivateKey)
}

/// Where a private key's opening begins in `line`: its `BEGIN` line, or the
/// `Private-Lines:` of a `PuTTY` key file.
fn opening_in(line: &str) -> Option<usize> {
    static RE: OnceLock<Regex> = OnceLock::new();
    if !line.contains("PRIVATE KEY") && !line.contains("Private-Lines") {
        return None;
    }
    let re = RE.get_or_init(|| {
        // Five dashes, or SSH.com's four and a space: a sixth dash before them
        // is the prefix's (a removed line of a diff, a `grep`'s context line).
        #[expect(clippy::expect_used, reason = "a constant pattern, run by the suite")]
        Regex::new(concat!(
            r"(?:-----|---- )BEGIN (?:[A-Z0-9]+ ){0,5}PRIVATE KEY(?: BLOCK)? ?-{4,5}",
            r"|Private-Lines:",
        ))
        .expect("a valid pattern")
    });
    re.find(line).map(|found| found.start())
}

/// The lines from a key's opening on, read without their prefix.
struct KeyBlock<'text> {
    /// What the lines after the opening begin with.
    prefix: &'text str,
    /// Whether a line has said how much of the opening's prefix they carry.
    settled: bool,
    /// Whether the next line begins in the middle, after characters cut out.
    after_cut: bool,
    body: String,
    pieces: Vec<LinePiece>,
}

/// Where one line of a [`KeyBlock`]'s body came from.
struct LinePiece {
    /// Its start in the body.
    at: usize,
    /// Its start in the text.
    from: usize,
}

impl<'text> KeyBlock<'text> {
    /// The block of the line at `at` of the text, its opening at `opening`.
    fn new(at: usize, line: &'text str, opening: usize) -> Self {
        let mut block = Self {
            prefix: &line[..opening],
            settled: false,
            after_cut: false,
            body: String::new(),
            pieces: Vec::new(),
        };
        block.push(at + opening, &line[opening..]);
        block
    }

    /// Add the line at `at` of the text if it is one of the block's. `false`
    /// ends the block.
    fn take(&mut self, at: usize, line: &str) -> bool {
        // A note that lines or characters are left out is not the key's, and
        // the key's lines may go on after it.
        if let Some(omission) = Omission::of(line) {
            self.after_cut = omission == Omission::Characters;
            return true;
        }
        let after_cut = std::mem::take(&mut self.after_cut);
        let skip = match follow(self.prefix, line) {
            Followed::Whole(length) => {
                self.settled = true;
                length
            }
            // A blank line, or one cut short inside its prefix.
            Followed::RanOut => line.len(),
            // The rest of a line whose start was cut out: its last run of
            // base64, whatever is left of its prefix before it.
            Followed::Parted { .. } if after_cut => line.trim_end_matches(is_base64).len(),
            Followed::Parted {
                prefix_len,
                line_len,
            } if !self.settled => {
                self.prefix = &self.prefix[..prefix_len];
                self.settled = true;
                line_len
            }
            Followed::Parted { .. } => return false,
        };
        self.push(at + skip, &line[skip..]);
        true
    }

    fn push(&mut self, from: usize, line: &str) {
        // No key begins or ends on an empty line, so one needs no piece, and a
        // page of blank lines costs no more than their line ends.
        if !line.is_empty() {
            self.pieces.push(LinePiece {
                at: self.body.len(),
                from,
            });
        }
        self.body.push_str(line);
        self.body.push('\n');
    }

    /// Add to `spans` each private key the guard finds in the body, where it
    /// is in the text.
    fn judge(self, spans: &mut Vec<Span>) {
        // A key on the opening's own line is in the text as the guard reads it.
        if self.pieces.len() < 2 {
            return;
        }
        spans.extend(private_keys(&self.body).map(|span| Span {
            rule: Rule::PrivateKey,
            start: self.in_text(span.start),
            end: self.in_text(span.end),
        }));
    }

    /// Where `at` of the body, in a line that is not empty or at its end, is in
    /// the text.
    fn in_text(&self, at: usize) -> usize {
        let upto = self.pieces.partition_point(|piece| piece.at <= at);
        let piece = &self.pieces[upto.saturating_sub(1)];
        piece.from + (at - piece.at)
    }
}

/// A line that says something was left out of the text around it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Omission {
    /// Whole lines: those `read` writes between a file's head and tail, and the
    /// `--` of `grep` and `text_search`.
    Lines,
    /// Characters, so the next line may begin in the middle: the marker of a
    /// clamped excerpt, of an offloaded result or of a long command's output.
    Characters,
}

impl Omission {
    fn of(line: &str) -> Option<Self> {
        // Whether the line is `before`, a count and `after`.
        let counts = |before: &str, after: &str| {
            line.strip_prefix(before)
                .and_then(|rest| rest.strip_suffix(after))
                .is_some_and(|count| count.bytes().all(|byte| byte.is_ascii_digit()))
        };
        if line == "--"
            || counts("--- (", " lines elided) ---")
            || counts("--- last ", " lines ---")
        {
            Some(Self::Lines)
        } else if line.starts_with("…[")
            || line.starts_with("[… ")
            || counts("[", " bytes omitted]")
        {
            Some(Self::Characters)
        } else {
            None
        }
    }
}

/// How a line follows a prefix.
enum Followed {
    /// All of it: this many bytes of the line are its prefix.
    Whole(usize),
    /// The line ended first.
    RanOut,
    /// Only so far: the last place, in each, after a separator or a mark
    /// where the two still agreed.
    Parted { prefix_len: usize, line_len: usize },
}

fn follow(prefix: &str, line: &str) -> Followed {
    let (prefix, line) = (prefix.as_bytes(), line.as_bytes());
    let (mut want, mut have) = (0, 0);
    let (mut prefix_len, mut line_len) = (0, 0);
    while let Some(&byte) = prefix.get(want) {
        let is_blank = |byte: &u8| matches!(byte, b' ' | b'\t');
        if is_blank(&byte) {
            want += run(&prefix[want..], is_blank);
            have += run(&line[have..], is_blank);
            // Where the opening is a diff's context line, a changed line of the
            // body has its sign among these blanks. Not where the prefix goes on
            // with one itself, as a time zone does.
            if !matches!(prefix.get(want), Some(b'+' | b'-')) && is_signed(&line[have..]) {
                have += 1;
                if want < prefix.len() {
                    have += run(&line[have..], is_blank);
                }
            }
        } else {
            let Some(&found) = line.get(have) else {
                return Followed::RanOut;
            };
            if byte.is_ascii_digit() && found.is_ascii_digit() {
                want += run(&prefix[want..], u8::is_ascii_digit);
                have += run(&line[have..], u8::is_ascii_digit);
                want += test_marker(&prefix[want..]);
                have += test_marker(&line[have..]);
                continue;
            }
            let is_separator = |byte: u8| matches!(byte, b':' | b'-');
            if byte != found && !(is_separator(byte) && is_separator(found)) {
                return Followed::Parted {
                    prefix_len,
                    line_len,
                };
            }
            want += 1;
            have += 1;
        }
        if byte.is_ascii() && !byte.is_ascii_alphanumeric() {
            (prefix_len, line_len) = (want, have);
        }
    }
    Followed::Whole(have)
}

/// How many bytes from the start of `bytes` are `of_the_run`.
fn run(bytes: &[u8], of_the_run: impl Fn(&u8) -> bool) -> usize {
    bytes.iter().take_while(|byte| of_the_run(byte)).count()
}

fn test_marker(bytes: &[u8]) -> usize {
    if bytes.starts_with(TEST_MARKER) {
        TEST_MARKER.len()
    } else {
        0
    }
}

/// Whether `rest` of a line begins with a diff's sign. Four or five dashes are
/// an `END` line's own.
fn is_signed(rest: &[u8]) -> bool {
    rest.starts_with(b"+") || !matches!(run(rest, |&byte| byte == b'-'), 0 | 4 | 5)
}

fn is_base64(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '+' | '/' | '=')
}

#[cfg(test)]
mod tests;
