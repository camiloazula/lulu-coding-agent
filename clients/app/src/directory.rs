//! What the sidebar lists (`app.md` §7, §13), without a window: each open
//! workspace as a group, its sessions under it with the state of the ones
//! that are open, and what the dock badge counts.
//!
//! A session is the memory capability's; the rows here are its saved ones
//! (newest first, [`SessionRow`]) joined with the sessions the app has open,
//! each of which is an agent with a state of its own.

use std::path::{Path, PathBuf};

use crate::sessions::SessionRow;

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
}

impl Group {
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self {
            key: resolve(&path),
            path,
            branch: None,
            saved: Vec::new(),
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
    /// The session in front.
    pub current: bool,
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
            current: front == Some(open.slot),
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
            current: open.is_some_and(|open| front == Some(open.slot)),
        }
    });
    unsaved.chain(listed).collect()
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
        }
    }

    fn open(slot: usize, id: Option<&str>, title: &str, state: State) -> Open {
        Open {
            slot,
            id: id.map(str::to_string),
            title: title.to_string(),
            state,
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
