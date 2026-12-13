//! The sidebar's sessions (`app.md` §7): this workspace's saved sessions,
//! newest first, from the memory capability that owns them, each with the
//! group of days it falls in. The app adds nothing to what is saved.

use std::future::Future;
use std::path::{Path, PathBuf};

use agent::capabilities_core::{SessionMemory, SessionMeta};

use crate::clock::Zone;

/// How many of this workspace's sessions the sidebar lists.
pub const LIST_LIMIT: usize = 50;

/// How many of a workspace's archived sessions the Archived view lists: the
/// palette's reach (`SEARCH_SCOPE`); search finds the rest.
pub const ARCHIVED_LIMIT: usize = 200;

/// The group of days a saved session was last used in (`app.md` §7): the
/// sidebar lists a workspace's saved sessions under these headings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Age {
    /// The same calendar day as now.
    Today,
    /// The day before.
    Yesterday,
    /// Two to seven days before.
    Week,
    /// Longer ago.
    Older,
}

impl Age {
    /// Every group, newest first: the order the sidebar lists them in.
    pub const ALL: [Self; 4] = [Self::Today, Self::Yesterday, Self::Week, Self::Older];

    /// The heading above the group.
    #[must_use]
    pub const fn heading(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Yesterday => "Yesterday",
            Self::Week => "Last 7 days",
            Self::Older => "Older",
        }
    }

    /// The group `then` falls in as of `now`, by calendar day in `zone` (a
    /// session used at 23:50 is yesterday's at 00:10, whatever the hours
    /// between). A time ahead of `now` is today's.
    #[must_use]
    pub fn of(
        then: chrono::DateTime<chrono::Utc>,
        now: chrono::DateTime<chrono::Utc>,
        zone: Zone,
    ) -> Self {
        match zone
            .day(now)
            .signed_duration_since(zone.day(then))
            .num_days()
        {
            ..=0 => Self::Today,
            1 => Self::Yesterday,
            2..=7 => Self::Week,
            _ => Self::Older,
        }
    }
}

/// The worktree a session ran in (`app.md` §7): its own checkout and branch
/// under `<workspace>/.lulu/worktrees/`, which the session is listed with its
/// workspace for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tree {
    /// The worktree's folder: where the session ran.
    pub folder: PathBuf,
    /// The branch it is on, read off the window's thread; none until read, and
    /// when `HEAD` is detached.
    pub branch: Option<String>,
}

impl Tree {
    /// The worktree of a session saved in `cwd`, or none when it ran in a
    /// workspace's own folder.
    #[must_use]
    pub fn of(cwd: &Path) -> Option<Self> {
        agent::worktree::of_cwd(cwd).map(|_| Self {
            folder: cwd.to_path_buf(),
            branch: None,
        })
    }
}

/// One row of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRow {
    pub id: String,
    /// The worktree it ran in, when it did.
    pub tree: Option<Tree>,
    /// What it is called: the name it was given (`/title`, the sidebar's
    /// Rename), else the first line of its first message, or `New session`
    /// when it has none yet.
    pub title: String,
    /// When it was last used: `2h ago`.
    pub when: String,
    /// The group of days it falls in.
    pub age: Age,
    /// When it was saved: what the sidebar orders a workspace's sessions by,
    /// with the agent's last event (`directory::entries`).
    pub at: chrono::DateTime<chrono::Utc>,
    /// Its place in the pinned order (`SessionMeta::pinned`), when it is
    /// pinned: what the Pinned section orders its rows by.
    pub pinned: Option<u64>,
}

/// This workspace's saved sessions, newest first, [`LIST_LIMIT`] at most, from
/// a listing that grows until it has them (`agent::sessions::workspace_sessions_up_to`):
/// a folder whose sessions are older than another folder's latest fifty still
/// shows them.
pub async fn workspace_sessions<F, Fut>(list: F, workspace: &Path) -> Vec<SessionMeta>
where
    F: Fn(usize) -> Fut,
    Fut: Future<Output = Vec<SessionMeta>>,
{
    agent::sessions::workspace_sessions_up_to(list, workspace, LIST_LIMIT).await
}

/// The sidebar's lists, one per workspace of `workspaces` in their order: the
/// archived sessions when `archived` ([`ARCHIVED_LIMIT`] each), else the
/// others ([`LIST_LIMIT`] each) with the pins past the list's reach
/// ([`with_pins`]). One growing listing and one read of the pins, whatever
/// the number of workspaces: each read makes the store bring its index up to
/// date.
pub async fn lists(
    memory: &dyn SessionMemory,
    workspaces: &[PathBuf],
    archived: bool,
) -> Vec<Vec<SessionMeta>> {
    if workspaces.is_empty() {
        return Vec::new();
    }
    let limit = if archived { ARCHIVED_LIMIT } else { LIST_LIMIT };
    let mut lists = agent::sessions::by_workspace_up_to(
        |n| agent::sessions::listed(memory, n, archived),
        workspaces,
        limit,
    )
    .await;
    if !archived {
        // A pin is in the Pinned section however long ago it was used: one
        // past the list's reach is listed too.
        let pins = memory.pinned_sessions().await;
        for (listed, wanted) in lists.iter_mut().zip(workspaces) {
            with_pins(listed, &pins, wanted);
        }
    }
    lists
}

/// Add to `listed`, a workspace's sessions as [`workspace_sessions`] read
/// them, the pinned sessions `pins` of the workspace `wanted` it did not
/// reach (older than its limit), after the rest: the Pinned section lists every
/// pin, and a mirror's row is in its workspace's list too.
pub fn with_pins(listed: &mut Vec<SessionMeta>, pins: &[SessionMeta], wanted: &Path) {
    for pin in pins {
        if agent::sessions::same_directory(&pin.cwd, wanted)
            && !listed.iter().any(|meta| meta.id == pin.id)
        {
            listed.push(pin.clone());
        }
    }
}

/// The branches already read for the worktrees of `known` are kept by the rows
/// of the same sessions in `fresh`, a listing read again: a branch is read
/// apart from the listing, and a row without one would flicker until it is.
pub fn carry_branches(known: &[SessionRow], fresh: &mut [SessionRow]) {
    for row in fresh {
        let Some(tree) = row.tree.as_mut().filter(|tree| tree.branch.is_none()) else {
            continue;
        };
        tree.branch = known
            .iter()
            .find(|old| old.id == row.id)
            .and_then(|old| old.tree.as_ref())
            .filter(|old| old.folder == tree.folder)
            .and_then(|old| old.branch.clone());
    }
}

/// The sidebar's rows for `sessions`, as of `now`, their days read in `zone`.
pub fn rows(
    sessions: Vec<SessionMeta>,
    now: chrono::DateTime<chrono::Utc>,
    zone: Zone,
) -> Vec<SessionRow> {
    sessions
        .into_iter()
        .map(|meta| {
            let saved =
                chrono::DateTime::parse_from_rfc3339(&meta.timestamp).map(|then| then.to_utc());
            SessionRow {
                tree: Tree::of(Path::new(&meta.cwd)),
                age: saved.map_or(Age::Older, |then| Age::of(then, now, zone)),
                at: saved.unwrap_or(chrono::DateTime::UNIX_EPOCH),
                title: meta
                    .title
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| "New session".to_string()),
                when: agent::present::since(&meta.timestamp, now).unwrap_or_default(),
                pinned: meta.pinned,
                id: meta.id,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
