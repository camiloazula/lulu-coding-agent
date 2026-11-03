//! Arranging the sidebar (`app.md` §7): a workspace dragged by its header to
//! another place in the list, and the width of what the window draws left of
//! the session in front.
//!
//! The order of the workspaces is the list the window keeps (`workspaces` in
//! `app-state.json`). Nothing else is arranged by hand: a workspace's
//! sessions are listed by last activity, and the memory capability's order is
//! the tie-break.

use gpui_kit::{Context, MouseButton, MouseMoveEvent, Window};

use super::Shell;
use crate::views::pane;

impl Shell {
    /// The window is narrower than [`super::COMPACT_BELOW`]: the sidebar shows
    /// its state icons only.
    #[must_use]
    pub fn compact(&self) -> bool {
        self.compact
    }

    /// The width of what is drawn left of the session in front: the sidebar
    /// at the width its edge was dragged to, the rail, or nothing when it is
    /// hidden.
    #[must_use]
    pub fn sidebar_width(&self) -> f32 {
        if self.sidebar_hidden {
            0.
        } else if self.compact {
            super::sidebar::RAIL_WIDTH
        } else {
            self.sidebar_dragged
        }
    }

    /// Whether the sidebar's edge is drawn: the full sidebar is shown.
    pub(super) fn sidebar_edge_shown(&self) -> bool {
        !self.sidebar_hidden && !self.compact
    }

    /// The sidebar's edge was pressed: a move now sets its width.
    pub(in crate::views) fn hold_sidebar_edge(&mut self) {
        self.sidebar_resizing = true;
    }

    /// Set the sidebar's width: within [`super::sidebar::WIDTH_RANGE`], and
    /// never so wide that the transcript has less than its least beside it
    /// (`room`, the window less the pane and that least). The pane does not
    /// move; the transcript gives. Kept a moment later.
    pub(in crate::views) fn set_sidebar_drag_width(
        &mut self,
        width: f32,
        room: f32,
        cx: &mut Context<Self>,
    ) {
        let (least, most) = super::sidebar::WIDTH_RANGE;
        let width = width.min(room).clamp(least, most);
        if (self.sidebar_dragged - width).abs() > 0.5 {
            self.sidebar_dragged = width;
            self.keep_soon(cx);
            cx.notify();
        }
    }

    /// The most the sidebar may be in this window: the window less the pane
    /// beside the transcript (when it is open and beside it) and the
    /// transcript's least.
    fn sidebar_room(&self, window: &Window, cx: &Context<Self>) -> f32 {
        let viewport = window.viewport_size().width.as_f32();
        let pane = self
            .front()
            .map(|ws| ws.read(cx))
            .filter(|ws| ws.pane_open() && viewport >= pane::REPLACES_BELOW)
            .map_or(0., |ws| ws.pane_shown_width(viewport));
        viewport - pane - pane::TRANSCRIPT_LEAST
    }

    /// The edge was double clicked: the sidebar goes back to its own width,
    /// or as near it as the room allows.
    pub(in crate::views) fn reset_sidebar_width(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let room = self.sidebar_room(window, cx);
        self.set_sidebar_drag_width(super::sidebar::WIDTH, room, cx);
    }

    /// The pointer moved while the sidebar's edge is held: the sidebar is as
    /// wide as the pointer is from the window's left edge, leaving the
    /// transcript its room beside the pane. The hold ends when the button is
    /// up, and when the sidebar is hidden or gives way to the rail.
    pub(super) fn drag_sidebar_edge(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.sidebar_resizing {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) || !self.sidebar_edge_shown() {
            self.sidebar_resizing = false;
            return;
        }
        let room = self.sidebar_room(window, cx);
        self.set_sidebar_drag_width(event.position.x.as_f32(), room, cx);
    }

    /// The pointer was let go: the edge is dropped.
    pub(super) fn drop_sidebar_edge(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_resizing {
            self.sidebar_resizing = false;
            cx.notify();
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
