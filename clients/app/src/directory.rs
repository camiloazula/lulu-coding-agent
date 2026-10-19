//! What the sidebar lists (`app.md` §7, §13), without a window: each open
//! workspace as a group, its sessions under it with the state of the ones
//! that are open, and what the dock badge counts.
//!
//! A session is the memory capability's; the rows here are its saved ones
//! (newest first, [`SessionRow`]) joined with the sessions the app has open,
//! each of which is an agent with a state of its own. A workspace lists its
//! open sessions first, then the newest saved ones under the headings of
//! [`Age`] ([`listing`]).

use std::path::{Path, PathBuf};

use crate::sessions::{Age, SessionRow};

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
}

/// `path` as the file system names it (symbolic links and `..` resolved), or as
/// given if it cannot be. It asks the file system, so it is called once when a
/// folder is first met, never while drawing.
#[must_use]
pub fn resolve(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// A workspace in the sidebar: a folder, and the branch it is on now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub path: PathBuf,
    /// The folder resolved, read once: what two spellings of it are compared
    /// by.
    pub key: PathBuf,
    /// The git branch, as the workspace-context capability reads it each
    /// request; `None` outside a repository.
    pub branch: Option<String>,
    /// Its saved sessions, newest first.
    pub saved: Vec<SessionRow>,
    /// Show all (`Show all (N)`) was chosen: every saved session is listed,
    /// not the newest [`SAVED_SHOWN`]. Kept between launches.
    pub show_all: bool,
}

impl Group {
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self {
            key: resolve(&path),
            path,
            branch: None,
            saved: Vec::new(),
            show_all: false,
        }
    }

    /// The folder's name, for the group's header.
    #[must_use]
    pub fn name(&self) -> String {
        self.path.file_name().map_or_else(
            || self.path.to_string_lossy().into_owned(),
            |name| name.to_string_lossy().into_owned(),
        )
    }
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
    /// Where the ring stands (`Workspace::ring`): `0` unless a turn runs.
    pub ring: u32,
    /// Turns that finished since you last looked at it.
    pub unread: u32,
}

/// One row of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The id it is saved under; `None` for a session not saved yet.
    pub id: Option<String>,
    /// Which open session it is, when it is open.
    pub slot: Option<usize>,
    pub title: String,
    /// What is beside the title: its state in words, else when it was last
    /// used.
    pub meta: String,
    pub state: State,
    /// Where the ring stands, for a session that runs.
    pub ring: u32,
    /// The session in front.
    pub current: bool,
    /// The group of days it was last used in; an unsaved session is today's.
    pub age: Age,
}

/// The rows of one workspace: the open sessions that are not saved yet first
/// (the newest on top), then the saved ones in the order the memory
/// capability lists them, each with its agent's state when it is open.
#[must_use]
pub fn entries(saved: &[SessionRow], open: &[Open], front: Option<usize>) -> Vec<Entry> {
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
        .map(|open| Entry {
            id: open.id.clone(),
            slot: Some(open.slot),
            title: open.title.clone(),
            meta: open
                .state
                .words()
                .map_or_else(|| "now".to_string(), str::to_string),
            state: open.state,
            ring: open.ring,
            current: front == Some(open.slot),
            age: Age::Today,
        });
    let listed = saved.iter().map(|row| {
        let open = is_open(row);
        let state = open.map_or(State::Idle, |open| open.state);
        Entry {
            id: Some(row.id.clone()),
            slot: open.map(|open| open.slot),
            title: row.title.clone(),
            meta: state
                .words()
                .map_or_else(|| row.when.clone(), str::to_string),
            state,
            ring: open.map_or(0, |open| open.ring),
            current: open.is_some_and(|open| front == Some(open.slot)),
            age: row.age,
        }
    });
    unsaved.chain(listed).collect()
}

/// How many saved sessions a workspace lists before `Show all`.
pub const SAVED_SHOWN: usize = 8;

/// A group of saved sessions under its heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub age: Age,
    pub entries: Vec<Entry>,
}

/// What one workspace lists (`app.md` §7): its open sessions first, always,
/// then its saved sessions that are not open under the headings of [`Age`],
/// the newest [`SAVED_SHOWN`] of them unless all were asked for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Listing {
    pub open: Vec<Entry>,
    pub saved: Vec<Span>,
    /// How many saved sessions the workspace has that are not open: what
    /// `Show all (N)` counts.
    pub total: usize,
    /// All of them are listed (not only the newest few).
    pub all: bool,
}

impl Listing {
    /// Whether the list has more saved sessions than it starts with: the
    /// row that shows the rest, or fewer, is there.
    #[must_use]
    pub const fn can_widen(&self) -> bool {
        self.total > SAVED_SHOWN
    }

    /// Every row in the order it is drawn.
    pub fn rows(&self) -> impl Iterator<Item = &Entry> {
        self.open
            .iter()
            .chain(self.saved.iter().flat_map(|group| group.entries.iter()))
    }
}

/// The listing of one workspace: `saved` newest first, `open` its open
/// sessions, `order` what you arranged by dragging. The newest saved
/// sessions are chosen by when they were used, not by the order you left
/// them in; the order holds inside the open sessions and inside each group of
/// days.
#[must_use]
pub fn listing(
    saved: &[SessionRow],
    open: &[Open],
    front: Option<usize>,
    order: &[String],
    all: bool,
) -> Listing {
    let (open_rows, saved_rows): (Vec<Entry>, Vec<Entry>) = entries(saved, open, front)
        .into_iter()
        .partition(|entry| entry.slot.is_some());
    let total = saved_rows.len();
    let shown = if all { total } else { total.min(SAVED_SHOWN) };
    let mut groups: Vec<Span> = Age::ALL
        .into_iter()
        .map(|age| Span {
            age,
            entries: Vec::new(),
        })
        .collect();
    for entry in saved_rows.into_iter().take(shown) {
        if let Some(group) = groups.iter_mut().find(|group| group.age == entry.age) {
            group.entries.push(entry);
        }
    }
    Listing {
        open: arrange(open_rows, order),
        saved: groups
            .into_iter()
            .filter(|group| !group.entries.is_empty())
            .map(|group| Span {
                age: group.age,
                entries: arrange(group.entries, order),
            })
            .collect(),
        total,
        all,
    }
}

/// The most ids the sidebar keeps an order for.
const ORDER_KEPT: usize = 500;

/// `entries` in the order you arranged: the sessions in `order` after the
/// ones that are not (a session started since, or never moved, stays newest
/// first on top), and those in the order `order` lists them. A session not
/// saved yet has no id and is never in it.
#[must_use]
pub fn arrange(entries: Vec<Entry>, order: &[String]) -> Vec<Entry> {
    let place = |entry: &Entry| {
        entry
            .id
            .as_deref()
            .and_then(|id| order.iter().position(|kept| kept == id))
    };
    let (mut arranged, fresh): (Vec<_>, Vec<_>) = entries
        .into_iter()
        .partition(|entry| place(entry).is_some());
    arranged.sort_by_key(place);
    fresh.into_iter().chain(arranged).collect()
}

/// `ids` with `moving` taken out and put in front of `before`, or last when
/// `before` is `None` or not there.
#[must_use]
pub fn moved(ids: &[String], moving: &str, before: Option<&str>) -> Vec<String> {
    if before == Some(moving) {
        return ids.to_vec();
    }
    let mut out: Vec<String> = ids.iter().filter(|id| *id != moving).cloned().collect();
    let at = before
        .and_then(|before| out.iter().position(|id| id == before))
        .unwrap_or(out.len());
    out.insert(at, moving.to_string());
    out
}

/// `order` with the ids of one workspace (`group`, in their new order)
/// replacing the ones it had of it, and the oldest dropped past
/// [`ORDER_KEPT`].
#[must_use]
pub fn ordered(order: &[String], group: &[String]) -> Vec<String> {
    let mut out: Vec<String> = order
        .iter()
        .filter(|id| !group.contains(id))
        .cloned()
        .chain(group.iter().cloned())
        .collect();
    let extra = out.len().saturating_sub(ORDER_KEPT);
    out.drain(..extra);
    out
}

/// Turns that finished unseen in a workspace's open sessions: what its
/// header counts.
#[must_use]
pub fn unread(open: &[Open]) -> u32 {
    open.iter().map(|open| open.unread).sum()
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

    fn row(id: &str, title: &str, when: &str) -> SessionRow {
        SessionRow {
            id: id.to_string(),
            title: title.to_string(),
            when: when.to_string(),
            age: Age::Today,
        }
    }

    fn open(slot: usize, id: Option<&str>, title: &str, state: State) -> Open {
        Open {
            slot,
            id: id.map(str::to_string),
            title: title.to_string(),
            state,
            ring: 0,
            unread: 0,
        }
    }

    #[test]
    fn a_saved_session_shows_when_it_was_used_until_it_is_open_and_doing_something() {
        let saved = [row("a", "first", "2h ago"), row("b", "second", "yesterday")];
        let rows = entries(
            &saved,
            &[open(0, Some("b"), "second", State::Running)],
            Some(0),
        );
        assert_eq!(rows[0].meta, "2h ago");
        assert_eq!(rows[0].slot, None);
        assert!(!rows[0].current);
        assert_eq!(rows[1].meta, "running");
        assert_eq!(rows[1].slot, Some(0));
        assert!(
            rows[1].current,
            "the open session in front is the current one"
        );
    }

    #[test]
    fn an_open_session_not_saved_yet_comes_first_under_its_first_message() {
        let saved = [row("a", "first", "2h ago")];
        let rows = entries(
            &saved,
            &[
                open(0, None, "New session", State::Idle),
                open(1, None, "fix the bridge", State::Running),
            ],
            Some(0),
        );
        let titles: Vec<_> = rows.iter().map(|row| row.title.as_str()).collect();
        assert_eq!(titles, ["fix the bridge", "New session", "first"]);
        assert_eq!(rows[0].meta, "running");
        assert_eq!(
            rows[1].meta, "now",
            "a session with nothing to say is just now's"
        );
        assert!(rows[1].current && !rows[0].current);
    }

    #[test]
    fn a_running_sessions_row_carries_where_its_ring_stands() {
        let saved = [row("a", "first", "2h ago"), row("b", "second", "now")];
        let mut running = open(0, Some("b"), "second", State::Running);
        running.ring = 5;
        let mut not_saved = open(1, None, "third", State::Running);
        not_saved.ring = 2;
        let rows = entries(&saved, &[running, not_saved], None);
        let rings: Vec<_> = rows
            .iter()
            .map(|row| (row.title.as_str(), row.ring))
            .collect();
        assert_eq!(rings, [("third", 2), ("first", 0), ("second", 5)]);
    }

    #[test]
    fn a_session_saved_by_its_first_turn_is_one_row_not_two() {
        let saved = [row("a", "say hello", "just now")];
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

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|id| (*id).to_string()).collect()
    }

    fn listed(order: &[&str]) -> Vec<Entry> {
        let saved: Vec<SessionRow> = ["a", "b", "c", "d"]
            .iter()
            .map(|id| row(id, id, "1h ago"))
            .collect();
        let mut rows = entries(&saved, &[open(0, None, "new", State::Idle)], None);
        rows = arrange(rows, &ids(order));
        rows
    }

    fn titles(rows: &[Entry]) -> Vec<&str> {
        rows.iter().map(|row| row.title.as_str()).collect()
    }

    #[test]
    fn the_order_you_arranged_holds_and_what_is_new_stays_on_top() {
        assert_eq!(
            titles(&listed(&[])),
            ["new", "a", "b", "c", "d"],
            "nothing arranged: newest first"
        );
        assert_eq!(
            titles(&listed(&["c", "a", "b", "d"])),
            ["new", "c", "a", "b", "d"],
            "a session not saved yet has no id and is never arranged"
        );
        // A session saved since the order was kept (`d`) is new, so it sits
        // on top of the arranged ones; an id that is gone is skipped.
        assert_eq!(
            titles(&listed(&["gone", "c", "a", "b"])),
            ["new", "d", "c", "a", "b"]
        );
    }

    #[test]
    fn a_session_moves_in_front_of_another_or_to_the_end() {
        let list = ids(&["a", "b", "c", "d"]);
        assert_eq!(moved(&list, "c", Some("a")), ids(&["c", "a", "b", "d"]));
        assert_eq!(moved(&list, "a", Some("d")), ids(&["b", "c", "a", "d"]));
        assert_eq!(moved(&list, "a", None), ids(&["b", "c", "d", "a"]));
        assert_eq!(moved(&list, "b", Some("b")), list, "onto itself: no move");
        assert_eq!(moved(&list, "b", Some("zz")), ids(&["a", "c", "d", "b"]));
    }

    #[test]
    fn one_workspaces_order_replaces_its_ids_and_leaves_the_others() {
        let kept = ids(&["x", "a", "y", "b"]);
        assert_eq!(
            ordered(&kept, &ids(&["b", "a"])),
            ids(&["x", "y", "b", "a"])
        );
        let many: Vec<String> = (0..ORDER_KEPT + 3).map(|n| n.to_string()).collect();
        let cut = ordered(&many, &[]);
        assert_eq!(cut.len(), ORDER_KEPT);
        assert_eq!(cut[0], "3", "the oldest go first");
    }

    #[test]
    fn a_workspace_counts_the_turns_that_finished_unseen_in_its_sessions() {
        let mut one = open(0, Some("a"), "a", State::Done);
        one.unread = 2;
        let mut two = open(1, Some("b"), "b", State::Done);
        two.unread = 1;
        assert_eq!(unread(&[one, two, open(2, None, "c", State::Idle)]), 3);
        assert_eq!(unread(&[]), 0);
    }

    #[test]
    fn a_group_is_named_by_its_folder_and_found_by_the_folder_it_resolves_to() {
        let here = tempfile::tempdir().unwrap();
        let folder = here.path().join("lulu-coding-agent");
        std::fs::create_dir(&folder).unwrap();
        let groups = [Group::new(folder.clone())];
        assert_eq!(groups[0].name(), "lulu-coding-agent");
        assert_eq!(position(&groups, &folder), Some(0));
        assert_eq!(
            position(&groups, &folder.join("..").join("lulu-coding-agent")),
            Some(0)
        );
        assert_eq!(position(&groups, here.path()), None);
    }
}
