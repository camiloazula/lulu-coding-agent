//! The search of a line that has not ended for a unit said again and again.

use super::repeat_lines::is_substantial;
use super::{RepeatRule, RuleHit, MIN_LINE_CHARS};

/// The tail of an unended line that is searched for a repeating unit, in
/// bytes: a unit of up to a fifth of it (a fiftieth in a fence) is found.
const WINDOW: usize = 8192;

/// The earlier places the tail of an unended line is tried against.
const MAX_CANDIDATES: usize = 8;

/// A unit found said `copies` times running at the end of a line.
pub(super) struct Found {
    /// Where the reply is cut, in bytes from the start of the line: where the
    /// unit's second copy began.
    pub(super) cut: usize,
    pub(super) hit: RuleHit,
}

/// The unit that `line` ends in, said at least `copies` times running, if
/// there is one: the last [`WINDOW`] bytes of the line are searched.
pub(super) fn find_unit(line: &str, copies: usize) -> Option<Found> {
    let len = line.len();
    let from = line.ceil_char_boundary(len.saturating_sub(WINDOW));
    let window = &line[from..];
    let bytes = window.as_bytes();
    let end = bytes.len();
    // The last MIN_LINE_CHARS bytes, where they last appeared before.
    let needle = window.ceil_char_boundary(end.checked_sub(MIN_LINE_CHARS)?);
    window[..needle]
        .rmatch_indices(&window[needle..])
        .take(MAX_CANDIDATES)
        .find_map(|(earlier, _)| {
            let period = needle - earlier;
            if period * copies > end {
                return None;
            }
            // How far back the text keeps repeating with this period.
            let mut start = end - period;
            while start > 0 && bytes[start - 1] == bytes[start - 1 + period] {
                start -= 1;
            }
            // (The run may have begun inside a multi-byte character whose
            // last bytes match another's: it begins at the next boundary.)
            let start = window.ceil_char_boundary(start);
            if end - start < copies * period || !is_substantial([&window[start..start + period]]) {
                return None;
            }
            // The smallest unit the run is made of.
            let unit = (1..=period)
                .filter(|unit| period.is_multiple_of(*unit))
                .find(|unit| {
                    window.get(..start + unit).is_some()
                        && (start..end - unit).all(|at| bytes[at] == bytes[at + unit])
                })
                .unwrap_or(period);
            // The run may have begun a few characters early, where the text
            // before it happens to end as the unit does (a sentence's
            // full stop and space): the first copy then ends that much
            // short, so the cut takes in the stops and spaces after it.
            let mut cut = start + unit;
            let limit = start + 2 * unit;
            while cut < limit.min(end) && matches!(bytes[cut], b' ' | b'\t' | b'.' | b'!' | b'?') {
                cut += 1;
            }
            Some(Found {
                cut: from + cut,
                hit: RuleHit {
                    rule: RepeatRule::UnendedLine,
                    period: unit,
                    copies: (end - start) / unit,
                },
            })
        })
}
