//! Arranging the sidebar (`app.md` §7): a workspace dragged by its header to
//! another place in the list, a session dragged by its row to another place in
//! its workspace, and what each workspace counts beside its name.
//!
//! The order of the workspaces is the list the window keeps (`workspaces` in
//! `app-state.json`); the order of the sessions is the ids you left them in
//! (`order`). Neither is the memory capability's: it lists sessions newest
//! first, and that stays the order of every session you did not move.

use gpui_kit::{App, Context};

use super::Shell;
use crate::directory;

impl Shell {
    /// The window is narrower than [`super::COMPACT_BELOW`]: the sidebar shows
    /// its state icons only.
    #[must_use]
    pub fn compact(&self) -> bool {
        self.compact
    }

    /// The width of what is drawn left of the session in front: the sidebar,
    /// the rail, or nothing when it is hidden.
    #[must_use]
    pub fn sidebar_width(&self) -> f32 {
        if self.sidebar_hidden {
            0.
        } else if self.compact {
            super::sidebar::RAIL_WIDTH
        } else {
            super::sidebar::WIDTH
        }
    }

    /// Say how wide the window is; the sidebar compacts under
    /// [`super::COMPACT_BELOW`].
    pub(super) fn set_width(&mut self, width: f32) {
        self.compact = width < super::COMPACT_BELOW;
    }

    /// How many turns finished since you last looked, across the open
    /// sessions of the workspace at `at`: what its header counts.
    #[must_use]
    pub fn unread_in(&self, at: usize, cx: &App) -> u32 {
        self.open
            .iter()
            .filter(|slot| slot.group == at)
            .map(|slot| slot.ws.read(cx).unread())
            .sum()
    }

    /// The ids of the saved sessions of the workspace at `at`, in the order
    /// the sidebar lists them.
    fn listed_ids(&self, at: usize, cx: &App) -> Vec<String> {
        self.rows(cx)
            .into_iter()
            .find(|(group, _)| *group == at)
            .map(|(_, rows)| rows.into_iter().filter_map(|row| row.id).collect())
            .unwrap_or_default()
    }

    /// Put the session `moving` of the workspace at `group` in front of
    /// `before` (last when none), and keep the order.
    pub fn move_session(
        &mut self,
        group: usize,
        moving: &str,
        before: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let listed = self.listed_ids(group, cx);
        if !listed.iter().any(|id| id == moving) {
            return;
        }
        let arranged = directory::moved(&listed, moving, before);
        if arranged == listed {
            return;
        }
        self.order = directory::ordered(&self.order, &arranged);
        self.keep_soon(cx);
        cx.notify();
    }

    /// Put the session `moving` first in the workspace at `group`.
    pub fn move_session_first(&mut self, group: usize, moving: &str, cx: &mut Context<Self>) {
        let first = self.listed_ids(group, cx).into_iter().next();
        self.move_session(group, moving, first.as_deref(), cx);
    }

    /// The sessions you arranged, in order.
    #[must_use]
    pub fn arranged(&self) -> &[String] {
        &self.order
    }

    /// Put the workspace at `from` where the one at `to` is, the ones
    /// between moving over by one. The open sessions' places follow it; an
    /// agent on its way is named by its folder, not its place.
    pub fn move_workspace(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let count = self.groups.len();
        if from == to || from >= count || to >= count {
            return;
        }
        let place = |at: usize| match at {
            at if at == from => to,
            at if from < to && (from + 1..=to).contains(&at) => at - 1,
            at if to < from && (to..from).contains(&at) => at + 1,
            at => at,
        };
        let group = self.groups.remove(from);
        self.groups.insert(to, group);
        for slot in &mut self.open {
            slot.group = place(slot.group);
        }
        self.keep_soon(cx);
        cx.notify();
    }
}
