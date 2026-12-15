//! What the sidebar lists (`app.md` §7, §13), without a window: each open
//! workspace as a group, its sessions under it with the state of the ones
//! that are open, the section above them that gathers what waits on you, and
//! what the dock badge counts.
//!
//! A session is the memory capability's; the rows here are its saved ones
//! ([`SessionRow`]) joined with the sessions the app has open, each of which
//! is an agent with a state of its own. Each row also carries where its folder
//! stands with git ([`GitMap`], read by the shell): the icon of its slot and
//! the counts of its tooltip. A workspace lists its sessions in one
//! list by last activity, open or only saved ([`entries`]), the newest few
//! shown and the rest behind a fold ([`listing`]); [`needs_you`] mirrors, across
//! every workspace, the rows that wait on you. The archived sessions are not
//! in those lists: [`archived`] lists them alone, by time across workspaces,
//! for the Archived view ([`SidebarList`]). The By time view ([`by_time`]) lists every
//! workspace's rows together under the day groups of [`Age`], the choice
//! between it and the workspaces being [`GroupBy`].

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use agent::worktree::{WorktreeStanding, WorktreeStatus};
use chrono::{DateTime, Utc};

use crate::clock::Zone;
use crate::sessions::{Age, SessionRow, Tree};

/// What a session is doing, from its agent's state (`app.md` §5, §13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionActivity {
    /// Nothing: it shows when it was last used.
    Idle,
    /// A turn runs: `⠋`.
    Running,
    /// A question waits on you: `⊘`.
    Waiting,
    /// The last turn stopped early or failed: `▲`.
    Stopped,
    /// A turn finished since you last looked: `✓`.
    Done,
}

impl SessionActivity {
    /// The words beside the name, in place of when it was last used.
    #[must_use]
    pub const fn words(self) -> Option<&'static str> {
        match self {
            Self::Idle => None,
            Self::Running => Some("running"),
            Self::Waiting => Some("waiting on you"),
            Self::Stopped => Some("stopped early"),
            Self::Done => Some("done"),
        }
    }

    /// A turn of the session runs or waits on you: the session is in use, so
    /// it is not archived or deleted under the person using it.
    #[must_use]
    pub const fn busy(self) -> bool {
        matches!(self, Self::Running | Self::Waiting)
    }

    /// The session waits for you to look at it: a question, a turn that
    /// stopped early, or one that ended unseen. What the Needs you section
    /// mirrors.
    #[must_use]
    pub const fn needs_you(self) -> bool {
        matches!(self, Self::Waiting | Self::Stopped | Self::Done)
    }
}

/// `path` as the file system names it (symbolic links and `..` resolved), or as
/// given if it cannot be. It asks the file system, so it is called once when a
/// folder is first met, never while drawing.
#[must_use]
pub fn resolve(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// A workspace in the sidebar: a folder, the project it is the primary of,
/// and the branch it is on now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceGroup {
    pub path: PathBuf,
    /// What its header, the rail and the rows away from it call it: its
    /// project's name (`agent::project`), the folder's for a folder no project
    /// has. Set when the group is made and again as the lists are read, so a
    /// saved project renames it.
    pub name: String,
    /// How many other folders its project has besides the primary (its
    /// sources): the strip's chip says `+1 folder`. Set with [`Self::name`].
    pub extra: usize,
    /// The folder resolved, read once: what two spellings of it are compared
    /// by.
    pub key: PathBuf,
    /// The git branch, as the workspace-context capability reads it each
    /// request; `None` outside a repository.
    pub branch: Option<String>,
    /// Its saved sessions that are not archived, newest first.
    pub saved: Vec<SessionRow>,
    /// Its archived sessions, newest first: the Archived view's rows.
    pub archived: Vec<SessionRow>,
    /// The fold is open (`▾ Show fewer`): every session is listed, not the
    /// newest [`SHOWN`]. Not kept between launches.
    pub show_all: bool,
    /// The workspace is collapsed: its header alone, no rows and no fold row
    /// (Needs you still mirrors its waiting rows). Kept between launches.
    pub collapsed: bool,
}

impl WorkspaceGroup {
    /// The workspace of `path`, named as `config`'s projects name it.
    #[must_use]
    pub fn new(path: PathBuf, config: &agent::Config) -> Self {
        let project = agent::project::Project::find(config, &path);
        Self {
            key: resolve(&path),
            name: project.name,
            extra: project.folders.len().saturating_sub(1),
            path,
            branch: None,
            saved: Vec::new(),
            archived: Vec::new(),
            show_all: false,
            collapsed: false,
        }
    }

    /// What the strip's chip says of the project's other folders: `+1 folder`,
    /// `+2 folders`; none for a project with the primary alone.
    #[must_use]
    pub fn extra_words(&self) -> Option<String> {
        (self.extra > 0).then(|| {
            format!(
                "+{} {}",
                self.extra,
                if self.extra == 1 { "folder" } else { "folders" }
            )
        })
    }

    /// The folder's own name, whatever its project is called.
    #[must_use]
    pub fn folder_name(&self) -> String {
        self.path.file_name().map_or_else(
            || self.path.to_string_lossy().into_owned(),
            |name| name.to_string_lossy().into_owned(),
        )
    }
}

/// What a workspace in `folder` is called: the name of the project `config`
/// has for it, else the folder's own (`agent::project::Project::find`). It
/// may ask the file system, so it is called as the lists are read, never
/// while drawing.
#[must_use]
pub fn project_name(config: &agent::Config, folder: &Path) -> String {
    agent::project::Project::find(config, folder).name
}

/// A session the app has open: its agent's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveSession {
    /// Which of the app's open sessions it is.
    pub slot: usize,
    /// The id it is saved under, once its first message is.
    pub id: Option<String>,
    /// What to call it until it is saved: its first message.
    pub title: String,
    pub state: SessionActivity,
    /// When its agent last did something that is yours to see: a turn
    /// started, a question arrived. `None` for a session only clicked open
    /// (it keeps its place), and for one not saved yet, which is as new as the
    /// moment it was made.
    pub active: Option<DateTime<Utc>>,
    /// The worktree its agent works in, when it has one, with the branch read
    /// from it: fresher than the saved row's.
    pub tree: Option<Tree>,
}

/// One row of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryEntry {
    /// The id it is saved under; `None` for a session not saved yet.
    pub id: Option<String>,
    /// The worktree the session runs or ran in, with the branch last read from
    /// it: the branch its meta names, and the folder its `git` was read in.
    pub tree: Option<Tree>,
    /// Where the folder the session works in stands with git (`app.md` §7):
    /// its worktree's, else its workspace's, as last read; `None` until read,
    /// and for a folder that is not a repository. The icon of the row's slot,
    /// and the counts of its tooltip.
    pub git: Option<WorktreeStatus>,
    /// Which open session it is, when it is open.
    pub slot: Option<usize>,
    pub title: String,
    /// The words of the row's tooltip: its state in words, else when it was
    /// last used, then ` · ` and the whole branch when it is known, then how
    /// many files are changed or how many commits are not pushed
    /// (`3h ago · lulu/chips-wrap · 2 commits ahead`).
    pub meta: String,
    /// The workspace a row names beside its title: `None` in its own
    /// workspace's list, the workspace's name on a row of Needs you or of the
    /// By time view, which are drawn away from their workspace's header.
    pub workspace: Option<String>,
    pub state: SessionActivity,
    /// The session in front.
    pub current: bool,
    /// Its last activity: the newer of when it was saved and when its agent
    /// last did something. What the rows are ordered by.
    pub at: DateTime<Utc>,
    /// Its place in the pinned order, when it is pinned: what the Pinned
    /// section orders its mirrors by. `None` for a session not saved yet.
    pub pinned: Option<u64>,
}

/// Where each folder stands with git, by the folder as the sidebar lists it: a
/// workspace's own path, or a worktree's folder.
pub type GitMap = HashMap<PathBuf, WorktreeStatus>;

/// Where the folder a session works in stands with git: its worktree's, else
/// its workspace's `workspace`.
fn git_of(git: &GitMap, workspace: &Path, tree: Option<&Tree>) -> Option<WorktreeStatus> {
    git.get(tree.map_or(workspace, |tree| tree.folder.as_path()))
        .cloned()
}

/// The words of a row's tooltip (`app.md` §7): `words`, the state or when it
/// was last used, then the branch when it is known (a worktree's is the one
/// read from it, else the folder's own), then `3 files changed` while
/// something is changed and not committed, or `2 commits ahead` once it is
/// clean with commits not pushed.
fn tooltip_words(words: String, tree: Option<&Tree>, git: Option<&WorktreeStatus>) -> String {
    let branch = tree
        .and_then(|tree| tree.branch.as_deref())
        .or_else(|| git.and_then(|git| git.branch.as_deref()));
    let mut out = words;
    if let Some(branch) = branch {
        out.push_str(" · ");
        out.push_str(branch);
    }
    if let Some(git) = git {
        let (count, what) = match git.standing() {
            WorktreeStanding::Clean => return out,
            WorktreeStanding::Dirty => (git.changed, ("file changed", "files changed")),
            WorktreeStanding::Ahead => (git.ahead, ("commit ahead", "commits ahead")),
        };
        let noun = if count == 1 { what.0 } else { what.1 };
        out = format!("{out} · {count} {noun}");
    }
    out
}

/// A session's worktree from its saved row and from its agent's folder: the
/// agent's branch is the freshest, the row's the only one a session not open
/// has.
fn merged(saved: Option<&Tree>, open: Option<&Tree>) -> Option<Tree> {
    match (saved, open) {
        (Some(saved), Some(open)) => Some(Tree {
            folder: open.folder.clone(),
            branch: open.branch.clone().or_else(|| saved.branch.clone()),
        }),
        (Some(tree), None) | (None, Some(tree)) => Some(tree.clone()),
        (None, None) => None,
    }
}

/// The rows of the workspace in the folder `workspace` in one list, newest
/// activity first (`app.md` §7): its saved sessions, each with its agent's state
/// when it is open, and the open sessions that are not saved yet, which are as
/// new as they are. Each row carries where the folder its session works in
/// stands with git (`git`, by folder). A session clicked open and not written
/// in keeps its place; a tie keeps the order the memory capability lists them
/// in, the unsaved first.
#[must_use]
pub fn entries(
    workspace: &Path,
    git: &GitMap,
    saved: &[SessionRow],
    open: &[LiveSession],
    front: Option<usize>,
) -> Vec<DirectoryEntry> {
    let is_open = |row: &SessionRow| {
        open.iter()
            .find(|open| open.id.as_deref() == Some(row.id.as_str()))
    };
    let unsaved = open
        .iter()
        .rev()
        .filter(|open| {
            open.id
                .as_deref()
                .is_none_or(|id| !saved.iter().any(|row| row.id == id))
        })
        .map(|open| {
            let here = git_of(git, workspace, open.tree.as_ref());
            DirectoryEntry {
                id: open.id.clone(),
                slot: Some(open.slot),
                title: open.title.clone(),
                meta: tooltip_words(
                    open.state
                        .words()
                        .map_or_else(|| "now".to_string(), str::to_string),
                    open.tree.as_ref(),
                    here.as_ref(),
                ),
                workspace: None,
                tree: open.tree.clone(),
                git: here,
                state: open.state,
                current: front == Some(open.slot),
                at: open.active.unwrap_or(DateTime::<Utc>::MAX_UTC),
                pinned: None,
            }
        });
    let listed = saved.iter().map(|row| {
        let open = is_open(row);
        let state = open.map_or(SessionActivity::Idle, |open| open.state);
        let tree = merged(row.tree.as_ref(), open.and_then(|open| open.tree.as_ref()));
        let here = git_of(git, workspace, tree.as_ref());
        DirectoryEntry {
            id: Some(row.id.clone()),
            slot: open.map(|open| open.slot),
            title: row.title.clone(),
            meta: tooltip_words(
                state
                    .words()
                    .map_or_else(|| row.when.clone(), str::to_string),
                tree.as_ref(),
                here.as_ref(),
            ),
            workspace: None,
            tree,
            git: here,
            state,
            current: open.is_some_and(|open| front == Some(open.slot)),
            at: open
                .and_then(|open| open.active)
                .map_or(row.at, |active| active.max(row.at)),
            pinned: row.pinned,
        }
    });
    let mut rows: Vec<DirectoryEntry> = unsaved.chain(listed).collect();
    rows.sort_by_key(|entry| std::cmp::Reverse(entry.at));
    rows
}

/// How many sessions a workspace lists before `▸ N more`.
pub const SHOWN: usize = 6;

/// What one workspace lists (`app.md` §7): its sessions in one list, the
/// newest [`SHOWN`] of them unless the fold is open. A pinned session is not
/// in it: it is drawn in the Pinned section instead ([`pinned`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkspaceListing {
    /// Every session of the workspace that is not pinned, newest activity
    /// first.
    pub entries: Vec<DirectoryEntry>,
    /// Its pinned sessions, newest activity first: drawn in the Pinned
    /// section, not here. The rail lists the open ones with the rest
    /// ([`Self::by_activity`]).
    pub pinned: Vec<DirectoryEntry>,
    /// The fold is open: all of them are shown.
    pub all: bool,
}

impl WorkspaceListing {
    /// The rows drawn, in order.
    #[must_use]
    pub fn shown(&self) -> &[DirectoryEntry] {
        if self.all {
            &self.entries
        } else {
            &self.entries[..self.entries.len().min(SHOWN)]
        }
    }

    /// How many sessions are behind the fold: what `▸ N more` counts.
    #[must_use]
    pub fn hidden(&self) -> usize {
        self.entries.len() - self.shown().len()
    }

    /// Whether the list has more than it starts with: the row that shows the
    /// rest, or fewer, is there.
    #[must_use]
    pub fn can_fold(&self) -> bool {
        self.entries.len() > SHOWN
    }

    /// Whether the session `id` is in the list but not drawn.
    #[must_use]
    pub fn hides(&self, id: &str) -> bool {
        self.entries[self.shown().len()..]
            .iter()
            .any(|entry| entry.id.as_deref() == Some(id))
    }

    /// Every session of the workspace, pinned or not, newest activity first:
    /// what the rail lists the open ones of.
    #[must_use]
    pub fn by_activity(&self) -> Vec<DirectoryEntry> {
        let mut rows: Vec<DirectoryEntry> =
            self.entries.iter().chain(&self.pinned).cloned().collect();
        rows.sort_by_key(|entry| std::cmp::Reverse(entry.at));
        rows
    }
}

/// The listing of one workspace from its `entries`: the pinned ones are set
/// apart, since the Pinned section draws them.
#[must_use]
pub fn listing(entries: Vec<DirectoryEntry>, all: bool) -> WorkspaceListing {
    let (pinned, entries) = entries
        .into_iter()
        .partition(|entry| entry.pinned.is_some());
    WorkspaceListing {
        entries,
        pinned,
        all,
    }
}

/// The Needs you section (`app.md` §7): across every workspace, a mirror of
/// the rows whose state is `waiting on you`, `stopped early` or `done`,
/// newest activity first, each as `(its workspace, the row)` with the
/// workspace's name in the row's `workspace`, which the row draws between its
/// title and its slot. The rows stay in their workspaces too, whether a fold
/// or a collapse hides them or not. `groups` gives each workspace's place,
/// name and every row.
#[must_use]
pub fn needs_you<'a>(
    groups: impl IntoIterator<Item = (usize, &'a str, &'a [DirectoryEntry])>,
) -> Vec<(usize, DirectoryEntry)> {
    let mut rows: Vec<(usize, DirectoryEntry)> = groups
        .into_iter()
        .flat_map(|(at, name, entries)| {
            entries
                .iter()
                .filter(|entry| entry.state.needs_you())
                .map(move |entry| {
                    let mut mirror = entry.clone();
                    // The accent bar marks the one session in front, in its
                    // workspace's row.
                    mirror.current = false;
                    mirror.workspace = Some(name.to_string());
                    (at, mirror)
                })
        })
        .collect();
    rows.sort_by_key(|(_, entry)| std::cmp::Reverse(entry.at));
    rows
}

/// The Pinned section (`app.md` §7): across every workspace, the pinned rows
/// in the order they were pinned (a tie by id), never by activity, so a pin
/// keeps its place. A pinned session moves here: this is its one row (its
/// workspace's list and the By time view leave it out), so it carries the
/// `accent` bar when it is in front. Each is `(its workspace, the row)` with
/// the workspace's name in the row's `workspace`, as Needs you's are.
/// `groups` gives each workspace's place, name and every row.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn pinned<'a>(
    groups: impl IntoIterator<Item = (usize, &'a str, &'a [DirectoryEntry])>,
) -> Vec<(usize, DirectoryEntry)> {
    let mut rows: Vec<(usize, DirectoryEntry)> = groups
        .into_iter()
        .flat_map(|(at, name, entries)| {
            entries
                .iter()
                .filter(|entry| entry.pinned.is_some())
                .map(move |entry| {
                    let mut row = entry.clone();
                    row.workspace = Some(name.to_string());
                    (at, row)
                })
        })
        .collect();
    rows.sort_by(|(_, a), (_, b)| (a.pinned, &a.id).cmp(&(b.pinned, &b.id)));
    rows
}

/// One day group of the By time view: the rows of every workspace whose last
/// activity falls in `age`, newest first, each with the workspace it is
/// listed under. The fold is per group, as a workspace's is in the other view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Day {
    pub age: Age,
    /// `(its workspace, the row)`, newest activity first.
    pub rows: Vec<(usize, DirectoryEntry)>,
    /// The fold is open: every row is shown, not the newest [`SHOWN`].
    pub all: bool,
}

impl Day {
    /// The rows drawn, in order.
    #[must_use]
    pub fn shown(&self) -> &[(usize, DirectoryEntry)] {
        if self.all {
            &self.rows
        } else {
            &self.rows[..self.rows.len().min(SHOWN)]
        }
    }

    /// How many rows are behind the fold: what `▸ N more` counts.
    #[must_use]
    pub fn hidden(&self) -> usize {
        self.rows.len() - self.shown().len()
    }

    /// Whether the group has more than it starts with.
    #[must_use]
    pub fn can_fold(&self) -> bool {
        self.rows.len() > SHOWN
    }

    /// Whether the session `id` is in the group but not drawn.
    #[must_use]
    pub fn hides(&self, id: &str) -> bool {
        self.rows[self.shown().len()..]
            .iter()
            .any(|(_, entry)| entry.id.as_deref() == Some(id))
    }
}

/// The By time view (`app.md` §7): the rows of every workspace in one list,
/// newest activity first, under the day groups of [`Age`] (a group with nothing
/// in it is left out), each row naming its workspace (`workspace`: there is no
/// header over it). A row is in the day its last activity falls in as of `now`
/// by calendar day in `zone` ([`Age::of`]), so the groups are right whenever
/// they are drawn: a session that waited since 23:50 is yesterday's at 00:10,
/// and one whose time is ahead of `now` (an open session not saved yet) is
/// today's. `groups` gives each workspace's place, name and every row;
/// `unfolded` the day groups whose fold is open. A tie keeps the order of the
/// workspaces, then of their rows. A pinned session is left out: the Pinned
/// section above the day groups draws it.
#[must_use]
pub fn by_time<'a, S: std::hash::BuildHasher>(
    groups: impl IntoIterator<Item = (usize, &'a str, &'a [DirectoryEntry])>,
    unfolded: &HashSet<Age, S>,
    now: DateTime<Utc>,
    zone: Zone,
) -> Vec<Day> {
    let mut rows: Vec<(Age, usize, DirectoryEntry)> = groups
        .into_iter()
        .flat_map(|(at, name, entries)| {
            // A pinned session is drawn in the Pinned section, not here.
            entries
                .iter()
                .filter(|entry| entry.pinned.is_none())
                .map(move |entry| {
                    // Ahead of now counts as now (and spares the zone a moment it
                    // cannot name).
                    let then = entry.at.min(now);
                    let mut row = entry.clone();
                    row.workspace = Some(name.to_string());
                    (Age::of(then, now, zone), at, row)
                })
        })
        .collect();
    rows.sort_by_key(|(_, _, entry)| std::cmp::Reverse(entry.at));
    Age::ALL
        .into_iter()
        .filter_map(|age| {
            let of_age: Vec<(usize, DirectoryEntry)> = rows
                .iter()
                .filter(|(found, _, _)| *found == age)
                .map(|(_, at, entry)| (*at, entry.clone()))
                .collect();
            (!of_age.is_empty()).then(|| Day {
                age,
                rows: of_age,
                all: unfolded.contains(&age),
            })
        })
        .collect()
}

/// How the sidebar groups the sessions of its column (`app.md` §7): by
/// workspace, the default, or by time. One axis at a time, never both. The
/// choice is kept between launches (`WindowState::group_by`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum GroupBy {
    /// Each workspace as a group, its sessions under it.
    #[default]
    Workspace,
    /// Every workspace's sessions together under the day groups.
    Time,
}

/// Which list the sidebar's column shows (`app.md` §7): the workspaces with
/// their sessions, every workspace's sessions by time, or the archived
/// sessions alone. Only the first two are kept between launches ([`GroupBy`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SidebarList {
    /// Needs you, then each workspace's sessions.
    #[default]
    Workspaces,
    /// Needs you, then every workspace's sessions under the day groups.
    Time,
    /// The archived sessions of the open workspaces, by time.
    Archived,
}

impl SidebarList {
    /// The words of the view in the view menu, the View menu and the palette.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Workspaces => "By project",
            Self::Time => "By time",
            Self::Archived => "Archived",
        }
    }

    /// The view that lists the sessions grouped `by`.
    #[must_use]
    pub const fn of(by: GroupBy) -> Self {
        match by {
            GroupBy::Workspace => Self::Workspaces,
            GroupBy::Time => Self::Time,
        }
    }

    /// The grouping this view is the choice of: none for the Archived view,
    /// which is a place to look and not a way to group.
    #[must_use]
    pub const fn group_by(self) -> Option<GroupBy> {
        match self {
            Self::Workspaces => Some(GroupBy::Workspace),
            Self::Time => Some(GroupBy::Time),
            Self::Archived => None,
        }
    }
}

/// Orders the reads of the lists against the changes made to what they list:
/// reads are not ordered on the bridge, so one issued before a session was
/// archived, restored or deleted may land after the change and bring its row
/// back for a frame. Each read takes a stamp when it is issued
/// ([`Self::issue`]); when a change is made ([`Self::settle`]) every read
/// issued so far is out of date, and its result is dropped
/// ([`Self::admits`]); the read issued after the change is the one that counts.
/// Two reads of one list with no change between them land in any order too,
/// and the older one would bring back what the newer one replaced (a name
/// taken back): of the reads of a list, one older than the newest landed is
/// dropped as well ([`Self::lands`]).
#[derive(Debug, Default)]
pub struct Fence {
    issued: u64,
    settled: u64,
    /// The newest stamp landed of each list: a workspace's folder, archived or
    /// not.
    landed: HashMap<(PathBuf, bool), u64>,
}

impl Fence {
    /// A read is issued: its stamp.
    pub fn issue(&mut self) -> u64 {
        self.issued += 1;
        self.issued
    }

    /// A change has been made: the reads issued so far are out of date.
    pub fn settle(&mut self) {
        self.settled = self.issued;
    }

    /// Whether the result of the read stamped `stamp` is current.
    #[must_use]
    pub const fn admits(&self, stamp: u64) -> bool {
        stamp > self.settled
    }

    /// Whether the result of the read stamped `stamp` of the list of `folder`
    /// (its archived sessions when `archived`) is current: admitted, and no
    /// newer read of that list landed before it. A current one is taken as
    /// the newest landed.
    pub fn lands(&mut self, stamp: u64, folder: &Path, archived: bool) -> bool {
        if !self.admits(stamp) {
            return false;
        }
        let newest = self
            .landed
            .entry((folder.to_path_buf(), archived))
            .or_default();
        if stamp < *newest {
            return false;
        }
        *newest = stamp;
        true
    }
}

/// A row of the Archived view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchivedRow {
    /// The workspace it was archived from, by its place in the sidebar.
    pub group: usize,
    pub id: String,
    pub title: String,
    /// When it was last used, the words of the row's tooltip: `2h ago`, or
    /// nothing for a session with no time.
    pub meta: String,
    /// The workspace it was archived from, by its name.
    pub workspace: String,
    /// When it was saved: what the rows are ordered by.
    pub at: DateTime<Utc>,
}

/// The Archived view (`app.md` §7): the archived sessions of every open
/// workspace in one list by time, newest first, under the day groups of
/// [`Age`] (a group with nothing in it is left out), each row's `meta` the
/// time for its tooltip and its `workspace` the name it draws. `groups` gives
/// each workspace's place, name and archived rows. A tie keeps the order of the
/// workspaces, then of their rows.
#[must_use]
pub fn archived<'a>(
    groups: impl IntoIterator<Item = (usize, &'a str, &'a [SessionRow])>,
) -> Vec<(Age, Vec<ArchivedRow>)> {
    let mut rows: Vec<(Age, ArchivedRow)> = groups
        .into_iter()
        .flat_map(|(group, name, rows)| {
            rows.iter().map(move |row| {
                (
                    row.age,
                    ArchivedRow {
                        group,
                        id: row.id.clone(),
                        title: row.title.clone(),
                        meta: row.when.clone(),
                        workspace: name.to_string(),
                        at: row.at,
                    },
                )
            })
        })
        .collect();
    rows.sort_by_key(|(_, row)| std::cmp::Reverse(row.at));
    Age::ALL
        .into_iter()
        .filter_map(|age| {
            let of_age: Vec<ArchivedRow> = rows
                .iter()
                .filter(|(found, _)| *found == age)
                .map(|(_, row)| row.clone())
                .collect();
            (!of_age.is_empty()).then_some((age, of_age))
        })
        .collect()
}

/// The sessions of a workspace that Archive all done puts away (`app.md`
/// §7): those saved (a session with nothing said has nothing to archive) and
/// not in use. A session that runs or waits stays.
#[must_use]
pub fn archivable(entries: &[DirectoryEntry]) -> Vec<&DirectoryEntry> {
    entries
        .iter()
        .filter(|entry| entry.id.is_some() && !entry.state.busy())
        .collect()
}

/// How many sessions wait on you: what the dock badge counts.
#[must_use]
pub fn waiting(open: &[LiveSession]) -> usize {
    open.iter()
        .filter(|open| open.state == SessionActivity::Waiting)
        .count()
}

/// Which group is the folder `key` (already resolved), by the keys read when
/// the groups were made: no file-system call.
#[must_use]
pub fn position_of(groups: &[WorkspaceGroup], key: &Path) -> Option<usize> {
    groups.iter().position(|group| group.key == key)
}

/// Whether `path` is one of the groups already (the same folder once both are
/// resolved). It resolves `path`: for a folder just chosen, not for drawing.
#[must_use]
pub fn position(groups: &[WorkspaceGroup], path: &Path) -> Option<usize> {
    position_of(groups, &resolve(path))
}

#[cfg(test)]
mod tests;
