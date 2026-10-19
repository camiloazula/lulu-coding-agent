//! Deleting a saved session, decided once for every frontend that lists them
//! (the TUI's sheet and `/resume delete`, the app's sidebar): the refusal
//! while a turn of the session runs, the call to the memory capability, and
//! the words of every outcome. A frontend keeps what only it can know (is a
//! turn of it running, which window to say it in) and what follows a delete
//! (the TUI's new conversation, the app's closed agent).
//!
//! The agent loads and saves a session by id on every turn, so a session whose
//! turn runs is never deleted: its save would bring it back
//! (`docs/design/sessions.md`).

use capabilities_core::SessionMemory;

use crate::present;

/// What deleting a session came to, with the words to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The transcript and the session's workspace state are gone.
    Deleted(String),
    /// Nothing was done, and nothing is wrong: a turn of it runs, or there was
    /// no such session.
    Said(String),
    /// The memory capability failed.
    Failed(String),
}

impl Outcome {
    /// The words, whichever the outcome.
    #[must_use]
    pub fn words(&self) -> &str {
        match self {
            Self::Deleted(words) | Self::Said(words) | Self::Failed(words) => words,
        }
    }
}

/// Delete the saved session `id`. `in_use` is whether a turn of it runs or
/// waits (or is being loaded): the session is then left alone and the outcome
/// says why.
pub async fn delete(memory: &dyn SessionMemory, id: &str, in_use: bool) -> Outcome {
    if in_use {
        return Outcome::Said(present::session_in_use(id));
    }
    match memory.delete_session(id).await {
        Ok(true) => Outcome::Deleted(present::session_deleted(id)),
        Ok(false) => Outcome::Said(present::session_not_found(id)),
        Err(error) => Outcome::Failed(present::session_delete_failed(&error.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use capability_memory::FileMemory;
    use model::Message;

    use super::*;

    #[tokio::test]
    async fn a_session_is_deleted_unless_a_turn_of_it_runs_and_each_outcome_has_its_words() {
        let home = tempfile::tempdir().unwrap();
        let memory = FileMemory::at(home.path().to_path_buf());
        let id = memory.reserve_session_id(Path::new("/w")).await.unwrap();
        memory
            .save_transcript(&id, &[Message::user("hi")], "m", "/w")
            .await
            .unwrap();

        let busy = delete(&memory, &id, true).await;
        assert_eq!(busy, Outcome::Said(present::session_in_use(&id)));
        assert!(memory.session_meta(&id).await.is_some(), "left alone");

        let gone = delete(&memory, &id, false).await;
        assert_eq!(gone, Outcome::Deleted(format!("Session deleted: {id}")));
        assert!(memory.session_meta(&id).await.is_none());

        let again = delete(&memory, &id, false).await;
        assert_eq!(again, Outcome::Said(format!("Session not found: {id}")));
        assert_eq!(again.words(), format!("Session not found: {id}"));

        let bad = delete(&memory, "../escape", false).await;
        assert!(matches!(&bad, Outcome::Failed(words) if words.starts_with("Delete failed: ")));
    }
}
