//! An edit planned before it is written: the one place `old` occurs, and
//! the text with it replaced.

use super::{SandboxError, SandboxResult};

/// The byte span of `old` in `text` when it occurs exactly once.
///
/// An exact match wins. Failing that, both sides are compared with all
/// whitespace removed: a model that re-types a method chain on one line
/// (`.min().unwrap_or(0)`) still finds the two-line original, and the span it
/// gets back is the original text, so the replacement lands where the model
/// meant it. Ambiguity and absence are reported the same way in both modes.
pub(crate) fn locate_unique(text: &str, old: &str) -> SandboxResult<(usize, usize)> {
    match text
        .match_indices(old)
        .map(|(at, _)| at)
        .collect::<Vec<_>>()[..]
    {
        [] => {}
        [at] => return Ok((at, at + old.len())),
        ref many => return Err(SandboxError::Ambiguous(many.len())),
    }
    let (dense, offsets) = strip_whitespace(text);
    let needle = strip_whitespace(old).0;
    if needle.is_empty() {
        return Err(SandboxError::PatternNotFound);
    }
    let hits: Vec<usize> = dense.match_indices(&needle).map(|(at, _)| at).collect();
    match hits[..] {
        [] => Err(SandboxError::PatternNotFound),
        [at] => {
            let start = offsets[at];
            let last = offsets[at + needle.len() - 1];
            Ok((start, last + char_len_at(text, last)))
        }
        ref many => Err(SandboxError::Ambiguous(many.len())),
    }
}

/// `bytes` (a file's content) with `old` replaced by `new`: the text an `edit`
/// writes, or why it cannot.
pub(crate) fn plan_edit(bytes: Vec<u8>, old: &str, new: &str) -> SandboxResult<String> {
    let text = String::from_utf8(bytes)?;
    let (start, end) = locate_unique(&text, old)?;
    let mut new_text = String::with_capacity(text.len() + new.len());
    new_text.push_str(&text[..start]);
    new_text.push_str(new);
    new_text.push_str(&text[end..]);
    Ok(new_text)
}

/// `text` without any whitespace, plus, for every byte of the result, the
/// byte offset in `text` of the character it came from.
fn strip_whitespace(text: &str) -> (String, Vec<usize>) {
    let mut dense = String::with_capacity(text.len());
    let mut offsets = Vec::with_capacity(text.len());
    for (at, ch) in text.char_indices() {
        if !ch.is_whitespace() {
            dense.push(ch);
            for _ in 0..ch.len_utf8() {
                offsets.push(at);
            }
        }
    }
    (dense, offsets)
}

fn char_len_at(text: &str, at: usize) -> usize {
    text[at..].chars().next().map_or(1, char::len_utf8)
}
