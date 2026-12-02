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

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};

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
    crate::worktree::belongs_to(saved, wanted) || crate::worktree::same_folder(saved, wanted)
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

    fn meta(id: &str, cwd: &str) -> SessionMeta {
        SessionMeta {
            id: id.to_string(),
            timestamp: "2026-10-17T10:00:00Z".to_string(),
            model: String::new(),
            cwd: cwd.to_string(),
            turns: 1,
            title: None,
            archived: false,
            pinned: None,
        }
    }

    /// A session in `<workspace>/.lulu/worktrees/<name>` (or a folder in it,
    /// even one that is gone) is its workspace's; another workspace's
    /// worktree is not, and a folder is its own once both are resolved.
    #[test]
    fn a_worktrees_session_belongs_to_its_workspace() {
        let here = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let tree = |root: &Path, name: &str| {
            root.join(".lulu/worktrees")
                .join(name)
                .to_string_lossy()
                .into_owned()
        };
        assert!(same_directory(&tree(here.path(), "x"), here.path()));
        assert!(same_directory(
            &format!("{}/src", tree(here.path(), "gone0000")),
            here.path()
        ));
        assert!(!same_directory(&tree(here.path(), "x"), elsewhere.path()));
        assert!(same_directory(
            &here.path().join(".").to_string_lossy(),
            here.path()
        ));
        assert!(!same_directory(
            &elsewhere.path().to_string_lossy(),
            here.path()
        ));
    }

    /// Every session of a workspace is reached with no limit, not the first
    /// window's; a limit is honoured, newest first, under the first window
    /// too.
    #[tokio::test]
    async fn a_workspaces_listing_reaches_its_limit_and_no_further() {
        let here = tempfile::tempdir().unwrap();
        let cwd = here.path().to_string_lossy().into_owned();
        let all: Vec<SessionMeta> = (0..130).map(|n| meta(&format!("here-{n}"), &cwd)).collect();
        let list = |n: usize| std::future::ready(all.iter().take(n).cloned().collect());
        let every = workspace_sessions_up_to(list, here.path(), usize::MAX).await;
        assert_eq!(every.len(), 130);
        let some = workspace_sessions_up_to(list, here.path(), 70).await;
        assert_eq!(some.len(), 70);
        assert_eq!(some[0].id, "here-0", "newest first");
        let few = workspace_sessions_up_to(list, here.path(), 10).await;
        assert_eq!(few.len(), 10, "a limit under the first window is honoured");

        // A store with no session of the workspace ends the search.
        let few = [meta("only", "/elsewhere")];
        let none_here = workspace_sessions_up_to(
            |n| std::future::ready(few.iter().take(n).cloned().collect()),
            here.path(),
            FIRST_WINDOW,
        )
        .await;
        assert!(none_here.is_empty());
    }

    /// The lists of several workspaces from one listing are each what a
    /// listing of its own gives, and the store is asked once per window,
    /// not once per workspace: the window grows until the workspace that has
    /// the fewest recent sessions has its limit or the store has no more.
    #[tokio::test]
    async fn one_listing_gives_every_workspace_the_list_of_its_own() {
        let folders: Vec<tempfile::TempDir> =
            (0..6).map(|_| tempfile::tempdir().unwrap()).collect();
        let cwd = |at: usize| folders[at].path().to_string_lossy().into_owned();
        // The first folder is the busiest, the last has old sessions only, a
        // worktree's session is its workspace's, and a folder of no
        // workspace is listed by none.
        let mut all: Vec<SessionMeta> = Vec::new();
        for n in 0..400 {
            let at = [0, 0, 0, 1, 2, 3, 4][n % 7];
            all.push(meta(&format!("s{n}"), &cwd(at)));
        }
        let tree = folders[2].path().join(".lulu/worktrees/ab12cd34");
        all.insert(0, meta("tree", &tree.to_string_lossy()));
        all.insert(0, meta("away", "/elsewhere"));
        all.extend((0..60).map(|n| meta(&format!("old{n}"), &cwd(5))));
        let workspaces: Vec<PathBuf> = folders.iter().map(|dir| dir.path().to_path_buf()).collect();

        for limit in [10, FIRST_WINDOW, 200, usize::MAX] {
            let asked = std::cell::RefCell::new(Vec::new());
            let lists = by_workspace_up_to(
                |n| {
                    asked.borrow_mut().push(n);
                    std::future::ready(all.iter().take(n).cloned().collect())
                },
                &workspaces,
                limit,
            )
            .await;
            // Each workspace's list is the newest `limit` of the whole store
            // that are its own, as a listing of its own would find them.
            let alone: Vec<Vec<SessionMeta>> = workspaces
                .iter()
                .map(|wanted| {
                    all.iter()
                        .filter(|meta| same_directory(&meta.cwd, wanted))
                        .take(limit)
                        .cloned()
                        .collect()
                })
                .collect();
            assert_eq!(lists, alone, "limit {limit}");
            // The last folder's sixty sessions are past the first 400: the
            // window grows to reach them, and once more for a limit they do
            // not fill, to see that the store has no more.
            let expected: &[usize] = match limit {
                10 => &[10, 40, 160, 640],
                FIRST_WINDOW => &[50, 200, 800],
                _ => &[50, 200, 800, 3200],
            };
            assert_eq!(*asked.borrow(), expected, "limit {limit}");
        }
        let lists = by_workspace_up_to(
            |n| std::future::ready(all.iter().take(n).cloned().collect()),
            &workspaces,
            FIRST_WINDOW,
        )
        .await;
        assert!(lists[2].iter().any(|meta| meta.id == "tree"));
        assert!(lists.iter().flatten().all(|meta| meta.id != "away"));
        assert_eq!(lists[5].len(), FIRST_WINDOW);

        let none = by_workspace_up_to(
            |_| -> std::future::Ready<Vec<SessionMeta>> {
                unreachable!("no workspace, no listing")
            },
            &[],
            FIRST_WINDOW,
        )
        .await;
        assert!(none.is_empty());
    }

    /// One workspace's list puts its own pins first, in pin order, then its
    /// newest others, its worktrees' sessions with them; another workspace's
    /// sessions and pins are not in it, and the archived stay out.
    #[tokio::test]
    async fn a_workspaces_list_puts_its_own_pins_first_and_holds_its_worktrees() {
        let home = tempfile::tempdir().unwrap();
        let here = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let memory = FileMemory::at(home.path().to_path_buf());
        let save = async |cwd: &Path| {
            let id = memory.reserve_session_id(cwd).await.unwrap();
            memory
                .save_transcript(&id, &[Message::user("hi")], "m", &cwd.to_string_lossy())
                .await
                .unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(15)).await;
            id
        };
        let tree = here.path().join(".lulu/worktrees/ab12cd34");
        let old = save(here.path()).await;
        let pinned = save(here.path()).await;
        let in_tree = save(&tree).await;
        let away = save(elsewhere.path()).await;
        let put_away = save(here.path()).await;
        let newest = save(here.path()).await;
        pin(&memory, &pinned, true).await;
        pin(&memory, &away, true).await;
        archive(&memory, &put_away, true, false).await;

        let ids_of = |sessions: Vec<SessionMeta>| -> Vec<String> {
            sessions.into_iter().map(|meta| meta.id).collect()
        };
        assert_eq!(
            ids_of(pinned_first_in(&memory, here.path(), 10).await),
            [pinned.clone(), newest.clone(), in_tree.clone(), old.clone()]
        );
        assert_eq!(
            ids_of(pinned_first_in(&memory, here.path(), 2).await),
            [pinned.clone(), newest.clone()]
        );
        assert_eq!(
            ids_of(pinned_first_in(&memory, elsewhere.path(), 10).await),
            [away]
        );
    }
}
