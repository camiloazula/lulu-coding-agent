//! Deleting, archiving and pinning a saved session, decided once for every
//! frontend that lists them (the TUI's sheet, `/resume delete` and `/archive`,
//! the app's sidebar): the refusal while a turn of the session runs, the call
//! to the memory capability, and the words of every outcome. A list puts the
//! pinned sessions first through [`pinned_first`]; a list of one workspace's
//! sessions grows its listing until it has them ([`workspace_sessions_up_to`],
//! [`pinned_first_in`]). A frontend keeps what only it can know (is a turn of
//! it running, which window to say it in) and what follows (the TUI's new
//! conversation, the app's closed agent).
//!
//! The agent loads and saves a session by id on every turn, so a session whose
//! turn runs is never deleted (its save would bring it back) or archived (a
//! session in use is not put away under the person using it)
//! (`docs/design/sessions.md`).
//!
//! The group also holds where a saved session runs (`session_folder`), naming
//! it (`title`) and a session in a worktree of its own (`worktree`).

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};

use capabilities_core::{MemoryError, SessionMemory, SessionMeta};

use crate::present;

mod session_errors;
pub mod session_folder;
pub mod title;
pub mod worktree;

pub use session_errors::{SessionOpError, TitleError};

/// What deleting or archiving a session came to, with the words to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionChange {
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

impl SessionChange {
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
pub async fn delete(memory: &dyn SessionMemory, id: &str, in_use: bool) -> SessionChange {
    if in_use {
        return SessionChange::Said(present::session_in_use(id));
    }
    match memory.delete_session(id).await {
        Ok(true) => SessionChange::Deleted(present::session_deleted(id)),
        Ok(false) => SessionChange::Said(present::session_not_found(id)),
        // Another lulu process writes it: deleting it there would be undone
        // by its next save, so it is left alone.
        Err(MemoryError::Busy(_)) => {
            SessionChange::Failed(present::session_open_elsewhere().to_string())
        }
        Err(error) => SessionChange::Failed(present::session_delete_failed(&error.to_string())),
    }
}

/// Put the saved session `id` away. `in_use` is whether a turn of it runs or
/// waits (or is being loaded): the session is then left alone and the outcome
/// says why, as it does for [`delete`]. The words name the session by its
/// title (its id when it has none).
pub async fn archive(memory: &dyn SessionMemory, id: &str, in_use: bool) -> SessionChange {
    change_archived(memory, id, true, in_use).await
}

/// Take the archived session `id` back, left alone when `in_use`, as
/// [`archive`] puts one away.
pub async fn restore(memory: &dyn SessionMemory, id: &str, in_use: bool) -> SessionChange {
    change_archived(memory, id, false, in_use).await
}

/// [`archive`] (`archived`) or [`restore`] the session `id`.
async fn change_archived(
    memory: &dyn SessionMemory,
    id: &str,
    archived: bool,
    in_use: bool,
) -> SessionChange {
    if in_use {
        return SessionChange::Said(present::session_in_use(id));
    }
    let Some(meta) = memory.session_meta(id).await else {
        return SessionChange::Said(present::session_not_found(id));
    };
    mark_archived(memory, id, &meta, archived)
        .await
        .unwrap_or_else(|error| {
            SessionChange::Failed(present::session_archive_failed(
                archived,
                &error.to_string(),
            ))
        })
}

/// Set the archive mark of the saved session `id`, whose meta is `meta`, to
/// `archived`: what it says, or the store's error when the mark could not be
/// set (a session gone meanwhile is not found, as one never saved).
async fn mark_archived(
    memory: &dyn SessionMemory,
    id: &str,
    meta: &SessionMeta,
    archived: bool,
) -> Result<SessionChange, MemoryError> {
    match memory.set_archived(id, archived).await {
        Ok(()) => {
            let title = meta
                .title
                .as_deref()
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .unwrap_or(id);
            Ok(if archived {
                SessionChange::Archived(present::session_archived(title))
            } else {
                SessionChange::Restored(present::session_restored(title))
            })
        }
        Err(MemoryError::NotFound(_)) => Ok(SessionChange::Said(present::session_not_found(id))),
        Err(error) => Err(error),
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
) -> SessionChange {
    let Some(id) = id else {
        return SessionChange::Said(present::ARCHIVE_NOTHING_SAVED.to_string());
    };
    match archive(memory, id, in_use).await {
        SessionChange::Said(_) if !in_use && memory.session_meta(id).await.is_none() => {
            SessionChange::Said(present::ARCHIVE_NOTHING_SAVED.to_string())
        }
        outcome => outcome,
    }
}

/// Pin the saved session `id` (`pinned`) or take its pin off. A pin disturbs
/// nothing a turn does, so a session in use is pinned as any other; a pinned
/// session is never archived (the memory capability takes an archived one
/// out of the archive to pin it). The words name the session by its title
/// (its id when it has none), as [`archive`]'s do.
pub async fn pin(memory: &dyn SessionMemory, id: &str, pinned: bool) -> SessionChange {
    let Some(meta) = memory.session_meta(id).await else {
        return SessionChange::Said(present::session_not_found(id));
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
                SessionChange::Pinned(present::session_pinned(title))
            } else {
                SessionChange::Unpinned(present::session_unpinned(title))
            }
        }
        Err(MemoryError::NotFound(_)) => SessionChange::Said(present::session_not_found(id)),
        Err(error) => {
            SessionChange::Failed(present::session_pin_failed(pinned, &error.to_string()))
        }
    }
}

/// Pin the session a frontend is in, or take its pin off. `id` is the session
/// it is talking to, `None` before its first message is reserved; a session
/// not saved yet has nothing to pin, and the outcome says to send a message
/// first.
pub async fn pin_current(
    memory: &dyn SessionMemory,
    id: Option<&str>,
    pinned: bool,
) -> SessionChange {
    match id {
        Some(id) if memory.session_meta(id).await.is_some() => pin(memory, id, pinned).await,
        _ => SessionChange::Said(present::PIN_NOTHING_SAVED.to_string()),
    }
}

/// Take the session `id` back when it is archived, as opening one does:
/// `Ok(None)` when it is not (or is not saved), so nothing is said, and the
/// store's error when it is archived and could not be taken back.
pub async fn restore_if_archived(
    memory: &dyn SessionMemory,
    id: &str,
) -> Result<Option<SessionChange>, MemoryError> {
    match memory.session_meta(id).await {
        Some(meta) if meta.archived => mark_archived(memory, id, &meta, false).await.map(Some),
        _ => Ok(None),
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
    let pins = memory.pinned_sessions().await;
    let rest = listed(memory, limit, false).await;
    pins_then(pins, rest, limit)
}

/// [`pinned_first`] for the one workspace `workspace`: its pinned sessions in
/// pin order, then the newest of its others, the sessions of its worktrees
/// with them ([`same_directory`]), however many newer sessions other
/// workspaces have ([`workspace_sessions_up_to`]). What ACP's `session/list`
/// shows an editor that names its folder.
pub async fn pinned_first_in(
    memory: &dyn SessionMemory,
    workspace: &Path,
    limit: usize,
) -> Vec<SessionMeta> {
    let pins = memory
        .pinned_sessions()
        .await
        .into_iter()
        .filter(|meta| same_directory(&meta.cwd, workspace))
        .collect();
    let rest = workspace_sessions_up_to(|n| listed(memory, n, false), workspace, limit).await;
    pins_then(pins, rest, limit)
}

/// `pins`, then those of `rest` that are not pinned, `limit` long (longer
/// only when more than `limit` are pinned).
fn pins_then(
    mut sessions: Vec<SessionMeta>,
    rest: Vec<SessionMeta>,
    limit: usize,
) -> Vec<SessionMeta> {
    let pins = sessions.len();
    sessions.extend(rest.into_iter().filter(|meta| meta.pinned.is_none()));
    sessions.truncate(limit.max(pins));
    sessions
}

/// How many sessions the first listing of a growing one asks for, when the
/// limit is not smaller: each later one asks for four times as many.
pub const FIRST_WINDOW: usize = 50;

/// The saved sessions of the workspace `workspace`, newest first, `limit` at
/// most (`usize::MAX` reaches every one). `list(n)` lists the newest `n`
/// sessions of every workspace, as `SessionMemory::list_sessions` and
/// [`listed`] do, so this asks for more of them, four times as many each
/// time from [`FIRST_WINDOW`], until enough ran in `workspace` or the store
/// has no more to give: a folder whose sessions are older than another
/// folder's latest still shows them.
pub async fn workspace_sessions_up_to<F, Fut>(
    list: F,
    workspace: &Path,
    limit: usize,
) -> Vec<SessionMeta>
where
    F: Fn(usize) -> Fut,
    Fut: Future<Output = Vec<SessionMeta>>,
{
    by_workspace_up_to(list, std::slice::from_ref(&workspace.to_path_buf()), limit)
        .await
        .pop()
        .unwrap_or_default()
}

/// [`workspace_sessions_up_to`] for each of `workspaces` at once, in their
/// order, from one growing listing: the store lists the newest sessions of
/// every workspace, so one listing serves them all, and it grows until each
/// workspace has `limit` of its own or the store has no more. A list of its
/// own for each workspace would read the store once per folder.
pub async fn by_workspace_up_to<F, Fut>(
    list: F,
    workspaces: &[PathBuf],
    limit: usize,
) -> Vec<Vec<SessionMeta>>
where
    F: Fn(usize) -> Fut,
    Fut: Future<Output = Vec<SessionMeta>>,
{
    if workspaces.is_empty() {
        return Vec::new();
    }
    // Which workspaces a folder belongs to, read once per folder: sessions
    // share a few folders, and each reading resolves paths on disk.
    let mut owners: HashMap<String, Vec<usize>> = HashMap::new();
    let mut asked = FIRST_WINDOW.min(limit);
    let mut last_total = None;
    loop {
        let listed = list(asked).await;
        let total = listed.len();
        let mut split: Vec<Vec<SessionMeta>> = vec![Vec::new(); workspaces.len()];
        for meta in listed {
            if !owners.contains_key(&meta.cwd) {
                let found = (0..workspaces.len())
                    .filter(|&at| same_directory(&meta.cwd, &workspaces[at]))
                    .collect();
                owners.insert(meta.cwd.clone(), found);
            }
            let found = &owners[&meta.cwd];
            if let Some((&last, rest)) = found.split_last() {
                for &at in rest {
                    split[at].push(meta.clone());
                }
                split[last].push(meta);
            }
        }
        // No more to give: the list did not grow. (Fewer than asked is not
        // enough to tell: a transcript that cannot be read is left out.)
        let exhausted = total == 0 || last_total == Some(total);
        if exhausted || split.iter().all(|here| here.len() >= limit) {
            for here in &mut split {
                here.truncate(limit);
            }
            return split;
        }
        last_total = Some(total);
        asked = asked.saturating_mul(4);
    }
}

/// Whether a session saved in `saved` belongs to the workspace `wanted`: it
/// ran in the same folder once both are resolved, or in a worktree under
/// `<wanted>/.lulu/worktrees/` (a session in a worktree is a session of its
/// workspace, `worktree::belongs_to`), even one whose folder is gone.
#[must_use]
pub fn same_directory(saved: &str, wanted: &Path) -> bool {
    let saved = Path::new(saved);
    worktree::belongs_to(saved, wanted) || worktree::same_folder(saved, wanted)
}

#[cfg(test)]
mod tests;
