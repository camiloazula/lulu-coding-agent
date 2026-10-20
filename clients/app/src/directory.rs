//! What the sidebar lists (`app.md` §7, §13), without a window: each open
//! workspace as a group, its sessions under it with the state of the ones
//! that are open, the section above them that gathers what waits on you, and
//! what the dock badge counts.
//!
//! A session is the memory capability's; the rows here are its saved ones
//! ([`SessionRow`]) joined with the sessions the app has open, each of which
//! is an agent with a state of its own. A workspace lists its sessions in one
//! list by last activity, open or only saved ([`entries`]), the newest few
//! shown and the rest behind a fold ([`listing`]); [`needs_you`] mirrors, across
//! every workspace, the rows that wait on you. The archived sessions are not
//! in those lists: [`archived`] lists them alone, by time across workspaces,
//! for the Archived view ([`View`]).

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};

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
    /// Its saved sessions that are not archived, newest first.
    pub saved: Vec<SessionRow>,
    /// Its archived sessions, newest first: the Archived view's rows.
    pub archived: Vec<SessionRow>,
    /// The fold is open (`▾ Show fewer`): every session is listed, not the
    /// newest [`SHOWN`]. Not kept between launches.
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
            archived: Vec::new(),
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
    /// When its agent last did something that is yours to see: a turn
    /// started, a question arrived. `None` for a session only clicked open
    /// (it keeps its place), and for one not saved yet, which is as new as the
    /// moment it was made.
    pub active: Option<DateTime<Utc>>,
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
    /// Its last activity: the newer of when it was saved and when its agent
    /// last did something. What the rows are ordered by.
    pub at: DateTime<Utc>,
}

/// The rows of one workspace in one list, newest activity first (`app.md` §7):
/// its saved sessions, each with its agent's state when it is open, and the
/// open sessions that are not saved yet, which are as new as they are. A
/// session clicked open and not written in keeps its place; a tie keeps the
/// order the memory capability lists them in, the unsaved first.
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
            at: open.active.unwrap_or(DateTime::<Utc>::MAX_UTC),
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
            at: open
                .and_then(|open| open.active)
                .map_or(row.at, |active| active.max(row.at)),
        }
    });
    let mut rows: Vec<Entry> = unsaved.chain(listed).collect();
    rows.sort_by_key(|entry| std::cmp::Reverse(entry.at));
    rows
}

/// How many sessions a workspace lists before `▸ N more`.
pub const SHOWN: usize = 6;

/// What one workspace lists (`app.md` §7): its sessions in one list, the
/// newest [`SHOWN`] of them unless the fold is open.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Listing {
    /// Every session of the workspace, newest activity first.
    pub entries: Vec<Entry>,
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
}

/// The listing of one workspace from its `entries`.
#[must_use]
pub fn listing(entries: Vec<Entry>, all: bool) -> Listing {
    Listing { entries, all }
}

/// The Needs you section (`app.md` §7): across every workspace, a mirror of
/// the rows whose state is `waiting on you`, `stopped early` or `done`,
/// newest activity first, each as `(its workspace, the row)` with the
/// workspace's name after the state in its meta (`waiting on you · coco-mcp`).
/// The rows stay in their workspaces too, folded or not. `groups` gives each
/// workspace's place, name and every row.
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
                    mirror.meta = format!("{} · {name}", entry.state.words().unwrap_or_default());
                    (at, mirror)
                })
        })
        .collect();
    rows.sort_by_key(|(_, entry)| std::cmp::Reverse(entry.at));
    rows
}

/// Which list the sidebar's column shows (`app.md` §7): the workspaces with
/// their sessions, or the archived sessions alone. Not kept between launches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum View {
    /// Needs you, then each workspace's sessions.
    #[default]
    Workspaces,
    /// The archived sessions of the open workspaces, by time.
    Archived,
}

impl View {
    /// The words of the view in the view menu, the View menu and the palette.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Workspaces => "By workspace",
            Self::Archived => "Archived",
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
#[derive(Debug, Default)]
pub struct Fence {
    issued: u64,
    settled: u64,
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
}

/// A row of the Archived view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchivedRow {
    /// The workspace it was archived from, by its place in the sidebar.
    pub group: usize,
    pub id: String,
    pub title: String,
    /// When it was last used, then its workspace: `2h ago · coco-mcp`.
    pub meta: String,
    /// When it was saved: what the rows are ordered by.
    pub at: DateTime<Utc>,
}

/// The Archived view (`app.md` §7): the archived sessions of every open
/// workspace in one list by time, newest first, under the day groups of
/// [`Age`] (a group with nothing in it is left out), each row's meta its time
/// and its workspace. `groups` gives each workspace's place, name and archived
/// rows. A tie keeps the order of the workspaces, then of their rows.
#[must_use]
pub fn archived<'a>(
    groups: impl IntoIterator<Item = (usize, &'a str, &'a [SessionRow])>,
) -> Vec<(Age, Vec<ArchivedRow>)> {
    let mut rows: Vec<(Age, ArchivedRow)> = groups
        .into_iter()
        .flat_map(|(group, name, rows)| {
            rows.iter().map(move |row| {
                let meta = if row.when.is_empty() {
                    name.to_string()
                } else {
                    format!("{} · {name}", row.when)
                };
                (
                    row.age,
                    ArchivedRow {
                        group,
                        id: row.id.clone(),
                        title: row.title.clone(),
                        meta,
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

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text).unwrap().to_utc()
    }

    fn row(id: &str, title: &str, when: &str, saved: &str) -> SessionRow {
        SessionRow {
            id: id.to_string(),
            title: title.to_string(),
            when: when.to_string(),
            age: Age::Today,
            at: at(saved),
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
            ring: 0,
            active: None,
        }
    }

    fn titles(rows: &[Entry]) -> Vec<&str> {
        rows.iter().map(|row| row.title.as_str()).collect()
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
    fn a_running_sessions_row_carries_where_its_ring_stands() {
        let saved = [
            saved_row("a", "first", "2h ago"),
            saved_row("b", "second", "now"),
        ];
        let mut running = open(0, Some("b"), "second", State::Running);
        running.ring = 5;
        let mut not_saved = open(1, None, "third", State::Running);
        not_saved.ring = 2;
        let rows = entries(&saved, &[running, not_saved], None);
        let mut rings: Vec<_> = rows
            .iter()
            .map(|row| (row.title.as_str(), row.ring))
            .collect();
        rings.sort_unstable();
        assert_eq!(rings, [("first", 0), ("second", 5), ("third", 2)]);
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
            .map(|(at, entry)| (*at, entry.title.as_str(), entry.meta.as_str()))
            .collect();
        assert_eq!(
            seen,
            [
                (1, "waiting", "waiting on you · coco-mcp"),
                (0, "done", "done · lulu-coding-agent"),
                (1, "stopped", "stopped early · coco-mcp"),
            ],
            "a running or idle session is not mirrored"
        );
        // A mirror: the rows keep their place and their own meta.
        assert_eq!(lulu[0].meta, "running");
        assert_eq!(coco[0].meta, "waiting on you");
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
            title: format!("Session {id}"),
            when: when.to_string(),
            age,
            at: at(saved),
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
                        .map(|row| (row.id.as_str(), row.group, row.meta.as_str()))
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (
                    "TODAY",
                    vec![
                        ("c", 1, "1h ago · coco-mcp"),
                        ("a", 0, "2h ago · lulu-coding-agent")
                    ]
                ),
                ("YESTERDAY", vec![("d", 1, "yesterday · coco-mcp")]),
                ("OLDER", vec![("b", 0, "10 days ago · lulu-coding-agent")]),
            ],
            "newest first across workspaces; LAST 7 DAYS has nothing and is left out"
        );
    }

    #[test]
    fn nothing_archived_is_an_empty_view_and_a_row_without_a_time_names_its_workspace() {
        assert!(archived([(0, "lulu", [].as_slice())]).is_empty());
        let rows = [archived_row("a", "2026-10-20T10:00:00Z", "", Age::Today)];
        let view = archived([(0, "lulu", rows.as_slice())]);
        assert_eq!(view[0].1[0].meta, "lulu");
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
            [View::Workspaces, View::Archived].map(View::words),
            ["By workspace", "Archived"]
        );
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
