//! What `edit` and `write` do with a redaction mark.
//!
//! A model reads `[redacted:<rule>]` where a secret was hidden from it. The
//! file holds the secret, not the mark, so text with the mark in it matches
//! nothing, and written to the file it would replace the secret. A file may
//! keep the marks it holds (a test of the scrub, a doc), and get no more.

use std::collections::HashMap;

use schemars::JsonSchema;
use serde::Serialize;

use crate::response::ToolResponse;

/// The file a mark would be written to, as it is now.
#[derive(Clone, Copy)]
pub(crate) enum Target<'a> {
    /// No file is there.
    NewFile,
    /// The file's bytes. Empty for one that was not read: its marks are not
    /// known, so it is judged as holding none.
    Holding(&'a [u8]),
}

/// Why an `edit` found no `old_str` in `path`, whose text is `held`, when
/// `old_str` has a mark the file does not. `hint` follows when the whole fits
/// in an error: cut short, it could leave half of a secret for the scrub.
pub(crate) fn unmatched(old_str: &str, held: &str, path: &str, hint: &str) -> Option<String> {
    let mark = redaction::find_marks(old_str).find(|mark| !held.contains(mark))?;
    let mut said = format!(
        "old_str holds {mark}, a mark for text hidden from you: the file holds something else \
         there. Pick an old_str that leaves that part out. Not found in {path}; no changes made"
    );
    if said.len() + hint.len() <= capabilities_core::MAX_ERROR_BYTES {
        said.push_str(hint);
    }
    Some(said)
}

/// The refusal of the argument `name` when `after`, the file at `path` as it
/// would be, holds more of some mark than `target` does now.
pub(crate) fn refusal<T>(
    name: &str,
    after: &str,
    target: Target<'_>,
    path: &str,
) -> Option<ToolResponse<T>>
where
    T: JsonSchema + Serialize + Clone,
{
    redaction::find_marks(after).next()?;
    let held = match target {
        Target::NewFile => &[],
        Target::Holding(bytes) => bytes,
    };
    let mark = added(after, &String::from_utf8_lossy(held))?.to_owned();
    let said = match target {
        Target::NewFile => format!(
            "{name} holds {mark}, a mark for hidden text: the new file would hold the mark, not \
             the real text. Build a literal mark (a test, a doc) from parts, or write it with a \
             command. No changes made to {path}"
        ),
        Target::Holding(_) => format!(
            "{name} holds {mark}, a mark for hidden text: the file would hold the mark, not the \
             real text. Edit only the lines around it, or let a command pass the value along; \
             build a literal mark from parts. No changes made to {path}"
        ),
    };
    Some(ToolResponse::error("a mark for hidden text", said))
}

/// The first mark of which `after` holds more than `before` does.
fn added<'a>(after: &'a str, before: &str) -> Option<&'a str> {
    let mut spare: HashMap<&str, usize> = HashMap::new();
    for mark in redaction::find_marks(before) {
        *spare.entry(mark).or_default() += 1;
    }
    redaction::find_marks(after).find(|mark| match spare.get_mut(mark) {
        Some(left) if *left > 0 => {
            *left -= 1;
            false
        }
        _ => true,
    })
}

#[cfg(test)]
mod tests;
