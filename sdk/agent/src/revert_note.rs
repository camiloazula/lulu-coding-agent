//! The note a revert leaves for the model's next request.
//!
//! A revert puts a file back to what the session first saw, so the model's
//! next `edit` or `write` could build on content that is gone. The bundle
//! writes down each revert it performs ([`note`]); the run loop adds one line
//! per revert to the tail of the request that follows ([`pending`]) and takes
//! them once that request is built ([`consumed`]), so a note goes once. The
//! words are [`crate::present::reverted`] and [`crate::present::removed`].
//!
//! The notes are the session's own state, so another session never sees them
//! and a session boundary drops them. Nothing is saved: a note belongs to the
//! request that follows, not to the conversation.

use std::sync::{Mutex, PoisonError};

use capabilities_core::SessionState;

const OWNER: &str = "agent";
const KEY: &str = "revert-notes";

/// A file a revert dealt with: put back, or removed because the session
/// created it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Reverted {
    path: String,
    removed: bool,
}

type Notes = Mutex<Vec<Reverted>>;

/// Write down that `path` was reverted in the session with `state`.
pub(crate) fn note(state: &SessionState, path: &str, removed: bool) {
    let notes = state.get_or_insert_with(OWNER, KEY, Notes::default);
    let mut notes = notes.lock().unwrap_or_else(PoisonError::into_inner);
    // Reverted again before the model heard: only the last says what is so.
    notes.retain(|reverted| reverted.path != path);
    notes.push(Reverted {
        path: path.to_string(),
        removed,
    });
}

/// The words for the notes written down so far, and how many they cover:
/// pass the count to [`consumed`] once the request they went in is built.
pub(crate) fn pending(state: &SessionState) -> Option<(String, usize)> {
    let notes = state.get::<Notes>(OWNER, KEY)?;
    let notes = notes.lock().unwrap_or_else(PoisonError::into_inner);
    if notes.is_empty() {
        return None;
    }
    let lines: Vec<String> = notes
        .iter()
        .map(|reverted| {
            if reverted.removed {
                crate::present::removed(&reverted.path)
            } else {
                crate::present::reverted(&reverted.path)
            }
        })
        .collect();
    Some((lines.join("\n"), notes.len()))
}

/// The first `count` notes went to the model: forget them. A revert that came
/// in meanwhile stays for the next request.
pub(crate) fn consumed(state: &SessionState, count: usize) {
    if let Some(notes) = state.get::<Notes>(OWNER, KEY) {
        let mut notes = notes.lock().unwrap_or_else(PoisonError::into_inner);
        let count = count.min(notes.len());
        notes.drain(..count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_goes_once_and_a_second_revert_of_a_path_replaces_the_first() {
        let state = SessionState::default();
        assert_eq!(pending(&state), None);
        note(&state, "a.rs", false);
        note(&state, "b.rs", true);
        note(&state, "a.rs", false);
        let (words, count) = pending(&state).unwrap();
        assert_eq!(count, 2);
        assert_eq!(
            words,
            format!(
                "{}\n{}",
                crate::present::removed("b.rs"),
                crate::present::reverted("a.rs")
            )
        );
        // A revert that arrives while the request is built is for the next.
        note(&state, "c.rs", false);
        consumed(&state, count);
        let (words, count) = pending(&state).unwrap();
        assert_eq!((words, count), (crate::present::reverted("c.rs"), 1));
        consumed(&state, count);
        assert_eq!(pending(&state), None);
    }
}
