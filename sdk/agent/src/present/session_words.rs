//! The words for deleting, archiving, pinning and titling a saved session.

/// The question before a session is deleted (§9.11), without its `?`:
/// `Delete session 3fa2c1`.
#[must_use]
pub fn delete_session(id: &str) -> String {
    format!("Delete session {id}")
}

/// A session cannot be deleted while a turn of it runs: its save would bring
/// it back (`docs/design/sessions.md`).
#[must_use]
pub fn session_in_use(id: &str) -> String {
    format!("Session {id} is in use; finish or cancel the turn first.")
}

/// Another lulu process holds the session's writer lock
/// (`capabilities_core::MemoryError::Busy`): it cannot be opened, saved,
/// cleared or deleted here (`docs/design/sessions.md`, "One agent writes a
/// session").
#[must_use]
pub const fn session_open_elsewhere() -> &'static str {
    "This session is open in another lulu window or editor."
}

/// A session memory error as a frontend says it: a session another lulu
/// process holds in [`session_open_elsewhere`]'s words, any other as it reads.
#[must_use]
pub fn memory_failure(error: &capabilities_core::MemoryError) -> String {
    match error {
        capabilities_core::MemoryError::Busy(_) => session_open_elsewhere().to_string(),
        error => error.to_string(),
    }
}

/// A delete named a session that is not saved.
#[must_use]
pub fn session_not_found(id: &str) -> String {
    format!("Session not found: {id}")
}

/// The memory capability could not delete a session, for `why`.
#[must_use]
pub fn session_delete_failed(why: &str) -> String {
    format!("Delete failed: {why}")
}

/// `Session deleted: 3fa2c1`.
#[must_use]
pub fn session_deleted(id: &str) -> String {
    format!("Session deleted: {id}")
}

/// `/archive` before the first message is saved: there is no session to put
/// away.
pub const ARCHIVE_NOTHING_SAVED: &str =
    "Nothing is saved yet to archive; send a message first, then archive the session.";

/// `Archived Bridge rewrite`: the session `title` was put away.
#[must_use]
pub fn session_archived(title: &str) -> String {
    format!("Archived {title}")
}

/// `Restored Bridge rewrite`: the session `title` was taken back.
#[must_use]
pub fn session_restored(title: &str) -> String {
    format!("Restored {title}")
}

/// The memory capability could not archive (or, with `archived` false,
/// restore) a session, for `why`.
#[must_use]
pub fn session_archive_failed(archived: bool, why: &str) -> String {
    let verb = if archived { "Archive" } else { "Restore" };
    format!("{verb} failed: {why}")
}

/// What pinning a session not saved yet says: there is nothing to pin.
pub const PIN_NOTHING_SAVED: &str =
    "Nothing is saved yet to pin; send a message first, then pin the session.";

/// `Pinned Bridge rewrite`: the session `title` was pinned.
#[must_use]
pub fn session_pinned(title: &str) -> String {
    format!("Pinned {title}")
}

/// `Unpinned Bridge rewrite`: the pin of the session `title` was taken off.
#[must_use]
pub fn session_unpinned(title: &str) -> String {
    format!("Unpinned {title}")
}

/// The memory capability could not pin (or, with `pinned` false, unpin) a
/// session, for `why`.
#[must_use]
pub fn session_pin_failed(pinned: bool, why: &str) -> String {
    let verb = if pinned { "Pin" } else { "Unpin" };
    format!("{verb} failed: {why}")
}

/// The answer to `/title` with no words.
pub const TITLE_USAGE: &str = "Usage: /title <words>, or /title --clear for the first message";

/// The flag that takes a title back, so the session is called its first
/// message again.
pub const TITLE_CLEAR_FLAG: &str = "--clear";

/// `/title --clear`: the session is called its first message again.
pub const TITLE_CLEARED: &str = "Session title cleared; it is called its first message again.";

/// `/title` before the first message is saved: there is no session to name.
pub const TITLE_NOTHING_SAVED: &str =
    "Nothing is saved yet to title; send a message first, then name the session.";

/// The answer to `/title`: `Session titled: Bridge rewrite`.
#[must_use]
pub fn title_set(title: &str) -> String {
    format!("Session titled: {title}")
}

/// `/title` could not name the session, for `why`.
#[must_use]
pub fn title_failed(why: &str) -> String {
    format!("Could not title the session: {why}")
}
