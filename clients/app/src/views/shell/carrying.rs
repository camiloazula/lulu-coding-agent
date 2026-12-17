//! What a session on its way takes from the empty session it replaces
//! (`app.md` §9.16): the carries the open sessions hold until each new
//! session is there.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui_kit::{Context, Entity, Window};

use super::starting::StartWith;
use super::trees::StartFolder;
use super::{Shell, StartingAgent};
use crate::directory;
use crate::views::SessionView;

/// What a session on its way takes from the empty session it replaces: that
/// session's key. The text and what its chips stand for are read from it when
/// the new session is there, not when it was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Carry {
    left: u64,
}

/// What each session on its way takes, by the marker of its start: a part
/// of the open sessions.
#[derive(Default)]
pub(super) struct Carries {
    held: HashMap<StartingAgent, Carry>,
}

impl Carries {
    /// The session on its way for `marker` takes `carry` from the empty
    /// session it replaces, unless it has one already.
    pub(super) fn carry(&mut self, marker: StartingAgent, carry: Carry) {
        self.held.entry(marker).or_insert(carry);
    }

    /// What the session on its way for `marker` takes, once.
    pub(super) fn take_carry(&mut self, marker: &StartingAgent) -> Option<Carry> {
        self.held.remove(marker)
    }

    /// What the sessions on their way take.
    pub(super) fn carries(&self) -> impl Iterator<Item = &Carry> {
        self.held.values()
    }
}

impl Shell {
    /// Whether a move of the empty session `key` is on its way: a new session
    /// is starting to take its place.
    pub(super) fn moving(&self, key: u64) -> bool {
        self.sessions.carries().any(|carry| carry.left == key)
    }

    /// A session in the folder `path`, plain: the empty one already there
    /// (outside a worktree, with nothing written in its composer, and not the
    /// one `carry` leaves) if there is one, else a fresh agent. With a
    /// `carry`, the session that comes takes it.
    pub(super) fn begin_session(
        &mut self,
        path: PathBuf,
        carry: Option<Carry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let group = self.lists.group_index(&path, self.env.as_ref());
        let left = carry.as_ref().map(|carry| carry.left);
        let empty = self.sessions.open.iter().position(|slot| {
            let session_view = slot.session_view.read(cx);
            slot.group == group
                && slot.tree.is_none()
                && Some(slot.key) != left
                && session_view.is_empty()
                && session_view.current.is_none()
                && session_view.draft(cx).is_empty()
        });
        if let Some(at) = empty {
            self.switch_to(at, window, cx);
            if let Some(carry) = carry {
                let session_view = self.sessions.open[at].session_view.clone();
                self.carry_over(&session_view, carry, window, cx);
            }
            return;
        }
        let key = self.lists.groups[group].key.clone();
        let marker = StartingAgent::New(key.clone(), self.sessions.closes_of(&key));
        self.start_carrying(path, marker, StartFolder::Folder, carry, window, cx);
    }

    /// A session in a worktree made for it, in the workspace at `path`; with
    /// a `carry`, the session that comes takes it.
    pub(super) fn begin_tree_session(
        &mut self,
        path: PathBuf,
        carry: Option<Carry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = directory::resolve(&path);
        let marker = StartingAgent::NewTree(key.clone(), self.sessions.closes_of(&key));
        self.start_carrying(path, marker, StartFolder::New, carry, window, cx);
    }

    /// Start the agent for `marker`, with what the session that comes is to
    /// take along. One already on its way is not started again, and the one
    /// that comes takes the first carry asked for.
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    fn start_carrying(
        &mut self,
        path: PathBuf,
        marker: StartingAgent,
        place: StartFolder,
        carry: Option<Carry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let (Some(carry), Some(_)) = (carry, &self.env) {
            self.sessions.carry(marker.clone(), carry);
            cx.notify();
        }
        self.start(StartWith::new_session(path, marker, place), window, cx);
    }

    /// The empty session `from`, set up by its welcome, goes to the workspace
    /// at `path` (in a worktree of it, when `tree`) with what is written in
    /// its composer when the new session is there. One move of a session is
    /// on its way at a time: while it is, another asked of the same session
    /// is ignored.
    pub fn move_empty(
        &mut self,
        from: &Entity<SessionView>,
        path: PathBuf,
        tree: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(left) = self
            .sessions
            .open
            .iter()
            .find(|slot| &slot.session_view == from)
        else {
            return;
        };
        if self.moving(left.key) {
            return;
        }
        let carry = Some(Carry { left: left.key });
        if tree {
            self.begin_tree_session(path, carry, window, cx);
        } else {
            self.begin_session(path, carry, window, cx);
        }
    }

    /// The session in front, to keep in front when the empty session `carry`
    /// names has been used since the move was asked for (a message sent in it
    /// while the new one started): the person is working there.
    pub(super) fn front_to_keep(&self, carry: Option<&Carry>, cx: &Context<Self>) -> Option<u64> {
        let carry = carry?;
        let used = self.sessions.of_key(carry.left).is_some() && !self.still_empty(carry.left, cx);
        used.then(|| self.sessions.in_front().map(|slot| slot.key))
            .flatten()
    }

    /// The session `session_view` has come in place of the empty one `carry` names: it
    /// takes what that session's composer holds now (the text and what its
    /// chips stand for), and the empty one is closed. One that has been used
    /// since is left as it is, and nothing is taken from it: the new session
    /// stays empty beside it.
    pub(super) fn carry_over(
        &mut self,
        session_view: &Entity<SessionView>,
        carry: Carry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Carry { left } = carry;
        if !self.still_empty(left, cx) {
            return;
        }
        let Some(at) = self.sessions.of_key(left) else {
            return;
        };
        let (text, carried) = self.sessions.open[at].session_view.read(cx).drafted(cx);
        if !text.is_empty() {
            session_view.update(cx, |session_view, cx| {
                session_view.take_up(&text, carried, window, cx);
            });
        }
        self.drop_session(left, window, cx);
    }
}
