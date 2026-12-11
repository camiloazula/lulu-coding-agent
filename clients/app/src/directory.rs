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
//! for the Archived view ([`View`]). The By time view ([`by_time`]) lists every
//! workspace's rows together under the day groups of [`Age`], the choice
//! between it and the workspaces being [`GroupBy`].

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use agent::worktree::{Standing, Status};
use chrono::{DateTime, Utc};

use crate::clock::Zone;
use crate::sessions::{Age, SessionRow, Tree};

/// What a session is doing, from its agent's state (`app.md` §5, §13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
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

impl State {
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
pub struct Group {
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

impl Group {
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
pub struct Open {
    /// Which of the app's open sessions it is.
    pub slot: usize,
    /// The id it is saved under, once its first message is.
    pub id: Option<String>,
    /// What to call it until it is saved: its first message.
    pub title: String,
    pub state: State,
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
pub struct Entry {
    /// The id it is saved under; `None` for a session not saved yet.
    pub id: Option<String>,
    /// The worktree the session runs or ran in, with the branch last read from
    /// it: the branch its meta names, and the folder its `git` was read in.
    pub tree: Option<Tree>,
    /// Where the folder the session works in stands with git (`app.md` §7):
    /// its worktree's, else its workspace's, as last read; `None` until read,
    /// and for a folder that is not a repository. The icon of the row's slot,
    /// and the counts of its tooltip.
    pub git: Option<Status>,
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
    pub state: State,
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
pub type GitMap = HashMap<PathBuf, Status>;

/// Where the folder a session works in stands with git: its worktree's, else
/// its workspace's `workspace`.
fn git_of(git: &GitMap, workspace: &Path, tree: Option<&Tree>) -> Option<Status> {
    git.get(tree.map_or(workspace, |tree| tree.folder.as_path()))
        .cloned()
}

/// The words of a row's tooltip (`app.md` §7): `words`, the state or when it
/// was last used, then the branch when it is known (a worktree's is the one
/// read from it, else the folder's own), then `3 files changed` while
/// something is changed and not committed, or `2 commits ahead` once it is
/// clean with commits not pushed.
fn tooltip_words(words: String, tree: Option<&Tree>, git: Option<&Status>) -> String {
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
            Standing::Clean => return out,
            Standing::Dirty => (git.changed, ("file changed", "files changed")),
            Standing::Ahead => (git.ahead, ("commit ahead", "commits ahead")),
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
    open: &[Open],
    front: Option<usize>,
) -> Vec<Entry> {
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
            Entry {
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
        let state = open.map_or(State::Idle, |open| open.state);
        let tree = merged(row.tree.as_ref(), open.and_then(|open| open.tree.as_ref()));
        let here = git_of(git, workspace, tree.as_ref());
        Entry {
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
    let mut rows: Vec<Entry> = unsaved.chain(listed).collect();
    rows.sort_by_key(|entry| std::cmp::Reverse(entry.at));
    rows
}

/// How many sessions a workspace lists before `▸ N more`.
pub const SHOWN: usize = 6;

/// What one workspace lists (`app.md` §7): its sessions in one list, the
/// newest [`SHOWN`] of them unless the fold is open. A pinned session is not
/// in it: it is drawn in the Pinned section instead ([`pinned`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Listing {
    /// Every session of the workspace that is not pinned, newest activity
    /// first.
    pub entries: Vec<Entry>,
    /// Its pinned sessions, newest activity first: drawn in the Pinned
    /// section, not here. The rail lists the open ones with the rest
    /// ([`Self::by_activity`]).
    pub pinned: Vec<Entry>,
    /// The fold is open: all of them are shown.
    pub all: bool,
}

impl Listing {
    /// The rows drawn, in order.
    #[must_use]
    pub fn shown(&self) -> &[Entry] {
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
    pub fn by_activity(&self) -> Vec<Entry> {
        let mut rows: Vec<Entry> = self.entries.iter().chain(&self.pinned).cloned().collect();
        rows.sort_by_key(|entry| std::cmp::Reverse(entry.at));
        rows
    }
}

/// The listing of one workspace from its `entries`: the pinned ones are set
/// apart, since the Pinned section draws them.
#[must_use]
pub fn listing(entries: Vec<Entry>, all: bool) -> Listing {
    let (pinned, entries) = entries
        .into_iter()
        .partition(|entry| entry.pinned.is_some());
    Listing {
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
    groups: impl IntoIterator<Item = (usize, &'a str, &'a [Entry])>,
) -> Vec<(usize, Entry)> {
    let mut rows: Vec<(usize, Entry)> = groups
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
    groups: impl IntoIterator<Item = (usize, &'a str, &'a [Entry])>,
) -> Vec<(usize, Entry)> {
    let mut rows: Vec<(usize, Entry)> = groups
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
    pub rows: Vec<(usize, Entry)>,
    /// The fold is open: every row is shown, not the newest [`SHOWN`].
    pub all: bool,
}

impl Day {
    /// The rows drawn, in order.
    #[must_use]
    pub fn shown(&self) -> &[(usize, Entry)] {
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
    groups: impl IntoIterator<Item = (usize, &'a str, &'a [Entry])>,
    unfolded: &HashSet<Age, S>,
    now: DateTime<Utc>,
    zone: Zone,
) -> Vec<Day> {
    let mut rows: Vec<(Age, usize, Entry)> = groups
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
            let of_age: Vec<(usize, Entry)> = rows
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
pub enum View {
    /// Needs you, then each workspace's sessions.
    #[default]
    Workspaces,
    /// Needs you, then every workspace's sessions under the day groups.
    Time,
    /// The archived sessions of the open workspaces, by time.
    Archived,
}

impl View {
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
pub fn archivable(entries: &[Entry]) -> Vec<&Entry> {
    entries
        .iter()
        .filter(|entry| entry.id.is_some() && !entry.state.busy())
        .collect()
}

/// How many sessions wait on you: what the dock badge counts.
#[must_use]
pub fn waiting(open: &[Open]) -> usize {
    open.iter()
        .filter(|open| open.state == State::Waiting)
        .count()
}

/// Which group is the folder `key` (already resolved), by the keys read when
/// the groups were made: no file-system call.
#[must_use]
pub fn position_of(groups: &[Group], key: &Path) -> Option<usize> {
    groups.iter().position(|group| group.key == key)
}

/// Whether `path` is one of the groups already (the same folder once both are
/// resolved). It resolves `path`: for a folder just chosen, not for drawing.
#[must_use]
pub fn position(groups: &[Group], path: &Path) -> Option<usize> {
    position_of(groups, &resolve(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`super::entries`] of a workspace whose folders have not been read.
    fn entries(saved: &[SessionRow], open: &[Open], front: Option<usize>) -> Vec<Entry> {
        super::entries(Path::new("/w"), &GitMap::new(), saved, open, front)
    }

    /// Where a folder stands with git, as the shell's read leaves it.
    fn status(branch: &str, changed: usize, ahead: usize) -> Status {
        Status {
            branch: Some(branch.to_string()),
            changed,
            ahead,
        }
    }

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text).unwrap().to_utc()
    }

    fn row(id: &str, title: &str, when: &str, saved: &str) -> SessionRow {
        SessionRow {
            id: id.to_string(),
            tree: None,
            title: title.to_string(),
            when: when.to_string(),
            age: Age::Today,
            at: at(saved),
            pinned: None,
        }
    }

    /// A row saved at 10:00 on the day the tests read.
    fn saved_row(id: &str, title: &str, when: &str) -> SessionRow {
        row(id, title, when, "2026-10-20T10:00:00Z")
    }

    fn open(slot: usize, id: Option<&str>, title: &str, state: State) -> Open {
        Open {
            slot,
            id: id.map(str::to_string),
            title: title.to_string(),
            state,
            active: None,
            tree: None,
        }
    }

    fn titles(rows: &[Entry]) -> Vec<&str> {
        rows.iter().map(|row| row.title.as_str()).collect()
    }

    fn tree(branch: Option<&str>) -> Tree {
        Tree {
            folder: PathBuf::from("/w/.lulu/worktrees/ab12cd34"),
            branch: branch.map(str::to_string),
        }
    }

    /// A worktree session's meta, the words of its tooltip, is its state or
    /// its time and then its whole branch; one with no branch read yet shows
    /// the state or the time only.
    #[test]
    fn a_session_in_a_worktree_names_its_whole_branch_after_the_state_or_the_time() {
        let mut in_tree = saved_row("a", "chips", "2h ago");
        in_tree.tree = Some(tree(Some("lulu/chips-wrap")));
        let mut unread = saved_row("b", "unread", "3h ago");
        unread.tree = Some(tree(None));
        let rows = entries(&[in_tree.clone(), unread], &[], None);
        let chips = rows.iter().find(|row| row.title == "chips").unwrap();
        assert_eq!(chips.meta, "2h ago · lulu/chips-wrap");
        assert!(chips.tree.is_some(), "the slot needs no branch");
        let unread = rows.iter().find(|row| row.title == "unread").unwrap();
        assert_eq!(unread.meta, "3h ago");
        assert!(unread.tree.is_some());

        // Open and running: the state, then the branch of the agent's folder,
        // fresher than the row's, which is the one kept.
        let mut running = open(0, Some("a"), "chips", State::Running);
        running.tree = Some(tree(Some("lulu/renamed")));
        let rows = entries(&[in_tree], &[running], None);
        assert_eq!(rows[0].meta, "running · lulu/renamed");
        assert_eq!(
            rows[0]
                .tree
                .as_ref()
                .and_then(|tree| tree.branch.as_deref()),
            Some("lulu/renamed")
        );

        // Not saved yet: as new as it is.
        let mut fresh = open(0, None, "New session", State::Idle);
        fresh.tree = Some(tree(Some("lulu/ab12cd34")));
        assert_eq!(
            entries(&[], &[fresh], Some(0))[0].meta,
            "now · lulu/ab12cd34"
        );

        // The branch is never cut.
        let mut long = saved_row("c", "long", "5d ago");
        long.tree = Some(tree(Some("lulu/a-very-long-branch-name")));
        assert_eq!(
            entries(&[long], &[], None)[0].meta,
            "5d ago · lulu/a-very-long-branch-name"
        );
    }

    /// The tooltip says the state or the time, then the branch, then how many
    /// files are changed (while any is) or how many commits are not pushed
    /// (once the folder is clean), the singular for one. A session in a
    /// worktree is read in the worktree's folder, any other in the workspace's.
    #[test]
    fn the_tooltip_adds_the_branch_and_the_counts_of_the_folder_the_session_works_in() {
        let workspace = Path::new("/w");
        let mut git = GitMap::new();
        git.insert(workspace.to_path_buf(), status("main", 3, 0));
        git.insert(tree(None).folder, status("lulu/chips-wrap", 0, 2));
        let mut in_tree = saved_row("a", "chips", "3h ago");
        in_tree.tree = Some(tree(None));
        let plain = saved_row("b", "plain", "1h ago");
        let rows = super::entries(workspace, &git, &[in_tree, plain], &[], None);
        let by = |title: &str| rows.iter().find(|row| row.title == title).unwrap();
        assert_eq!(by("plain").meta, "1h ago · main · 3 files changed");
        assert_eq!(by("plain").git, Some(status("main", 3, 0)));
        assert_eq!(
            by("chips").meta,
            "3h ago · lulu/chips-wrap · 2 commits ahead",
            "the worktree's own folder, not the workspace's"
        );
        assert_eq!(by("chips").git, Some(status("lulu/chips-wrap", 0, 2)));

        // The singular, the state in the place of the time, and dirty winning
        // over ahead.
        git.insert(workspace.to_path_buf(), status("main", 1, 4));
        let running = open(0, Some("b"), "plain", State::Running);
        let rows = super::entries(
            workspace,
            &git,
            &[saved_row("b", "plain", "1h ago")],
            &[running],
            None,
        );
        assert_eq!(rows[0].meta, "running · main · 1 file changed");
        git.insert(workspace.to_path_buf(), status("main", 0, 1));
        let unsaved = [open(0, None, "New", State::Idle)];
        assert_eq!(
            super::entries(workspace, &git, &[], &unsaved, None)[0].meta,
            "now · main · 1 commit ahead"
        );
        // Clean: the branch alone; unread, or not a repository: nothing added.
        git.insert(workspace.to_path_buf(), status("main", 0, 0));
        let old = [saved_row("c", "c", "5d ago")];
        assert_eq!(
            super::entries(workspace, &git, &old, &[], None)[0].meta,
            "5d ago · main"
        );
        let unread = super::entries(workspace, &GitMap::new(), &old, &[], None);
        assert_eq!((unread[0].meta.as_str(), &unread[0].git), ("5d ago", &None));
    }

    /// A mirror in Needs you and a row of the By time view are the same row
    /// again: they carry the git state and the words of the row they mirror.
    #[test]
    fn needs_you_and_by_time_rows_carry_the_git_state() {
        let workspace = Path::new("/w");
        let mut git = GitMap::new();
        git.insert(workspace.to_path_buf(), status("main", 2, 0));
        let rows = super::entries(
            workspace,
            &git,
            &[saved_row("a", "chips", "2h ago")],
            &[open(0, Some("a"), "chips", State::Done)],
            None,
        );
        let groups = [(0, "lulu", rows.as_slice())];
        let needs = needs_you(groups);
        assert_eq!(needs[0].1.git, Some(status("main", 2, 0)));
        assert_eq!(needs[0].1.meta, "done · main · 2 files changed");
        let days = by_time(groups, &HashSet::<Age>::new(), now(), Zone::Utc);
        let (_, row) = &days[0].rows[0];
        assert_eq!(row.git, Some(status("main", 2, 0)));
        assert_eq!(row.meta, "done · main · 2 files changed");
    }

    /// Needs you names the workspace in the row's `workspace`, and keeps the
    /// worktree and its branch in the meta; a row of the workspace's own list
    /// names none.
    #[test]
    fn needs_you_names_the_workspace_apart_from_the_meta_and_keeps_the_worktree() {
        let mut row = saved_row("a", "chips", "2h ago");
        row.tree = Some(tree(Some("lulu/chips")));
        let mut done = open(0, Some("a"), "chips", State::Done);
        done.tree = Some(tree(Some("lulu/chips")));
        let rows = entries(&[row], &[done], None);
        assert_eq!(rows[0].workspace, None);
        let needs = needs_you([(0, "lulu", rows.as_slice())]);
        assert_eq!(needs[0].1.meta, "done · lulu/chips");
        assert_eq!(needs[0].1.workspace.as_deref(), Some("lulu"));
        assert!(needs[0].1.tree.is_some());
        let plain = entries(
            &[saved_row("b", "plain", "1h ago")],
            &[open(0, Some("b"), "plain", State::Done)],
            None,
        );
        let needs = needs_you([(0, "lulu", plain.as_slice())]);
        assert_eq!(needs[0].1.meta, "done");
        assert_eq!(needs[0].1.workspace.as_deref(), Some("lulu"));
    }

    #[test]
    fn a_saved_session_shows_when_it_was_used_until_it_is_open_and_doing_something() {
        let saved = [
            saved_row("a", "first", "2h ago"),
            saved_row("b", "second", "yesterday"),
        ];
        let rows = entries(
            &saved,
            &[open(0, Some("b"), "second", State::Running)],
            Some(0),
        );
        let first = rows.iter().find(|row| row.title == "first").unwrap();
        assert_eq!(first.meta, "2h ago");
        assert_eq!(first.slot, None);
        assert!(!first.current);
        let second = rows.iter().find(|row| row.title == "second").unwrap();
        assert_eq!(second.meta, "running");
        assert_eq!(second.slot, Some(0));
        assert!(
            second.current,
            "the open session in front is the current one"
        );
    }

    #[test]
    fn an_open_session_not_saved_yet_is_as_new_as_it_is_under_its_first_message() {
        let saved = [saved_row("a", "first", "2h ago")];
        let rows = entries(
            &saved,
            &[
                open(0, None, "New session", State::Idle),
                open(1, None, "fix the bridge", State::Running),
            ],
            Some(0),
        );
        assert_eq!(titles(&rows), ["fix the bridge", "New session", "first"]);
        assert_eq!(rows[0].meta, "running");
        assert_eq!(
            rows[1].meta, "now",
            "a session with nothing to say is just now's"
        );
        assert!(rows[1].current && !rows[0].current);
    }

    #[test]
    fn a_session_saved_by_its_first_turn_is_one_row_not_two() {
        let saved = [saved_row("a", "say hello", "just now")];
        let rows = entries(
            &saved,
            &[open(0, Some("a"), "say hello", State::Done)],
            Some(0),
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].meta, "done");
        assert_eq!(rows[0].state, State::Done);
    }

    #[test]
    fn sessions_are_one_list_by_last_activity_open_or_saved() {
        let saved = [
            row("a", "oldest", "3h ago", "2026-10-20T08:00:00Z"),
            row("b", "newest", "1h ago", "2026-10-20T10:00:00Z"),
            row("c", "middle", "2h ago", "2026-10-20T09:00:00Z"),
        ];
        assert_eq!(
            titles(&entries(&saved, &[], None)),
            ["newest", "middle", "oldest"],
            "saved sessions, newest first, whatever order they come in"
        );
        // Clicked open and not written in: it keeps its place, in front or not.
        let opened = [open(0, Some("a"), "oldest", State::Idle)];
        assert_eq!(
            titles(&entries(&saved, &opened, Some(0))),
            ["newest", "middle", "oldest"],
            "opening a session moves no row"
        );
    }

    #[test]
    fn a_turn_started_or_a_question_asked_puts_a_session_on_top_of_its_workspace() {
        let saved = [
            row("a", "oldest", "3h ago", "2026-10-20T08:00:00Z"),
            row("b", "newest", "1h ago", "2026-10-20T10:00:00Z"),
        ];
        let mut running = open(0, Some("a"), "oldest", State::Running);
        running.active = Some(at("2026-10-20T10:30:00Z"));
        let rows = entries(&saved, &[running], Some(1));
        assert_eq!(titles(&rows), ["oldest", "newest"]);
        assert_eq!(rows[0].at, at("2026-10-20T10:30:00Z"));
        // An event older than the save does not pull the row down: the
        // newer of the two counts.
        let mut earlier = open(0, Some("b"), "newest", State::Idle);
        earlier.active = Some(at("2026-10-20T07:00:00Z"));
        let rows = entries(&saved, &[earlier], None);
        assert_eq!(titles(&rows), ["newest", "oldest"]);
        assert_eq!(rows[0].at, at("2026-10-20T10:00:00Z"));
    }

    #[test]
    fn a_tie_keeps_the_order_the_memory_capability_lists_them_in() {
        let saved = [
            saved_row("a", "listed first", "1h ago"),
            saved_row("b", "listed second", "1h ago"),
        ];
        assert_eq!(
            titles(&entries(&saved, &[], None)),
            ["listed first", "listed second"]
        );
    }

    fn many(count: usize) -> Vec<Entry> {
        let saved: Vec<SessionRow> = (0..count)
            .map(|n| {
                row(
                    &format!("s-{n}"),
                    &format!("Session {n}"),
                    "1h ago",
                    &format!("2026-10-20T{:02}:00:00Z", 23 - n),
                )
            })
            .collect();
        entries(&saved, &[], None)
    }

    #[test]
    fn the_newest_six_are_shown_and_the_fold_counts_the_rest() {
        let list = listing(many(10), false);
        assert_eq!(list.shown().len(), SHOWN);
        assert_eq!(list.shown()[0].title, "Session 0");
        assert_eq!(list.shown()[5].title, "Session 5");
        assert_eq!(list.hidden(), 4);
        assert!(list.can_fold());
        assert!(list.hides("s-6") && !list.hides("s-5") && !list.hides("nope"));

        let all = listing(many(10), true);
        assert_eq!(all.shown().len(), 10);
        assert_eq!(all.hidden(), 0);
        assert!(all.can_fold(), "open, it still offers `Show fewer`");
        assert!(!all.hides("s-9"));
    }

    #[test]
    fn six_sessions_or_fewer_have_no_fold() {
        for count in [0, 1, SHOWN] {
            let list = listing(many(count), false);
            assert_eq!(list.shown().len(), count);
            assert_eq!(list.hidden(), 0);
            assert!(!list.can_fold(), "{count} sessions");
        }
        assert!(listing(many(SHOWN + 1), false).can_fold());
    }

    fn group_entries(states: &[(&str, State, &str)]) -> Vec<Entry> {
        let saved: Vec<SessionRow> = states
            .iter()
            .map(|(title, _, saved)| row(title, title, "1h ago", saved))
            .collect();
        let opens: Vec<Open> = states
            .iter()
            .enumerate()
            .map(|(slot, (title, state, _))| open(slot, Some(title), title, *state))
            .collect();
        entries(&saved, &opens, None)
    }

    #[test]
    fn needs_you_mirrors_what_waits_across_workspaces_newest_first() {
        let lulu = group_entries(&[
            ("running", State::Running, "2026-10-20T12:00:00Z"),
            ("done", State::Done, "2026-10-20T09:00:00Z"),
            ("idle", State::Idle, "2026-10-20T11:00:00Z"),
        ]);
        let coco = group_entries(&[
            ("waiting", State::Waiting, "2026-10-20T10:00:00Z"),
            ("stopped", State::Stopped, "2026-10-20T08:00:00Z"),
        ]);
        let mirror = needs_you([
            (0, "lulu-coding-agent", lulu.as_slice()),
            (1, "coco-mcp", coco.as_slice()),
        ]);
        let seen: Vec<_> = mirror
            .iter()
            .map(|(at, entry)| {
                (
                    *at,
                    entry.title.as_str(),
                    entry.meta.as_str(),
                    entry.workspace.as_deref().unwrap_or_default(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (1, "waiting", "waiting on you", "coco-mcp"),
                (0, "done", "done", "lulu-coding-agent"),
                (1, "stopped", "stopped early", "coco-mcp"),
            ],
            "a running or idle session is not mirrored"
        );
        // A mirror: the rows keep their place and their own meta, and name no
        // workspace in their own list.
        assert_eq!(lulu[0].meta, "running");
        assert_eq!(coco[0].meta, "waiting on you");
        assert_eq!(coco[0].workspace, None);
        assert_eq!(mirror[0].1.id.as_deref(), Some("waiting"));
        assert_eq!(mirror[0].1.slot, coco[0].slot);
    }

    #[test]
    fn a_mirror_is_never_the_row_in_front() {
        let saved = [saved_row("a", "waits", "1h ago")];
        let rows = entries(
            &saved,
            &[open(0, Some("a"), "waits", State::Waiting)],
            Some(0),
        );
        assert!(
            rows[0].current,
            "in its workspace the session in front is current"
        );
        let mirror = needs_you([(0, "lulu", rows.as_slice())]);
        assert!(!mirror[0].1.current, "its mirror is not");
    }

    #[test]
    fn needs_you_lists_a_session_the_fold_hides_and_is_empty_with_nothing_waiting() {
        let mut states: Vec<(String, State, String)> = (0..8)
            .map(|n| {
                (
                    format!("s-{n}"),
                    State::Idle,
                    format!("2026-10-20T{:02}:00:00Z", 20 - n),
                )
            })
            .collect();
        let rows = |states: &[(String, State, String)]| {
            let borrowed: Vec<(&str, State, &str)> = states
                .iter()
                .map(|(title, state, saved)| (title.as_str(), *state, saved.as_str()))
                .collect();
            group_entries(&borrowed)
        };
        assert!(needs_you([(0, "lulu", rows(&states).as_slice())]).is_empty());
        states[7].1 = State::Waiting;
        let all = rows(&states);
        assert!(listing(all.clone(), false).hides("s-7"));
        let mirror = needs_you([(0, "lulu", all.as_slice())]);
        assert_eq!(mirror.len(), 1);
        assert_eq!(mirror[0].1.title, "s-7");
    }

    #[test]
    fn the_badge_counts_the_sessions_waiting_on_you_and_nothing_else() {
        let sessions = [
            open(0, Some("a"), "a", State::Waiting),
            open(1, Some("b"), "b", State::Running),
            open(2, Some("c"), "c", State::Waiting),
            open(3, Some("d"), "d", State::Stopped),
        ];
        assert_eq!(waiting(&sessions), 2);
        assert_eq!(waiting(&[]), 0);
    }

    fn archived_row(id: &str, saved: &str, when: &str, age: Age) -> SessionRow {
        SessionRow {
            id: id.to_string(),
            tree: None,
            title: format!("Session {id}"),
            when: when.to_string(),
            age,
            at: at(saved),
            pinned: None,
        }
    }

    #[test]
    fn the_archived_view_lists_every_workspace_by_time_under_the_day_groups() {
        let lulu = [
            archived_row("a", "2026-10-20T10:00:00Z", "2h ago", Age::Today),
            archived_row("b", "2026-10-10T10:00:00Z", "10 days ago", Age::Older),
        ];
        let coco = [
            archived_row("c", "2026-10-20T11:00:00Z", "1h ago", Age::Today),
            archived_row("d", "2026-10-19T09:00:00Z", "yesterday", Age::Yesterday),
        ];
        let view = archived([
            (0, "lulu-coding-agent", lulu.as_slice()),
            (1, "coco-mcp", coco.as_slice()),
        ]);
        let seen: Vec<_> = view
            .iter()
            .map(|(age, rows)| {
                (
                    age.heading(),
                    rows.iter()
                        .map(|row| {
                            (
                                row.id.as_str(),
                                row.group,
                                row.meta.as_str(),
                                row.workspace.as_str(),
                            )
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (
                    "Today",
                    vec![
                        ("c", 1, "1h ago", "coco-mcp"),
                        ("a", 0, "2h ago", "lulu-coding-agent")
                    ]
                ),
                ("Yesterday", vec![("d", 1, "yesterday", "coco-mcp")]),
                ("Older", vec![("b", 0, "10 days ago", "lulu-coding-agent")]),
            ],
            "newest first across workspaces; Last 7 days has nothing and is left out"
        );
    }

    #[test]
    fn nothing_archived_is_an_empty_view_and_a_row_without_a_time_has_an_empty_meta() {
        assert!(archived([(0, "lulu", [].as_slice())]).is_empty());
        let rows = [archived_row("a", "2026-10-20T10:00:00Z", "", Age::Today)];
        let view = archived([(0, "lulu", rows.as_slice())]);
        assert_eq!(view[0].1[0].meta, "");
        assert_eq!(view[0].1[0].workspace, "lulu");
    }

    #[test]
    fn a_tie_in_the_archived_view_keeps_the_order_of_the_workspaces() {
        let one = [archived_row(
            "a",
            "2026-10-20T10:00:00Z",
            "2h ago",
            Age::Today,
        )];
        let two = [archived_row(
            "b",
            "2026-10-20T10:00:00Z",
            "2h ago",
            Age::Today,
        )];
        let view = archived([(0, "one", one.as_slice()), (1, "two", two.as_slice())]);
        let ids: Vec<_> = view[0].1.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
    }

    #[test]
    fn archive_all_done_takes_the_saved_sessions_that_are_not_in_use() {
        let rows = group_entries(&[
            ("running", State::Running, "2026-10-20T12:00:00Z"),
            ("waiting", State::Waiting, "2026-10-20T11:00:00Z"),
            ("done", State::Done, "2026-10-20T10:00:00Z"),
            ("stopped", State::Stopped, "2026-10-20T09:00:00Z"),
            ("idle", State::Idle, "2026-10-20T08:00:00Z"),
        ]);
        let titles: Vec<_> = archivable(&rows)
            .into_iter()
            .map(|entry| entry.title.as_str())
            .collect();
        assert_eq!(titles, ["done", "stopped", "idle"]);
        // A session with nothing said yet has nothing on disk to put away.
        let unsaved = entries(&[], &[open(0, None, "New session", State::Idle)], Some(0));
        assert!(archivable(&unsaved).is_empty());
    }

    #[test]
    fn a_read_issued_before_a_change_is_dropped_whenever_it_lands() {
        let mut fence = Fence::default();
        // A read is in flight when a session is archived.
        let early = fence.issue();
        let during = fence.issue();
        fence.settle();
        // The read the change asks for is issued after it.
        let after = fence.issue();
        // They land in any order: the later one first, then the stale ones.
        assert!(fence.admits(after));
        assert!(!fence.admits(early), "issued before the change");
        assert!(!fence.admits(during), "issued while it was being made");
        // Reads with no change between them are all current.
        let (first, second) = (fence.issue(), fence.issue());
        assert!(fence.admits(first) && fence.admits(second));
        fence.settle();
        assert!(!fence.admits(second));
        assert!(fence.admits(fence.issued + 1));
    }

    #[test]
    fn of_two_reads_of_a_list_the_older_landing_last_is_dropped() {
        let mut fence = Fence::default();
        let (here, there) = (Path::new("/w/a"), Path::new("/w/b"));
        let (older, newer) = (fence.issue(), fence.issue());
        assert!(fence.lands(newer, here, false));
        assert!(
            !fence.lands(older, here, false),
            "the newer one landed first"
        );
        // Another list, or the archived one of the same folder, is apart.
        assert!(fence.lands(older, there, false));
        assert!(fence.lands(older, here, true));
        // In order, both land; a change still drops what was issued before it.
        let (first, second) = (fence.issue(), fence.issue());
        assert!(fence.lands(first, here, false) && fence.lands(second, here, false));
        let before = fence.issue();
        fence.settle();
        assert!(!fence.lands(before, there, false));
    }

    #[test]
    fn a_turn_that_runs_or_waits_is_in_use_and_nothing_else_is() {
        for (state, busy) in [
            (State::Idle, false),
            (State::Running, true),
            (State::Waiting, true),
            (State::Stopped, false),
            (State::Done, false),
        ] {
            assert_eq!(state.busy(), busy, "{state:?}");
        }
        assert_eq!(View::default(), View::Workspaces);
        assert_eq!(
            [View::Workspaces, View::Time, View::Archived].map(View::words),
            ["By project", "By time", "Archived"]
        );
    }

    /// The moment the By time tests look at the lists: noon on the day the rest
    /// of the tests read.
    fn now() -> DateTime<Utc> {
        at("2026-10-20T12:00:00Z")
    }

    /// A saved row saved at `saved`, which says `when` it was used.
    fn dated(id: &str, when: &str, saved: &str) -> SessionRow {
        row(id, id, when, saved)
    }

    fn by_time_of(groups: &[(usize, &str, &[Entry])]) -> Vec<Day> {
        by_time(groups.iter().copied(), &HashSet::new(), now(), Zone::Utc)
    }

    fn day_titles(day: &Day) -> Vec<&str> {
        day.rows
            .iter()
            .map(|(_, entry)| entry.title.as_str())
            .collect()
    }

    #[test]
    fn by_time_lists_every_workspaces_rows_under_the_day_groups_newest_first() {
        let lulu = entries(
            &[
                dated("l-today", "2h ago", "2026-10-20T10:00:00Z"),
                dated("l-old", "30d ago", "2026-09-20T10:00:00Z"),
            ],
            &[],
            None,
        );
        let coco = entries(
            &[
                dated("c-today", "1h ago", "2026-10-20T11:00:00Z"),
                dated("c-week", "3d ago", "2026-10-17T10:00:00Z"),
            ],
            &[],
            None,
        );
        let days = by_time_of(&[(0, "lulu", &lulu), (1, "coco", &coco)]);
        // Yesterday has nothing in it, so it is not a group.
        assert_eq!(
            days.iter().map(|day| day.age).collect::<Vec<_>>(),
            [Age::Today, Age::Week, Age::Older]
        );
        assert_eq!(day_titles(&days[0]), ["c-today", "l-today"], "newest first");
        assert_eq!(days[0].rows[0].0, 1, "each row knows its workspace");
        assert_eq!(days[0].rows[1].0, 0);
        assert_eq!(day_titles(&days[1]), ["c-week"]);
        assert_eq!(day_titles(&days[2]), ["l-old"]);
    }

    #[test]
    fn a_by_time_row_names_its_workspace_apart_from_its_tooltip_words() {
        let lulu = entries(
            &[
                dated("idle", "2h ago", "2026-10-20T10:00:00Z"),
                dated("busy", "5h ago", "2026-10-20T07:00:00Z"),
                dated("old", "20d ago", "2026-09-30T10:00:00Z"),
                dated("yesterday", "26h ago", "2026-10-19T10:00:00Z"),
            ],
            &[open(0, Some("busy"), "busy", State::Running)],
            None,
        );
        let days = by_time_of(&[(0, "lulu", &lulu)]);
        let rows: Vec<(&str, Option<&str>)> = days
            .iter()
            .flat_map(|day| {
                day.rows
                    .iter()
                    .map(|(_, entry)| (entry.meta.as_str(), entry.workspace.as_deref()))
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("2h ago", Some("lulu")),
                ("running", Some("lulu")),
                ("26h ago", Some("lulu")),
                ("20d ago", Some("lulu")),
            ]
        );
        // The rows of the workspaces' own lists are untouched.
        assert_eq!(lulu[0].meta, "2h ago");
        assert_eq!(lulu[0].workspace, None);
    }

    #[test]
    fn a_row_is_in_the_day_its_activity_falls_in_as_of_now_not_as_of_when_it_was_read() {
        let rows = entries(
            &[dated("late", "12m ago", "2026-10-20T23:50:00Z")],
            &[],
            None,
        );
        let at = |now: &str| {
            by_time(
                [(0, "lulu", rows.as_slice())],
                &HashSet::<Age>::new(),
                at(now),
                Zone::Utc,
            )[0]
            .age
        };
        // Saved at 23:50: today until midnight, yesterday's at 00:10.
        assert_eq!(at("2026-10-20T23:59:00Z"), Age::Today);
        assert_eq!(at("2026-10-21T00:10:00Z"), Age::Yesterday);
        assert_eq!(at("2026-10-22T00:10:00Z"), Age::Week);
        assert_eq!(at("2026-10-29T00:10:00Z"), Age::Older);
        // A time ahead of now (a clock that moved back) is today's.
        assert_eq!(at("2026-10-20T10:00:00Z"), Age::Today);
    }

    #[test]
    fn a_waiting_session_that_began_yesterday_is_yesterdays_and_one_not_saved_yet_is_todays() {
        let saved = [dated("a", "5d ago", "2026-10-15T10:00:00Z")];
        let mut waiting = open(0, Some("a"), "a", State::Waiting);
        // The question arrived at 23:50 the night before.
        waiting.active = Some(at("2026-10-19T23:50:00Z"));
        let rows = entries(&saved, &[waiting], None);
        let days = by_time_of(&[(0, "lulu", &rows)]);
        assert_eq!(days[0].age, Age::Yesterday, "{days:?}");
        assert_eq!(days[0].rows[0].1.meta, "waiting on you");
        assert_eq!(days[0].rows[0].1.workspace.as_deref(), Some("lulu"));
        // Clicked open and left alone it keeps its day.
        let still = entries(&saved, &[open(0, Some("a"), "a", State::Idle)], None);
        assert_eq!(by_time_of(&[(0, "lulu", &still)])[0].age, Age::Week);
        // One not saved yet is as new as it is: its time is ahead of now.
        let fresh = entries(&[], &[open(0, None, "New session", State::Idle)], Some(0));
        let days = by_time_of(&[(0, "lulu", &fresh)]);
        assert_eq!(days[0].age, Age::Today);
        assert_eq!(days[0].rows[0].1.meta, "now");
        assert_eq!(days[0].rows[0].1.workspace.as_deref(), Some("lulu"));
    }

    #[test]
    fn each_day_group_folds_at_six_on_its_own() {
        let today: Vec<SessionRow> = (0..9)
            .map(|n| {
                dated(
                    &format!("t-{n}"),
                    "1h ago",
                    &format!("2026-10-20T{:02}:00:00Z", 11 - n),
                )
            })
            .collect();
        let older: Vec<SessionRow> = (0..3)
            .map(|n| {
                dated(
                    &format!("o-{n}"),
                    "30d ago",
                    &format!("2026-09-20T{:02}:00:00Z", 20 - n),
                )
            })
            .collect();
        let rows = entries(&[today, older].concat(), &[], None);
        let days = by_time_of(&[(0, "lulu", &rows)]);
        assert_eq!(days[0].shown().len(), SHOWN);
        assert_eq!(days[0].hidden(), 3);
        assert!(days[0].can_fold());
        assert!(days[0].hides("t-6") && !days[0].hides("t-5"));
        assert!(
            !days[1].can_fold() && days[1].hidden() == 0,
            "three are few"
        );
        // Opening one group's fold leaves the other as it was.
        let days = by_time(
            [(0, "lulu", rows.as_slice())],
            &HashSet::from([Age::Today]),
            now(),
            Zone::Utc,
        );
        assert_eq!(days[0].shown().len(), 9);
        assert_eq!(days[0].hidden(), 0);
        assert!(days[0].can_fold(), "open, it still offers `Show fewer`");
        assert!(!days[0].hides("t-8"));
    }

    #[test]
    fn needs_you_is_still_the_state_rows_with_the_workspace_and_by_time_does_not_move_them() {
        let lulu = group_entries(&[
            ("waiting", State::Waiting, "2026-10-20T09:00:00Z"),
            ("idle", State::Idle, "2026-10-20T10:00:00Z"),
        ]);
        let needs = needs_you([(0, "lulu", lulu.as_slice())]);
        let days = by_time_of(&[(0, "lulu", &lulu)]);
        // The mirror is a mirror: the waiting row is in its day group too.
        assert_eq!(needs.len(), 1);
        assert_eq!(day_titles(&days[0]), ["idle", "waiting"]);
        assert_eq!(days[0].rows[1].1.meta, "waiting on you");
        assert_eq!(days[0].rows[1].1.workspace.as_deref(), Some("lulu"));
    }

    #[test]
    fn the_grouping_is_a_view_and_the_archived_view_is_none() {
        assert_eq!(GroupBy::default(), GroupBy::Workspace);
        for by in [GroupBy::Workspace, GroupBy::Time] {
            assert_eq!(View::of(by).group_by(), Some(by));
        }
        assert_eq!(View::Archived.group_by(), None);
    }

    #[test]
    fn a_group_is_named_by_its_folder_and_found_by_the_folder_it_resolves_to() {
        let here = tempfile::tempdir().unwrap();
        let folder = here.path().join("lulu-coding-agent");
        std::fs::create_dir(&folder).unwrap();
        let source = here.path().join("lib");
        std::fs::create_dir(&source).unwrap();
        let groups = [Group::new(folder.clone(), &agent::Config::default())];
        assert_eq!(groups[0].name, "lulu-coding-agent");
        let named = agent::Config {
            projects: vec![agent::config::ProjectConfig {
                name: "lulu".to_string(),
                folders: vec![folder.clone(), source],
                guides: None,
            }],
            ..agent::Config::default()
        };
        assert_eq!(
            Group::new(folder.clone(), &named).name,
            "lulu",
            "a project's primary is named by the project"
        );
        assert_eq!(
            project_name(&named, here.path()),
            here.path().file_name().unwrap().to_string_lossy(),
            "a source is named by its folder"
        );
        assert_eq!(position(&groups, &folder), Some(0));
        assert_eq!(
            position(&groups, &folder.join("..").join("lulu-coding-agent")),
            Some(0)
        );
        assert_eq!(position(&groups, here.path()), None);
    }

    fn pinned_row(id: &str, saved: &str, pin: Option<u64>) -> SessionRow {
        SessionRow {
            pinned: pin,
            ..row(id, id, "", saved)
        }
    }

    /// Pinned lists the pinned rows of every workspace in pin order, not by
    /// activity, naming their workspace; the row in front keeps its bar
    /// there, and the workspace's list and the By time view leave the pins
    /// out (the rail still has the open ones).
    #[test]
    fn a_pinned_session_moves_to_pinned_in_pin_order() {
        let lulu_rows = [
            pinned_row("new", "2026-10-20T11:00:00Z", Some(3)),
            pinned_row("plain", "2026-10-20T10:30:00Z", None),
            pinned_row("old", "2026-10-01T10:00:00Z", Some(1)),
        ];
        let coco_rows = [pinned_row("mid", "2026-10-20T09:00:00Z", Some(2))];
        let open = [Open {
            slot: 0,
            ..open(0, Some("new"), "new", State::Waiting)
        }];
        let lulu = super::entries(
            Path::new("/w/lulu"),
            &GitMap::new(),
            &lulu_rows,
            &open,
            Some(0),
        );
        let coco = super::entries(
            Path::new("/w/coco"),
            &GitMap::new(),
            &coco_rows,
            &[],
            Some(0),
        );
        let moved = pinned([(0, "lulu", lulu.as_slice()), (1, "coco", coco.as_slice())]);
        let ids: Vec<(usize, &str)> = moved
            .iter()
            .map(|(at, entry)| (*at, entry.id.as_deref().unwrap()))
            .collect();
        assert_eq!(ids, [(0, "old"), (1, "mid"), (0, "new")]);
        assert!(moved[2].1.current, "the session in front is marked here");
        assert_eq!(moved[1].1.workspace.as_deref(), Some("coco"));
        assert_eq!(moved[2].1.state, State::Waiting, "the row keeps its state");

        let list = listing(lulu.clone(), false);
        assert_eq!(titles(&list.entries), ["plain"], "the pins left the list");
        assert_eq!(titles(&list.pinned), ["new", "old"]);
        assert_eq!(titles(&list.by_activity()), ["new", "plain", "old"]);
        assert!(!list.hides("old"));
        let days = by_time(
            [(0, "lulu", lulu.as_slice()), (1, "coco", coco.as_slice())],
            &HashSet::new(),
            at("2026-10-20T12:00:00Z"),
            Zone::Utc,
        );
        let in_days: Vec<&str> = days
            .iter()
            .flat_map(|day| day.rows.iter().map(|(_, entry)| entry.title.as_str()))
            .collect();
        assert_eq!(in_days, ["plain"]);
        assert!(pinned([(0, "lulu", &lulu[1..2])]).is_empty());
    }
}
