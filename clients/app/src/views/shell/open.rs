//! The sessions open in the window (`app.md` §7): each with the workspace it
//! is listed under and what the window last saw of it, which is in front,
//! the agents on their way, and what closes left to settle.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui_kit::{App, Context, Entity, Subscription, Window};

use super::super::{settings, CentreColumn, SessionView, Tab};
use super::carrying::{Carries, Carry};
use super::lists::SessionLists;
use super::starting::Starts;
use super::trees::Abandoned;
use super::Shell;
use crate::directory::{LiveSession, SessionActivity};
use crate::sessions::Tree;

/// What of a session the shell watches, to see it change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Glance {
    pub(super) state: SessionActivity,
    pub(super) id: Option<String>,
    pub(super) title: String,
    pub(super) question: Option<u64>,
    /// The pane's width, to the pixel: the window keeps it.
    pub(super) pane: i32,
    /// Whether the pane is open and on which tab: kept too.
    pub(super) pane_open: bool,
    pub(super) pane_tab: Tab,
    /// The view its centre column shows: the strip's switch says it.
    view: CentreColumn,
    /// How many times it was saved.
    pub(super) saves: u32,
}

impl Glance {
    /// What the window sees of `session_view` now.
    pub(super) fn of(session_view: &SessionView) -> Self {
        Self {
            state: session_view.state(),
            id: session_view.current.clone(),
            title: session_view.title(),
            question: session_view
                .conversation
                .question
                .as_ref()
                .map(|asked| asked.approval_id),
            pane: session_view.pane_width().round() as i32,
            pane_open: session_view.pane_open(),
            pane_tab: session_view.pane_tab(),
            view: session_view.view(),
            saves: session_view.saves(),
        }
    }
}

/// A session open in the window.
pub(super) struct OpenSession {
    /// Stays with the session as the others come and go; notifications name
    /// it.
    pub(super) key: u64,
    pub(super) session_view: Entity<SessionView>,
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
pub(super) enum StartingAgent {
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
    /// Agents on their way (see [`StartingAgent`]).
    starts: Starts,
    /// What a session on its way takes from the empty session it replaces
    /// (see [`super::welcome`]).
    carries: Carries,
    /// How many times each workspace (by its folder, resolved) was closed.
    closed: HashMap<PathBuf, u64>,
    /// Worktrees (workspace, name) whose sessions closed with nothing saved,
    /// until their agents are stopped and `trees::abandon_all` settles them.
    abandoning: Vec<Abandoned>,
}

impl Default for OpenSessions {
    fn default() -> Self {
        Self {
            open: Vec::new(),
            front: 0,
            next_key: 1,
            starts: Starts::default(),
            carries: Carries::default(),
            closed: HashMap::new(),
            abandoning: Vec::new(),
        }
    }
}

impl OpenSessions {
    /// The session in front.
    #[must_use]
    pub fn front(&self) -> Option<&Entity<SessionView>> {
        self.open.get(self.front).map(|slot| &slot.session_view)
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
        self.open.get(at).map(|slot| &slot.session_view)
    }

    /// The place of the open session `key`.
    pub(super) fn of_key(&self, key: u64) -> Option<usize> {
        self.open.iter().position(|slot| slot.key == key)
    }

    /// The place of the open session whose saved session is `id`.
    pub(super) fn of_id(&self, id: &str, cx: &App) -> Option<usize> {
        self.open
            .iter()
            .position(|slot| slot.session_view.read(cx).current.as_deref() == Some(id))
    }

    /// The key the next session opened takes.
    pub(super) const fn next_key(&mut self) -> u64 {
        let key = self.next_key;
        self.next_key += 1;
        key
    }

    /// The state of every open session, for the badge and the sidebar.
    pub(super) fn opens(&self, lists: &SessionLists, cx: &App) -> Vec<LiveSession> {
        self.open
            .iter()
            .enumerate()
            .map(|(slot, open)| {
                let session_view = open.session_view.read(cx);
                LiveSession {
                    slot,
                    id: session_view.current.clone(),
                    title: self.title_of(slot, lists, cx),
                    state: session_view.state(),
                    // A session not saved yet is as new as it was opened;
                    // one opened from the list keeps its place until its
                    // agent does something.
                    active: session_view
                        .attention()
                        .active_at()
                        .or_else(|| session_view.current.is_none().then_some(open.opened)),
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
        let session_view = slot.session_view.read(cx);
        session_view
            .current
            .as_deref()
            .and_then(|id| lists.title_of_saved(id))
            .unwrap_or_else(|| session_view.title())
    }

    /// The open sessions in the workspace at `at`.
    pub(super) fn opens_in(&self, opens: &[LiveSession], at: usize) -> Vec<LiveSession> {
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
    pub(super) fn is_starting(&self, marker: &StartingAgent) -> bool {
        self.starts.is_starting(marker)
    }

    /// An agent for `marker` is on its way; whether it was not already.
    pub(super) fn begin_start(&mut self, marker: StartingAgent) -> bool {
        self.starts.begin_start(marker)
    }

    /// The agent for `marker` is there, or will not be.
    pub(super) fn end_start(&mut self, marker: &StartingAgent) {
        self.starts.end_start(marker);
    }

    /// The session on its way for `marker` takes `carry` from the empty
    /// session it replaces, unless it has one already.
    pub(super) fn carry(&mut self, marker: StartingAgent, carry: Carry) {
        self.carries.carry(marker, carry);
    }

    /// What the session on its way for `marker` takes, once.
    pub(super) fn take_carry(&mut self, marker: &StartingAgent) -> Option<Carry> {
        self.carries.take_carry(marker)
    }

    /// What the sessions on their way take.
    pub(super) fn carries(&self) -> impl Iterator<Item = &Carry> {
        self.carries.carries()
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
        let (workspace, name) = found;
        self.abandoning.push(Abandoned { workspace, name });
    }

    /// The worktrees left by closed sessions, to settle now.
    pub(super) fn take_abandoning(&mut self) -> Vec<Abandoned> {
        std::mem::take(&mut self.abandoning)
    }
}

impl Shell {
    /// The sessions open in the window.
    #[must_use]
    pub const fn sessions(&self) -> &OpenSessions {
        &self.sessions
    }

    /// Take `session_view` as an open session, listed under `path`, and bring it to the
    /// front.
    pub fn adopt(
        &mut self,
        session_view: Entity<SessionView>,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let group = self.lists.group_index(&path, self.env.as_ref());
        let key = self.sessions.next_key();
        let weak = cx.weak_entity();
        let pane = self.keeper.kept_pane_width();
        // The first session of a launch gets the pane as it was left; those
        // that come later start with it closed.
        let restore = self.keeper.take_pane();
        // ...and a workspace collapsed at the last quit stays so, even when
        // the session this launch opens in front is in it, as does Pinned.
        let launch_collapse = restore.is_some().then(|| {
            (
                self.lists.groups[group].collapsed,
                self.lists.pinned_collapsed(),
            )
        });
        session_view.update(cx, |session_view, cx| {
            session_view.in_window.set_shell(weak);
            if let Some(width) = pane {
                session_view.set_pane_width(width, cx);
            }
            if let Some((open, tab)) = restore {
                session_view.restore_pane(open, tab, cx);
            }
        });
        let last = Glance::of(session_view.read(cx));
        // A session whose folder is a worktree under its workspace's.
        let tree = Some(session_view.read(cx).folder())
            .filter(|folder| agent::worktree::belongs_to(folder, &path))
            .and_then(Tree::of);
        let watch = cx.observe(&session_view, move |shell, _, cx| shell.changed(key, cx));
        self.sessions.open.push(OpenSession {
            key,
            session_view,
            group,
            tree,
            last,
            glow: None,
            opened: self.clock.stamp(),
            _watch: watch,
        });
        let at = self.sessions.open.len() - 1;
        self.switch_to(at, window, cx);
        if let Some((collapsed, pinned)) = launch_collapse {
            self.lists.groups[group].collapsed = collapsed;
            self.lists.set_pinned_collapsed(pinned);
        }
        self.refresh_groups(cx);
        self.refresh_git(cx);
        self.keep_soon(cx);
        at
    }

    /// Take the session the app starts with: adopted, and given its starters.
    pub fn adopt_first(
        &mut self,
        session_view: Entity<SessionView>,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.adopt(session_view.clone(), path.clone(), window, cx);
        self.gather_starters(&session_view, path, cx);
    }

    /// Bring the open session `at` to the front.
    pub fn switch_to(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if at >= self.sessions.open.len() {
            return;
        }
        // A session chosen closes the floating sidebar it was chosen from.
        self.dock.close_float();
        self.sessions.set_front(at);
        if !self.history.is_cycling() {
            self.history.touch(self.sessions.open[at].key);
        }
        // The session in front always has its row in sight: a fold that hides
        // it opens (until it is folded again; it is not kept), and so does the
        // collapse of its workspace, a session not saved yet included, or of
        // Pinned for a pinned one, whose row is there.
        let id = self.sessions.open[at].session_view.read(cx).current.clone();
        if let Some(id) = &id {
            self.unfold_for(id, cx);
        }
        let pinned = id.is_some_and(|id| self.lists.is_pinned(&id));
        if !self.lists.time_shown() && !pinned {
            self.lists.reveal_group(self.sessions.open[at].group);
        }
        self.keep_soon(cx);
        self.keyboard.give_back();
        self.sync_looking(cx);
        // What was saved while this session was behind: its tray follows.
        if let Some(env) = &self.env {
            let config = env
                .saver
                .config_in(&self.lists.groups[self.sessions.open[at].group].key);
            self.sessions.open[at]
                .session_view
                .update(cx, |session_view, cx| {
                    session_view.facts.set_config(config);
                    cx.notify();
                });
        }
        let key = self.sessions.open[at].key;
        self.withdraw(key, cx);
        // The session just left may be waiting on you, and no one is looking.
        self.announce_waiting(cx);
        if let Some(link) = self.sessions.open[at].session_view.read(cx).link().cloned() {
            let weak = self.sessions.open[at].session_view.downgrade();
            settings::register(&link, weak, cx);
        }
        // Settings up over the window is for the session in front.
        if let Some(sheet) = self.settings_sheet().cloned() {
            let front = &self.sessions.open[at].session_view;
            let link = front.read(cx).link().cloned();
            let weak = front.downgrade();
            sheet.update(cx, |settings, cx| {
                settings.follow(link.as_ref(), Some(weak), cx);
            });
        }
        let _ = window;
        cx.notify();
    }

    /// Everything about the session `key` that was announced is taken back:
    /// the person is looking at it.
    pub(super) fn withdraw(&mut self, key: u64, cx: &mut Context<Self>) {
        if self.announcements.withdraw(key, cx) {
            cx.notify();
        }
    }

    pub(super) fn sync_looking(&mut self, cx: &mut Context<Self>) {
        for (at, slot) in self.sessions.open.iter().enumerate() {
            let looking = at == self.sessions.front_index() && self.window_in_front();
            slot.session_view
                .update(cx, |session_view, cx| session_view.set_looking(looking, cx));
        }
        // The running line follows the session in front.
        let front = self.sessions.front().cloned();
        self.views.follow(front, cx);
    }

    /// Move the tray of each session whose agent rebuilt in the background
    /// from a config the Settings sheet saved (`Saver::land`).
    pub(super) fn watch_reloads(&mut self, cx: &mut Context<Self>) {
        let Some(env) = &self.env else {
            return;
        };
        let (tx, mut rx) = crate::bridge::channel();
        env.saver.landed_to(tx);
        cx.spawn(async move |this, cx| {
            use futures::StreamExt as _;
            while let Some(landed) = rx.next().await {
                if this
                    .update(cx, |shell, cx| shell.landed(landed, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// An agent answered a reload of the config: when it took it, its
    /// session's tray follows, with the renames, as the front session's does.
    fn landed(&mut self, landed: crate::settings::Landed, cx: &mut Context<Self>) {
        let Ok(model) = landed.answer else {
            return;
        };
        for slot in &self.sessions.open {
            let same = slot
                .session_view
                .read(cx)
                .link()
                .is_some_and(|link| link.op_tx.same_channel(&landed.op_tx));
            if same {
                let (config, renames, model) =
                    (landed.config.clone(), landed.renames.clone(), model.clone());
                slot.session_view.update(cx, |session_view, cx| {
                    session_view.facts.reloaded(config, &renames, model);
                    session_view.check_provider(cx);
                    cx.notify();
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{OpenSessions, StartingAgent};

    #[test]
    fn the_open_sessions_count_keys_starts_and_closes() {
        let mut sessions = OpenSessions::default();
        assert_eq!((sessions.count(), sessions.front_index()), (0, 0));
        assert!(sessions.front().is_none() && sessions.in_front().is_none());
        assert_eq!((sessions.next_key(), sessions.next_key()), (1, 2));

        let marker = StartingAgent::Saved("s1".to_string());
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
