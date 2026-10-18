//! The note a revert leaves for the model's next request.
//!
//! A revert puts a file back to what the session first saw, so the model's
//! next `edit` or `write` could build on content that is gone. The bundle
//! writes down each revert it performs ([`note`]); the run loop adds one line
//! per revert to the tail of the request that follows ([`pending`]) and
//! forgets them once the model has answered that request ([`delivered`]). A
//! request that gets no answer (a failed or cancelled stream, a retry, a
//! thinking cut-off that asks again) leaves them for the next one, so the
//! model is told once it has heard. The words are [`crate::present::reverted`]
//! and [`crate::present::removed`].
//!
//! The notes are the session's own state, so another session never sees them
//! and a session boundary drops them. Nothing is saved: a note belongs to the
//! request that follows, not to the conversation, so compaction, which
//! rewrites the saved conversation only, leaves them alone.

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

#[derive(Default)]
struct Notes {
    list: Vec<Reverted>,
    /// How many of the first `list` went in the request last built.
    sent: usize,
}

type Store = Mutex<Notes>;

/// Write down that `path` was reverted in the session with `state`.
pub(crate) fn note(state: &SessionState, path: &str, removed: bool) {
    let notes = state.get_or_insert_with(OWNER, KEY, Store::default);
    let mut notes = notes.lock().unwrap_or_else(PoisonError::into_inner);
    // Reverted again before the model heard: only the last says what is so.
    if let Some(at) = notes.list.iter().position(|found| found.path == path) {
        notes.list.remove(at);
        if at < notes.sent {
            notes.sent -= 1;
        }
    }
    notes.list.push(Reverted {
        path: path.to_string(),
        removed,
    });
}

/// The words for the notes written down so far, for the request being built.
/// They stay until [`delivered`], so a request that is built again carries
/// them again.
pub(crate) fn pending(state: &SessionState) -> Option<String> {
    let notes = state.get::<Store>(OWNER, KEY)?;
    let mut notes = notes.lock().unwrap_or_else(PoisonError::into_inner);
    if notes.list.is_empty() {
        return None;
    }
    notes.sent = notes.list.len();
    let lines: Vec<String> = notes
        .list
        .iter()
        .map(|reverted| {
            if reverted.removed {
                crate::present::removed(&reverted.path)
            } else {
                crate::present::reverted(&reverted.path)
            }
        })
        .collect();
    Some(lines.join("\n"))
}

/// The model answered the request [`pending`] last went into: forget the
/// notes in it. A revert that came in meanwhile stays for the next request.
pub(crate) fn delivered(state: &SessionState) {
    if let Some(notes) = state.get::<Store>(OWNER, KEY) {
        let mut notes = notes.lock().unwrap_or_else(PoisonError::into_inner);
        let sent = notes.sent.min(notes.list.len());
        notes.list.drain(..sent);
        notes.sent = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_goes_until_the_model_answers_and_a_second_revert_of_a_path_replaces_the_first() {
        let state = SessionState::default();
        assert_eq!(pending(&state), None);
        note(&state, "a.rs", false);
        note(&state, "b.rs", true);
        note(&state, "a.rs", false);
        let words = pending(&state).unwrap();
        assert_eq!(
            words,
            format!(
                "{}\n{}",
                crate::present::removed("b.rs"),
                crate::present::reverted("a.rs")
            )
        );
        // No answer: the next request carries them again.
        assert_eq!(pending(&state).as_deref(), Some(words.as_str()));
        // A revert that arrives while the request is out is for the next.
        note(&state, "c.rs", false);
        // A path reverted again while its note is out is not told twice.
        note(&state, "b.rs", false);
        delivered(&state);
        assert_eq!(
            pending(&state).unwrap(),
            format!(
                "{}\n{}",
                crate::present::reverted("c.rs"),
                crate::present::reverted("b.rs")
            )
        );
        delivered(&state);
        assert_eq!(pending(&state), None);
    }
}
