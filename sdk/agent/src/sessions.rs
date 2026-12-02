//! Deleting, archiving and pinning a saved session, decided once for every
//! frontend that lists them (the TUI's sheet, `/resume delete` and `/archive`,
//! the app's sidebar): the refusal while a turn of the session runs, the call
//! to the memory capability, and the words of every outcome. A list puts the
//! pinned sessions first through [`pinned_first`]. A frontend keeps
//! what only it can know (is a turn of it running, which window to say it in)
//! and what follows (the TUI's new conversation, the app's closed agent).
//!
//! The agent loads and saves a session by id on every turn, so a session whose
//! turn runs is never deleted (its save would bring it back) or archived (a
//! session in use is not put away under the person using it)
//! (`docs/design/sessions.md`).

use capabilities_core::{MemoryError, SessionMemory, SessionMeta};

use crate::present;

/// What deleting or archiving a session came to, with the words to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The transcript and the session's workspace state are gone.
    Deleted(String),
    /// The session is put away: out of every list, and kept.
    Archived(String),
    /// The session is back in the lists.
    Restored(String),
    /// The session is pinned: the lists put it first, in pin order.
    Pinned(String),
    /// The session's pin is off: it is listed by its activity alone.
    Unpinned(String),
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
            Self::Deleted(words)
            | Self::Archived(words)
            | Self::Restored(words)
            | Self::Pinned(words)
            | Self::Unpinned(words)
            | Self::Said(words)
            | Self::Failed(words) => words,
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
        // Another lulu process writes it: deleting it there would be undone
        // by its next save, so it is left alone.
        Err(MemoryError::Busy(_)) => Outcome::Failed(present::session_open_elsewhere().to_string()),
        Err(error) => Outcome::Failed(present::session_delete_failed(&error.to_string())),
    }
}

/// Put the saved session `id` away (`archived`) or take it back. `in_use` is
/// whether a turn of it runs or waits (or is being loaded): the session is then
/// left alone and the outcome says why, as it does for [`delete`]. The words
/// name the session by its title (its id when it has none).
pub async fn archive(
    memory: &dyn SessionMemory,
    id: &str,
    archived: bool,
    in_use: bool,
) -> Outcome {
    if in_use {
        return Outcome::Said(present::session_in_use(id));
    }
    let Some(meta) = memory.session_meta(id).await else {
        return Outcome::Said(present::session_not_found(id));
    };
    match memory.set_archived(id, archived).await {
        Ok(()) => {
            let title = meta
                .title
                .as_deref()
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .unwrap_or(id);
            if archived {
                Outcome::Archived(present::session_archived(title))
            } else {
                Outcome::Restored(present::session_restored(title))
            }
        }
        Err(MemoryError::NotFound(_)) => Outcome::Said(present::session_not_found(id)),
        Err(error) => Outcome::Failed(present::session_archive_failed(
            archived,
            &error.to_string(),
        )),
    }
}

/// `/archive`: put the session a frontend is in away. `id` is the session it
/// is talking to, `None` before its first message is reserved; a session not
/// saved yet (none, or an id that never got its first save) has nothing to put
/// away, and the outcome says to send a message first.
pub async fn archive_current(
    memory: &dyn SessionMemory,
    id: Option<&str>,
    in_use: bool,
) -> Outcome {
    let Some(id) = id else {
        return Outcome::Said(present::ARCHIVE_NOTHING_SAVED.to_string());
    };
    match archive(memory, id, true, in_use).await {
        Outcome::Said(_) if !in_use && memory.session_meta(id).await.is_none() => {
            Outcome::Said(present::ARCHIVE_NOTHING_SAVED.to_string())
        }
        outcome => outcome,
    }
}

/// Pin the saved session `id` (`pinned`) or take its pin off. A pin disturbs
/// nothing a turn does, so a session in use is pinned as any other; a pinned
/// session is never archived (the memory capability takes an archived one
/// out of the archive to pin it). The words name the session by its title
/// (its id when it has none), as [`archive`]'s do.
pub async fn pin(memory: &dyn SessionMemory, id: &str, pinned: bool) -> Outcome {
    let Some(meta) = memory.session_meta(id).await else {
        return Outcome::Said(present::session_not_found(id));
    };
    match memory.set_pinned(id, pinned).await {
        Ok(()) => {
            let title = meta
                .title
                .as_deref()
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .unwrap_or(id);
            if pinned {
                Outcome::Pinned(present::session_pinned(title))
            } else {
                Outcome::Unpinned(present::session_unpinned(title))
            }
        }
        Err(MemoryError::NotFound(_)) => Outcome::Said(present::session_not_found(id)),
        Err(error) => Outcome::Failed(present::session_pin_failed(pinned, &error.to_string())),
    }
}

/// Pin the session a frontend is in, or take its pin off. `id` is the session
/// it is talking to, `None` before its first message is reserved; a session
/// not saved yet has nothing to pin, and the outcome says to send a message
/// first.
pub async fn pin_current(memory: &dyn SessionMemory, id: Option<&str>, pinned: bool) -> Outcome {
    match id {
        Some(id) if memory.session_meta(id).await.is_some() => pin(memory, id, pinned).await,
        _ => Outcome::Said(present::PIN_NOTHING_SAVED.to_string()),
    }
}

/// Take the session `id` back when it is archived, as opening one does; `None`
/// when it is not (or is not saved), so nothing is said.
pub async fn restore_if_archived(memory: &dyn SessionMemory, id: &str) -> Option<Outcome> {
    if memory.session_meta(id).await?.archived {
        Some(archive(memory, id, false, false).await)
    } else {
        None
    }
}

/// The saved sessions a list shows, newest first, at most `limit`: those not
/// archived, or with `archived` those that are, alone. The memory capability
/// lists them all; this is the one place a frontend's list leaves some out.
///
/// A listing reads one file per session, so this asks for `limit` of them and
/// asks again with twice the window only while the sessions it wants are not
/// found and the listing came back full: a list of five reads about five.
pub async fn listed(memory: &dyn SessionMemory, limit: usize, archived: bool) -> Vec<SessionMeta> {
    if limit == 0 {
        return Vec::new();
    }
    let mut window = limit;
    loop {
        let listing = memory.list_sessions(window).await;
        let full = listing.len() >= window;
        let found: Vec<SessionMeta> = listing
            .into_iter()
            .filter(|meta| meta.archived == archived)
            .take(limit)
            .collect();
        if found.len() >= limit || !full {
            return found;
        }
        window = window.saturating_mul(2);
    }
}

/// The saved sessions a list shows with the pinned ones first: every pinned
/// session in pin order, however long ago it was used, then the newest of the
/// others, the list `limit` long (longer only when more than `limit` are
/// pinned). What the TUI's `/resume` sheet and ACP's `session/list` show.
pub async fn pinned_first(memory: &dyn SessionMemory, limit: usize) -> Vec<SessionMeta> {
    let mut sessions = memory.pinned_sessions().await;
    let pins = sessions.len();
    let rest = listed(memory, limit, false).await;
    sessions.extend(rest.into_iter().filter(|meta| meta.pinned.is_none()));
    sessions.truncate(limit.max(pins));
    sessions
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

        // Another lulu process (another memory on the store) holds it.
        let elsewhere = FileMemory::at(home.path().to_path_buf());
        assert_eq!(
            delete(&elsewhere, &id, false).await,
            Outcome::Failed(present::session_open_elsewhere().to_string())
        );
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

    async fn saved(memory: &FileMemory, first: &str) -> String {
        let id = memory.reserve_session_id(Path::new("/w")).await.unwrap();
        memory
            .save_transcript(&id, &[Message::user(first)], "m", "/w")
            .await
            .unwrap();
        id
    }

    #[tokio::test]
    async fn a_session_is_archived_and_restored_by_title_unless_a_turn_of_it_runs() {
        let home = tempfile::tempdir().unwrap();
        let memory = FileMemory::at(home.path().to_path_buf());
        let id = saved(&memory, "fix the bridge").await;

        let busy = archive(&memory, &id, true, true).await;
        assert_eq!(busy, Outcome::Said(present::session_in_use(&id)));
        assert!(
            !memory.session_meta(&id).await.unwrap().archived,
            "left alone"
        );

        let put_away = archive(&memory, &id, true, false).await;
        assert_eq!(
            put_away,
            Outcome::Archived("Archived fix the bridge".into())
        );
        assert_eq!(put_away.words(), "Archived fix the bridge");
        assert!(memory.session_meta(&id).await.unwrap().archived);

        let busy = archive(&memory, &id, false, true).await;
        assert_eq!(busy, Outcome::Said(present::session_in_use(&id)));
        assert!(
            memory.session_meta(&id).await.unwrap().archived,
            "left alone"
        );

        memory.set_title(&id, "Bridge rewrite").await.unwrap();
        let back = archive(&memory, &id, false, false).await;
        assert_eq!(back, Outcome::Restored("Restored Bridge rewrite".into()));
        assert!(!memory.session_meta(&id).await.unwrap().archived);
    }

    #[tokio::test]
    async fn archiving_what_is_not_saved_says_so_and_a_failure_says_why() {
        let home = tempfile::tempdir().unwrap();
        let memory = FileMemory::at(home.path().to_path_buf());
        let again = archive(&memory, "never-saved", true, false).await;
        assert_eq!(
            again,
            Outcome::Said("Session not found: never-saved".to_string())
        );
        let bad = archive(&memory, "../escape", true, false).await;
        assert!(matches!(&bad, Outcome::Said(_) | Outcome::Failed(_)));
        assert_eq!(
            present::session_archive_failed(false, "disk full"),
            "Restore failed: disk full"
        );
    }

    #[tokio::test]
    async fn the_current_session_is_archived_once_something_is_saved_and_before_that_says_so() {
        let home = tempfile::tempdir().unwrap();
        let memory = FileMemory::at(home.path().to_path_buf());
        let nothing = Outcome::Said(present::ARCHIVE_NOTHING_SAVED.to_string());
        assert_eq!(archive_current(&memory, None, false).await, nothing);
        let reserved = memory.reserve_session_id(Path::new("/w")).await.unwrap();
        assert_eq!(
            archive_current(&memory, Some(&reserved), false).await,
            nothing,
            "reserved, never saved"
        );

        let id = saved(&memory, "fix the bridge").await;
        assert_eq!(
            archive_current(&memory, Some(&id), true).await,
            Outcome::Said(present::session_in_use(&id))
        );
        assert_eq!(
            archive_current(&memory, Some(&id), false).await,
            Outcome::Archived("Archived fix the bridge".into())
        );
    }

    #[tokio::test]
    async fn opening_an_archived_session_restores_it_and_any_other_says_nothing() {
        let home = tempfile::tempdir().unwrap();
        let memory = FileMemory::at(home.path().to_path_buf());
        let id = saved(&memory, "fix the bridge").await;
        assert_eq!(restore_if_archived(&memory, &id).await, None);
        assert_eq!(restore_if_archived(&memory, "never-saved").await, None);

        archive(&memory, &id, true, false).await;
        assert_eq!(
            restore_if_archived(&memory, &id).await,
            Some(Outcome::Restored("Restored fix the bridge".into()))
        );
        assert!(!memory.session_meta(&id).await.unwrap().archived);
    }

    #[tokio::test]
    async fn a_list_leaves_archived_sessions_out_or_shows_them_alone() {
        let home = tempfile::tempdir().unwrap();
        let memory = FileMemory::at(home.path().to_path_buf());
        let kept = saved(&memory, "kept").await;
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let away = saved(&memory, "away").await;
        archive(&memory, &away, true, false).await;

        let ids = |sessions: Vec<SessionMeta>| -> Vec<String> {
            sessions.into_iter().map(|meta| meta.id).collect()
        };
        assert_eq!(ids(listed(&memory, 10, false).await), [kept]);
        assert_eq!(ids(listed(&memory, 10, true).await), [away]);
        assert!(listed(&memory, 0, false).await.is_empty());
    }

    /// The newest sessions being archived do not use up the list's room: it
    /// reaches past them for `limit` that are not, and the archived list is
    /// the other way round.
    #[tokio::test]
    async fn archived_sessions_at_the_top_do_not_eat_the_limit() {
        let home = tempfile::tempdir().unwrap();
        let memory = FileMemory::at(home.path().to_path_buf());
        let mut ids = Vec::new();
        for n in 0..6 {
            ids.push(saved(&memory, &format!("session {n}")).await);
            tokio::time::sleep(std::time::Duration::from_millis(15)).await;
        }
        // The newest four are put away; the two oldest are not.
        for id in &ids[2..] {
            archive(&memory, id, true, false).await;
        }
        let ids_of = |sessions: Vec<SessionMeta>| -> Vec<String> {
            sessions.into_iter().map(|meta| meta.id).collect()
        };
        assert_eq!(
            ids_of(listed(&memory, 2, false).await),
            [ids[1].clone(), ids[0].clone()]
        );
        assert_eq!(ids_of(listed(&memory, 3, true).await).len(), 3);
        assert_eq!(listed(&memory, 10, true).await.len(), 4);
        assert_eq!(listed(&memory, 10, false).await.len(), 2);
    }

    #[tokio::test]
    async fn a_session_is_pinned_and_unpinned_by_title_in_use_or_not() {
        let home = tempfile::tempdir().unwrap();
        let memory = FileMemory::at(home.path().to_path_buf());
        let id = saved(&memory, "fix the bridge").await;

        let pinned = pin(&memory, &id, true).await;
        assert_eq!(pinned, Outcome::Pinned("Pinned fix the bridge".into()));
        assert_eq!(pinned.words(), "Pinned fix the bridge");
        assert!(memory.session_meta(&id).await.unwrap().pinned.is_some());

        memory.set_title(&id, "Bridge rewrite").await.unwrap();
        let off = pin(&memory, &id, false).await;
        assert_eq!(off, Outcome::Unpinned("Unpinned Bridge rewrite".into()));
        assert_eq!(memory.session_meta(&id).await.unwrap().pinned, None);

        assert_eq!(
            pin(&memory, "never-saved", true).await,
            Outcome::Said("Session not found: never-saved".into())
        );
        assert_eq!(
            present::session_pin_failed(false, "disk full"),
            "Unpin failed: disk full"
        );
    }

    #[tokio::test]
    async fn the_current_session_is_pinned_once_something_is_saved_and_before_that_says_so() {
        let home = tempfile::tempdir().unwrap();
        let memory = FileMemory::at(home.path().to_path_buf());
        let nothing = Outcome::Said(present::PIN_NOTHING_SAVED.to_string());
        assert_eq!(pin_current(&memory, None, true).await, nothing);
        let reserved = memory.reserve_session_id(Path::new("/w")).await.unwrap();
        assert_eq!(pin_current(&memory, Some(&reserved), true).await, nothing);
        let id = saved(&memory, "fix the bridge").await;
        assert_eq!(
            pin_current(&memory, Some(&id), true).await,
            Outcome::Pinned("Pinned fix the bridge".into())
        );
    }

    /// The pinned come first in pin order, however old, and are not listed
    /// twice; the archived stay out, and the list keeps its length.
    #[tokio::test]
    async fn a_list_puts_the_pinned_first_in_pin_order() {
        let home = tempfile::tempdir().unwrap();
        let memory = FileMemory::at(home.path().to_path_buf());
        let mut ids = Vec::new();
        for n in 0..5 {
            ids.push(saved(&memory, &format!("session {n}")).await);
            tokio::time::sleep(std::time::Duration::from_millis(15)).await;
        }
        pin(&memory, &ids[3], true).await;
        pin(&memory, &ids[0], true).await;
        archive(&memory, &ids[4], true, false).await;

        let ids_of = |sessions: Vec<SessionMeta>| -> Vec<String> {
            sessions.into_iter().map(|meta| meta.id).collect()
        };
        assert_eq!(
            ids_of(pinned_first(&memory, 10).await),
            [
                ids[3].clone(),
                ids[0].clone(),
                ids[2].clone(),
                ids[1].clone()
            ]
        );
        assert_eq!(
            ids_of(pinned_first(&memory, 3).await),
            [ids[3].clone(), ids[0].clone(), ids[2].clone()]
        );
        assert_eq!(
            ids_of(pinned_first(&memory, 1).await),
            [ids[3].clone(), ids[0].clone()],
            "every pin is listed"
        );
    }
}
