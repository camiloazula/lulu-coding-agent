//! Arranging the sidebar (`app.md` §7): a workspace dragged by its header to
//! another place in the list, and the width of what the window draws left of
//! the session in front.
//!
//! The order of the workspaces is the list the window keeps (`workspaces` in
//! `app-state.json`). Nothing else is arranged by hand: a workspace's
//! sessions are listed by last activity, and the memory capability's order is
//! the tie-break.

use gpui_kit::Context;

use super::Shell;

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
