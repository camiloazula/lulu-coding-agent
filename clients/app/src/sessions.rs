//! The sidebar's sessions (`app.md` §7): this workspace's saved sessions,
//! newest first, from the memory capability that owns them, each with the
//! group of days it falls in. The app adds nothing to what is saved.

use std::collections::HashMap;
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

/// This workspace's saved sessions, newest first, [`LIST_LIMIT`] at most.
/// The store lists the newest sessions of every workspace (`list(n)`, as
/// `SessionMemory::list_sessions` does), so this asks for more of them, four
/// times as many each time, until enough ran in `workspace` or the store
/// has no more to give: a folder whose sessions are older than another
/// folder's latest fifty still shows them.
pub async fn workspace_sessions<F, Fut>(list: F, workspace: &Path) -> Vec<SessionMeta>
where
    F: Fn(usize) -> Fut,
    Fut: Future<Output = Vec<SessionMeta>>,
{
    workspace_sessions_up_to(list, workspace, LIST_LIMIT).await
}

/// [`workspace_sessions`] with a limit of its own: `usize::MAX` reaches every
/// session of the workspace (what Archive all done counts and archives).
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
/// every workspace, so one listing serves the whole sidebar, and it grows
/// until each workspace has `limit` of its own or the store has no more. A
/// list of its own for each workspace would read the store once per folder.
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
    let mut asked = LIST_LIMIT.min(limit);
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
    let mut lists = by_workspace_up_to(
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
        if same_directory(&pin.cwd, wanted) && !listed.iter().any(|meta| meta.id == pin.id) {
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

/// Whether a session saved in `saved` belongs to the workspace `wanted`: it
/// ran in the same folder once both are resolved, as the ACP server decides
/// it, or in a worktree under `<wanted>/.lulu/worktrees/` (a session in a
/// worktree is a session of its workspace, `app.md` §7).
#[must_use]
pub fn same_directory(saved: &str, wanted: &Path) -> bool {
    let saved = Path::new(saved);
    if agent::worktree::belongs_to(saved, wanted) {
        return true;
    }
    match (saved.canonicalize(), wanted.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => saved == wanted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::parse_from_rfc3339(text).unwrap().to_utc()
    }

    fn meta(id: &str, cwd: &str, timestamp: &str, title: Option<&str>) -> SessionMeta {
        SessionMeta {
            id: id.to_string(),
            timestamp: timestamp.to_string(),
            model: String::new(),
            cwd: cwd.to_string(),
            turns: 1,
            title: title.map(str::to_string),
            archived: false,
            pinned: None,
        }
    }

    #[test]
    fn only_this_workspaces_sessions_are_listed_with_when_they_were_used() {
        let here = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let now = chrono::DateTime::parse_from_rfc3339("2026-10-17T12:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let cwd = here.path().to_string_lossy().into_owned();
        let other = elsewhere.path().to_string_lossy().into_owned();
        let all = [
            meta(
                "a",
                &cwd,
                "2026-10-17T10:00:00Z",
                Some("map the shell card"),
            ),
            meta("b", &other, "2026-10-17T11:59:00Z", Some("elsewhere")),
            meta("c", &cwd, "2026-10-16T09:00:00Z", None),
        ];
        let listed = futures::executor::block_on(workspace_sessions(
            |n| std::future::ready(all.iter().take(n).cloned().collect()),
            here.path(),
        ));
        assert_eq!(
            rows(listed, now, Zone::Utc),
            [
                SessionRow {
                    id: "a".to_string(),
                    tree: None,
                    title: "map the shell card".to_string(),
                    when: "2h ago".to_string(),
                    age: Age::Today,
                    at: at("2026-10-17T10:00:00Z"),
                    pinned: None,
                },
                SessionRow {
                    id: "c".to_string(),
                    tree: None,
                    title: "New session".to_string(),
                    when: "yesterday".to_string(),
                    age: Age::Yesterday,
                    at: at("2026-10-16T09:00:00Z"),
                    pinned: None,
                },
            ]
        );
    }

    /// A session that ran in `<workspace>/.lulu/worktrees/<name>` is a session
    /// of its workspace, listed with it and not as a workspace of its own (the
    /// bug Codex had for months); another workspace's worktree is not.
    #[test]
    fn a_session_in_a_worktree_is_listed_under_its_workspace() {
        let here = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let tree = |root: &Path, name: &str| {
            root.join(".lulu/worktrees")
                .join(name)
                .to_string_lossy()
                .into_owned()
        };
        let cwd = here.path().to_string_lossy().into_owned();
        let all = [
            meta("a", &cwd, "2026-10-17T10:00:00Z", Some("in the folder")),
            meta(
                "b",
                &tree(here.path(), "ab12cd34"),
                "2026-10-17T11:00:00Z",
                Some("in a worktree"),
            ),
            meta(
                "c",
                &tree(elsewhere.path(), "ef56ab78"),
                "2026-10-17T11:30:00Z",
                Some("in another workspace's worktree"),
            ),
            meta(
                "d",
                &format!("{}/src", tree(here.path(), "gone0000")),
                "2026-10-17T09:00:00Z",
                None,
            ),
        ];
        let listed = futures::executor::block_on(workspace_sessions(
            |n| std::future::ready(all.iter().take(n).cloned().collect()),
            here.path(),
        ));
        let ids: Vec<&str> = listed.iter().map(|meta| meta.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "d"], "a worktree whose folder is gone too");
        let rows = rows(listed, at("2026-10-17T12:00:00Z"), Zone::Utc);
        assert_eq!(rows[0].tree, None);
        assert_eq!(
            rows[1].tree,
            Some(Tree {
                folder: PathBuf::from(tree(here.path(), "ab12cd34")),
                branch: None,
            })
        );
        assert!(rows[2].tree.is_some(), "a folder in the worktree is its");
        assert!(same_directory(&tree(here.path(), "x"), here.path()));
        assert!(!same_directory(&tree(here.path(), "x"), elsewhere.path()));
    }

    #[test]
    fn a_row_carries_the_time_it_was_saved_and_an_unreadable_one_is_the_oldest() {
        let now = at("2026-10-17T12:00:00Z");
        let listed = rows(
            vec![
                meta("a", "/x", "2026-10-17T10:00:00Z", None),
                meta("b", "/x", "not a time", None),
            ],
            now,
            Zone::Utc,
        );
        assert_eq!(listed[0].at, at("2026-10-17T10:00:00Z"));
        assert_eq!(listed[1].at, chrono::DateTime::UNIX_EPOCH);
        assert_eq!(listed[1].age, Age::Older);
    }

    #[test]
    fn a_session_falls_in_the_group_of_its_calendar_day_in_the_persons_zone() {
        let at = |text: &str| chrono::DateTime::parse_from_rfc3339(text).unwrap().to_utc();
        let utc = Zone::Utc;
        let now = at("2026-10-19T00:10:00Z");
        for (then, age) in [
            ("2026-10-19T00:05:00Z", Age::Today),
            ("2026-10-18T23:50:00Z", Age::Yesterday),
            ("2026-10-17T12:00:00Z", Age::Week),
            ("2026-10-12T12:00:00Z", Age::Week),
            ("2026-10-11T12:00:00Z", Age::Older),
            ("2026-10-19T09:00:00Z", Age::Today),
        ] {
            assert_eq!(Age::of(at(then), now, utc), age, "{then}");
        }
        // Ten minutes apart across midnight: two days.
        let (then, now) = (at("2026-10-18T23:55:00Z"), at("2026-10-19T00:05:00Z"));
        assert_eq!(Age::of(then, now, Zone::Utc), Age::Yesterday);
        assert_eq!(
            Age::ALL.map(Age::heading),
            ["Today", "Yesterday", "Last 7 days", "Older"]
        );
    }

    /// Archive all done reaches every session of a workspace, not the newest
    /// fifty; the Archived view stops at its own limit.
    #[test]
    fn a_limit_of_its_own_reaches_past_the_sidebars() {
        let here = tempfile::tempdir().unwrap();
        let cwd = here.path().to_string_lossy().into_owned();
        let all: Vec<SessionMeta> = (0..130)
            .map(|n| meta(&format!("here-{n}"), &cwd, "2026-10-16T10:00:00Z", None))
            .collect();
        let list = |n: usize| std::future::ready(all.iter().take(n).cloned().collect());
        let every =
            futures::executor::block_on(workspace_sessions_up_to(list, here.path(), usize::MAX));
        assert_eq!(every.len(), 130);
        let some = futures::executor::block_on(workspace_sessions_up_to(list, here.path(), 70));
        assert_eq!(some.len(), 70);
        assert_eq!(some[0].id, "here-0", "newest first");
        let few = futures::executor::block_on(workspace_sessions_up_to(list, here.path(), 10));
        assert_eq!(few.len(), 10, "a limit under the first window is honoured");
    }

    /// A folder whose sessions are all older than another folder's newest
    /// [`LIST_LIMIT`] still lists them, and no more than the limit.
    #[test]
    fn sessions_older_than_another_folders_latest_are_still_found() {
        let here = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let cwd = here.path().to_string_lossy().into_owned();
        let other = elsewhere.path().to_string_lossy().into_owned();
        let mut all: Vec<SessionMeta> = (0..300)
            .map(|n| meta(&format!("other-{n}"), &other, "2026-10-17T10:00:00Z", None))
            .collect();
        all.extend((0..70).map(|n| meta(&format!("here-{n}"), &cwd, "2026-10-16T10:00:00Z", None)));
        let asked = std::cell::RefCell::new(Vec::new());
        let listed = futures::executor::block_on(workspace_sessions(
            |n| {
                asked.borrow_mut().push(n);
                std::future::ready(all.iter().take(n).cloned().collect())
            },
            here.path(),
        ));
        assert_eq!(listed.len(), LIST_LIMIT);
        assert_eq!(listed[0].id, "here-0", "newest first");
        assert_eq!(*asked.borrow(), [50, 200, 800]);

        let few = [meta("only", &other, "2026-10-17T10:00:00Z", None)];
        let none_here = futures::executor::block_on(workspace_sessions(
            |n| std::future::ready(few.iter().take(n).cloned().collect()),
            here.path(),
        ));
        assert!(none_here.is_empty(), "a store with no more ends the search");
    }

    /// The lists of several workspaces from one listing are each what a
    /// listing of its own gives, and the store is asked once per window,
    /// not once per workspace: the window grows until the workspace that has
    /// the fewest recent sessions has its limit or the store has no more.
    #[test]
    fn one_listing_gives_every_workspace_the_list_of_its_own() {
        let folders: Vec<tempfile::TempDir> =
            (0..6).map(|_| tempfile::tempdir().unwrap()).collect();
        let cwd = |at: usize| folders[at].path().to_string_lossy().into_owned();
        // The first folder is the busiest, the last has old sessions only, a
        // worktree's session is its workspace's, and a folder of no
        // workspace is listed by none.
        let mut all: Vec<SessionMeta> = Vec::new();
        for n in 0..400 {
            let at = [0, 0, 0, 1, 2, 3, 4][n % 7];
            all.push(meta(
                &format!("s{n}"),
                &cwd(at),
                "2026-10-17T10:00:00Z",
                None,
            ));
        }
        let tree = folders[2].path().join(".lulu/worktrees/ab12cd34");
        all.insert(
            0,
            meta(
                "tree",
                &tree.to_string_lossy(),
                "2026-10-17T11:00:00Z",
                None,
            ),
        );
        all.insert(0, meta("away", "/elsewhere", "2026-10-17T11:00:00Z", None));
        all.extend(
            (0..60).map(|n| meta(&format!("old{n}"), &cwd(5), "2026-10-01T10:00:00Z", None)),
        );
        let workspaces: Vec<PathBuf> = folders.iter().map(|dir| dir.path().to_path_buf()).collect();

        for limit in [10, LIST_LIMIT, ARCHIVED_LIMIT, usize::MAX] {
            let asked = std::cell::RefCell::new(Vec::new());
            let lists = futures::executor::block_on(by_workspace_up_to(
                |n| {
                    asked.borrow_mut().push(n);
                    std::future::ready(all.iter().take(n).cloned().collect())
                },
                &workspaces,
                limit,
            ));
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
                LIST_LIMIT => &[50, 200, 800],
                _ => &[50, 200, 800, 3200],
            };
            assert_eq!(*asked.borrow(), expected, "limit {limit}");
        }
        let lists = futures::executor::block_on(by_workspace_up_to(
            |n| std::future::ready(all.iter().take(n).cloned().collect()),
            &workspaces,
            LIST_LIMIT,
        ));
        assert!(lists[2].iter().any(|meta| meta.id == "tree"));
        assert!(lists.iter().flatten().all(|meta| meta.id != "away"));
        assert_eq!(lists[5].len(), LIST_LIMIT);

        let none = futures::executor::block_on(by_workspace_up_to(
            |_| -> std::future::Ready<Vec<SessionMeta>> {
                unreachable!("no workspace, no listing")
            },
            &[],
            LIST_LIMIT,
        ));
        assert!(none.is_empty());
    }

    /// A pin past the list's reach is listed after the rest, once, and only
    /// in its own workspace.
    #[test]
    fn a_pin_the_list_did_not_reach_is_added_once_in_its_workspace() {
        let here = tempfile::tempdir().unwrap();
        let cwd = here.path().to_string_lossy().into_owned();
        let pinned = |id: &str, cwd: &str| SessionMeta {
            pinned: Some(1),
            ..meta(id, cwd, "2026-01-01T00:00:00Z", None)
        };
        let mut listed = vec![pinned("near", &cwd)];
        with_pins(
            &mut listed,
            &[
                pinned("old", &cwd),
                pinned("near", &cwd),
                pinned("away", "/elsewhere"),
            ],
            here.path(),
        );
        let ids: Vec<&str> = listed.iter().map(|meta| meta.id.as_str()).collect();
        assert_eq!(ids, ["near", "old"]);
    }
}
