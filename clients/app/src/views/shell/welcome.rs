//! The welcome's setup row asks the window for another place to begin
//! (`app.md` §9.16): another workspace, or a worktree of this one, or back to
//! a plain session. The empty session being set up is replaced by the session
//! that starts in that place: what is typed in it when the new one is there,
//! its images and long pastes too, goes along, and the empty one is closed
//! behind, with its clean worktree if it had one (`take_slots` leaves a
//! worktree whose session saved nothing nobody's, and `abandon_all` removes it
//! with its branch). One move from a session is on its way at a time. Also
//! what the window tells the session in front about it: where it could begin
//! ([`Setup`]).

use std::path::PathBuf;

use gpui_kit::{Context, Entity, Window};

use super::trees::Place;
use super::{Shell, Starting};
use crate::views::setup::{Folder, Setup};
use crate::views::Workspace;

/// What a session on its way takes from the empty session it replaces: that
/// session's key. The text and what its chips stand for are read from it when
/// the new session is there, not when it was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Carry {
    left: u64,
}

impl Shell {
    /// Where the session in front could begin, for its setup row: every
    /// workspace of the sidebar, the one it is listed under, the branch it is
    /// on, whether it is in a worktree, and whether a worktree can be made
    /// (the folder is a repository, as far as the window has read it), and
    /// whether a move of it is on its way.
    #[must_use]
    pub(in crate::views) fn setup(&self) -> Setup {
        let slot = self.sessions.in_front();
        let group = slot.and_then(|slot| self.lists.groups.get(slot.group));
        Setup {
            folders: self
                .lists
                .groups
                .iter()
                .map(|group| Folder {
                    name: group.name.clone(),
                    extra: group.extra_words(),
                    path: group.path.clone(),
                    branch: group.branch.clone(),
                })
                .collect(),
            at: slot.map(|slot| slot.group),
            branch: self.front_branch(),
            tree: slot.is_some_and(|slot| slot.tree.is_some()),
            repo: group.is_some_and(|group| {
                group.branch.is_some() || self.git.states().contains_key(&group.path)
            }),
            pending: slot.is_some_and(|slot| self.moving(slot.key)),
        }
    }

    /// Switch project, from the strip's chip: the project menu of the welcome's
    /// setup row over the session in front, which is to have said nothing
    /// (the chip's menu disables the item otherwise). Another project is
    /// chosen from it, or one opened through the project dialog; both move
    /// the empty session.
    pub(in crate::views) fn switch_front_project(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.sessions.in_front() else {
            return;
        };
        if !self.still_empty(slot.key, cx) {
            return;
        }
        slot.ws.clone().update(cx, |ws, cx| {
            ws.open_popover(crate::views::composer::Which::Workspace, window, cx);
        });
    }

    /// Whether a move of the empty session `key` is on its way: a new session
    /// is starting to take its place.
    fn moving(&self, key: u64) -> bool {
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
            let ws = slot.ws.read(cx);
            slot.group == group
                && slot.tree.is_none()
                && Some(slot.key) != left
                && ws.is_empty()
                && ws.current.is_none()
                && ws.draft(cx).is_empty()
        });
        if let Some(at) = empty {
            self.switch_to(at, window, cx);
            if let Some(carry) = carry {
                let ws = self.sessions.open[at].ws.clone();
                self.carry_over(&ws, carry, window, cx);
            }
            return;
        }
        let key = self.lists.groups[group].key.clone();
        let marker = Starting::New(key.clone(), self.sessions.closes_of(&key));
        self.start_carrying(path, marker, Place::Folder, carry, window, cx);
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
        let key = crate::directory::resolve(&path);
        let marker = Starting::NewTree(key.clone(), self.sessions.closes_of(&key));
        self.start_carrying(path, marker, Place::New, carry, window, cx);
    }

    /// Start the agent for `marker`, with what the session that comes is to
    /// take along. One already on its way is not started again, and the one
    /// that comes takes the first carry asked for.
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    fn start_carrying(
        &mut self,
        path: PathBuf,
        marker: Starting,
        place: Place,
        carry: Option<Carry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let (Some(carry), Some(_)) = (carry, &self.env) {
            self.sessions.carry(marker.clone(), carry);
            cx.notify();
        }
        self.start(path, marker, None, place, window, cx);
    }

    /// The empty session `from`, set up by its welcome, goes to the workspace
    /// at `path` (in a worktree of it, when `tree`) with what is written in
    /// its composer when the new session is there. One move of a session is
    /// on its way at a time: while it is, another asked of the same session
    /// is ignored.
    pub fn move_empty(
        &mut self,
        from: &Entity<Workspace>,
        path: PathBuf,
        tree: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(left) = self.sessions.open.iter().find(|slot| &slot.ws == from) else {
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

    /// Whether the open session `key` is still the empty one it was: it has
    /// said nothing and nothing was saved from it.
    pub(super) fn still_empty(&self, key: u64, cx: &Context<Self>) -> bool {
        self.sessions.of_key(key).is_some_and(|at| {
            let behind = self.sessions.open[at].ws.read(cx);
            crate::views::empty::applies(behind) && behind.current.is_none()
        })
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

    /// Bring the open session `key` to the front again.
    pub(super) fn keep_front(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.sessions.of_key(key) {
            self.switch_to(at, window, cx);
        }
    }

    /// The session `ws` has come in place of the empty one `carry` names: it
    /// takes what that session's composer holds now (the text and what its
    /// chips stand for), and the empty one is closed. One that has been used
    /// since is left as it is, and nothing is taken from it: the new session
    /// stays empty beside it.
    pub(super) fn carry_over(
        &mut self,
        ws: &Entity<Workspace>,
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
        let (text, carried) = self.sessions.open[at].ws.read(cx).drafted(cx);
        if !text.is_empty() {
            ws.update(cx, |ws, cx| ws.take_up(&text, carried, window, cx));
        }
        self.drop_session(left, window, cx);
    }
}
