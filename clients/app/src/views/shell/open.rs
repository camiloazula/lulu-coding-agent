//! The sessions open in the window (`app.md` §7): each with the workspace it
//! is listed under and what the window last saw of it, which is in front,
//! the agents on their way, and what closes left to settle.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use gpui_kit::{App, Entity, Subscription};

use super::super::{SessionView, Tab, View};
use super::lists::SessionLists;
use super::starting::Carry;
use crate::directory::{Open, State};
use crate::sessions::Tree;

/// What of a session the shell watches, to see it change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Glance {
    pub(super) state: State,
    pub(super) id: Option<String>,
    pub(super) title: String,
    pub(super) question: Option<u64>,
    /// The pane's width, to the pixel: the window keeps it.
    pub(super) pane: i32,
    /// Whether the pane is open and on which tab: kept too.
    pub(super) pane_open: bool,
    pub(super) pane_tab: Tab,
    /// The view its centre column shows: the strip's switch says it.
    view: View,
    /// How many times it was saved.
    pub(super) saves: u32,
}

impl Glance {
    /// What the window sees of `ws` now.
    pub(super) fn of(ws: &SessionView) -> Self {
        Self {
            state: ws.state(),
            id: ws.current.clone(),
            title: ws.title(),
            question: ws
                .conversation
                .question
                .as_ref()
                .map(|asked| asked.approval_id),
            pane: ws.pane_width().round() as i32,
            pane_open: ws.pane_open(),
            pane_tab: ws.pane_tab(),
            view: ws.view(),
            saves: ws.saves(),
        }
    }
}

/// A session open in the window.
pub(super) struct OpenSession {
    /// Stays with the session as the others come and go; notifications name
    /// it.
    pub(super) key: u64,
    pub(super) ws: Entity<SessionView>,
    /// The workspace group it is listed under, by its place in the list: it
    /// follows its workspace when the list is reordered or a workspace before
    /// it closes.
    pub(super) group: usize,
    /// The worktree its agent works in, when it works in one of its
    /// workspace's (`agent::worktree`), with the branch last read from it.
    pub(super) tree: Option<Tree>,
    pub(super) last: Glance,
    /// Where the light stands on this session's title in the sidebar while its
    /// turn runs: the head of the glint (`glint::head`), none at rest and when
    /// no turn runs. The sidebar is drawn when it changes and for nothing else
    /// of the session's ticks (see `glow_of`).
    pub(super) glow: Option<usize>,
    /// When it was opened: how new a session not saved yet is.
    pub(super) opened: chrono::DateTime<chrono::Utc>,
    pub(super) _watch: Subscription,
}

/// How a session is opened: by id, and perhaps at a turn that holds `find`.
#[derive(Debug, Clone)]
pub(super) struct Resume {
    pub(super) id: String,
    pub(super) find: Option<String>,
}

/// An agent that is being started: the session it is for, so that asking again
/// before it is there starts nothing (two agents on one id would save under it
/// both, and the store keeps the last save).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Starting {
    /// A saved session, by id.
    Saved(String),
    /// A new session in the workspace of this folder (resolved), as it was
    /// after this many closes of it: a workspace's place in the list moves
    /// (it is dragged, others are closed), its folder does not, and a close
    /// ends the start that was on its way.
    New(PathBuf, u64),
    /// A new session in a worktree made for it, in the workspace of this
    /// folder (resolved), counted as [`Self::New`] is.
    NewTree(PathBuf, u64),
}

/// The sessions open in the window, and what is on its way.
pub struct OpenSessions {
    /// The open sessions, in the order they were opened.
    pub(super) open: Vec<OpenSession>,
    front: usize,
    next_key: u64,
    /// Agents on their way (see [`Starting`]).
    starting: HashSet<Starting>,
    /// What a session on its way takes from the empty session it replaces
    /// (see [`super::welcome`]).
    carries: HashMap<Starting, Carry>,
    /// How many times each workspace (by its folder, resolved) was closed.
    closed: HashMap<PathBuf, u64>,
    /// Worktrees (workspace, name) whose sessions closed with nothing saved,
    /// until their agents are stopped and `trees::abandon_all` settles them.
    abandoning: Vec<(PathBuf, String)>,
}

impl Default for OpenSessions {
    fn default() -> Self {
        Self {
            open: Vec::new(),
            front: 0,
            next_key: 1,
            starting: HashSet::new(),
            carries: HashMap::new(),
            closed: HashMap::new(),
            abandoning: Vec::new(),
        }
    }
}

impl OpenSessions {
    /// The session in front.
    #[must_use]
    pub fn front(&self) -> Option<&Entity<SessionView>> {
        self.open.get(self.front).map(|slot| &slot.ws)
    }

    /// The open session in front, with what the window keeps of it.
    pub(super) fn in_front(&self) -> Option<&OpenSession> {
        self.open.get(self.front)
    }

    /// Which open session is in front.
    #[must_use]
    pub const fn front_index(&self) -> usize {
        self.front
    }

    /// The open session at `at` comes to the front.
    pub(super) const fn set_front(&mut self, at: usize) {
        self.front = at;
    }

    /// How many sessions are open.
    #[must_use]
    pub fn count(&self) -> usize {
        self.open.len()
    }

    /// The open session at `at`, in the order they were opened.
    #[must_use]
    pub fn session(&self, at: usize) -> Option<&Entity<SessionView>> {
        self.open.get(at).map(|slot| &slot.ws)
    }

    /// The place of the open session `key`.
    pub(super) fn of_key(&self, key: u64) -> Option<usize> {
        self.open.iter().position(|slot| slot.key == key)
    }

    /// The place of the open session whose saved session is `id`.
    pub(super) fn of_id(&self, id: &str, cx: &App) -> Option<usize> {
        self.open
            .iter()
            .position(|slot| slot.ws.read(cx).current.as_deref() == Some(id))
    }

    /// The key the next session opened takes.
    pub(super) const fn next_key(&mut self) -> u64 {
        let key = self.next_key;
        self.next_key += 1;
        key
    }

    /// The state of every open session, for the badge and the sidebar.
    pub(super) fn opens(&self, lists: &SessionLists, cx: &App) -> Vec<Open> {
        self.open
            .iter()
            .enumerate()
            .map(|(slot, open)| {
                let ws = open.ws.read(cx);
                Open {
                    slot,
                    id: ws.current.clone(),
                    title: self.title_of(slot, lists, cx),
                    state: ws.state(),
                    // A session not saved yet is as new as it was opened;
                    // one opened from the list keeps its place until its
                    // agent does something.
                    active: ws
                        .attention()
                        .active_at()
                        .or_else(|| ws.current.is_none().then_some(open.opened)),
                    tree: open.tree.clone(),
                }
            })
            .collect()
    }

    /// What the open session `at` is called: the name its saved session was
    /// given in `lists`, else its first message.
    pub(in crate::views) fn title_of(&self, at: usize, lists: &SessionLists, cx: &App) -> String {
        let Some(slot) = self.open.get(at) else {
            return String::new();
        };
        let ws = slot.ws.read(cx);
        ws.current
            .as_deref()
            .and_then(|id| lists.title_of_saved(id))
            .unwrap_or_else(|| ws.title())
    }

    /// The open sessions in the workspace at `at`.
    pub(super) fn opens_in(&self, opens: &[Open], at: usize) -> Vec<Open> {
        opens
            .iter()
            .filter(|open| {
                self.open
                    .get(open.slot)
                    .is_some_and(|slot| slot.group == at)
            })
            .cloned()
            .collect()
    }

    /// The worktrees the open sessions work in, as `(workspace, name)`, except
    /// that of the session at `skip`.
    pub(super) fn trees(&self, skip: Option<usize>) -> Vec<(PathBuf, String)> {
        self.open
            .iter()
            .enumerate()
            .filter(|(at, _)| Some(*at) != skip)
            .filter_map(|(_, slot)| agent::worktree::of_cwd(&slot.tree.as_ref()?.folder))
            .collect()
    }

    // -- agents on their way ----------------------------------------------

    /// Whether an agent for `marker` is on its way.
    pub(super) fn is_starting(&self, marker: &Starting) -> bool {
        self.starting.contains(marker)
    }

    /// An agent for `marker` is on its way; whether it was not already.
    pub(super) fn begin_start(&mut self, marker: Starting) -> bool {
        self.starting.insert(marker)
    }

    /// The agent for `marker` is there, or will not be.
    pub(super) fn end_start(&mut self, marker: &Starting) {
        self.starting.remove(marker);
    }

    /// The session on its way for `marker` takes `carry` from the empty
    /// session it replaces, unless it has one already.
    pub(super) fn carry(&mut self, marker: Starting, carry: Carry) {
        self.carries.entry(marker).or_insert(carry);
    }

    /// What the session on its way for `marker` takes, once.
    pub(super) fn take_carry(&mut self, marker: &Starting) -> Option<Carry> {
        self.carries.remove(marker)
    }

    /// What the sessions on their way take.
    pub(super) fn carries(&self) -> impl Iterator<Item = &Carry> {
        self.carries.values()
    }

    // -- what closes leave ------------------------------------------------

    /// How many times the workspace of this folder (resolved) was closed.
    pub(super) fn closes_of(&self, key: &Path) -> u64 {
        self.closed.get(key).copied().unwrap_or(0)
    }

    /// The workspace of this folder (resolved) closed once more.
    pub(super) fn count_close(&mut self, key: &Path) {
        *self.closed.entry(key.to_path_buf()).or_default() += 1;
    }

    /// The worktree `found` (workspace, name) is left by a session that closed
    /// with nothing saved.
    pub(super) fn abandon(&mut self, found: (PathBuf, String)) {
        self.abandoning.push(found);
    }

    /// The worktrees left by closed sessions, to settle now.
    pub(super) fn take_abandoning(&mut self) -> Vec<(PathBuf, String)> {
        std::mem::take(&mut self.abandoning)
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{OpenSessions, Starting};

    #[test]
    fn the_open_sessions_count_keys_starts_and_closes() {
        let mut sessions = OpenSessions::default();
        assert_eq!((sessions.count(), sessions.front_index()), (0, 0));
        assert!(sessions.front().is_none() && sessions.in_front().is_none());
        assert_eq!((sessions.next_key(), sessions.next_key()), (1, 2));

        let marker = Starting::Saved("s1".to_string());
        assert!(sessions.begin_start(marker.clone()));
        assert!(!sessions.begin_start(marker.clone()), "on its way already");
        assert!(sessions.is_starting(&marker));
        sessions.end_start(&marker);
        assert!(!sessions.is_starting(&marker));
        assert!(sessions.take_carry(&marker).is_none());

        let folder = Path::new("/w");
        assert_eq!(sessions.closes_of(folder), 0);
        sessions.count_close(folder);
        sessions.count_close(folder);
        assert_eq!(sessions.closes_of(folder), 2);

        sessions.abandon((PathBuf::from("/w"), "tree".to_string()));
        assert_eq!(sessions.take_abandoning().len(), 1);
        assert!(sessions.take_abandoning().is_empty(), "taken once");
    }
}
