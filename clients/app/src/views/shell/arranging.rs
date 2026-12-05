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
    /// The window is too narrow for the sidebar beside the session
    /// ([`docks_in`]): the sidebar floats over the window when it is shown.
    #[must_use]
    pub fn floats(&self) -> bool {
        self.floats
    }

    /// The floating sidebar is shown over the window.
    #[must_use]
    pub fn float_open(&self) -> bool {
        self.floats && self.float_open
    }

    /// Show the sidebar: beside the session where it docks, floating over the
    /// window where it does not.
    pub(in crate::views) fn show_sidebar(&mut self) {
        if self.floats {
            self.float_open = true;
        } else {
            self.sidebar_hidden = false;
        }
    }

    /// `⌘B` and the toggles: the docked sidebar hides or comes back; where it
    /// floats, the floating one opens or closes.
    pub(in crate::views) fn toggle_sidebar(&mut self) {
        if self.floats {
            self.float_open = !self.float_open;
        } else {
            self.sidebar_hidden = !self.sidebar_hidden;
        }
    }

    /// Close the floating sidebar, if it is open.
    pub(in crate::views) fn close_float(&mut self, cx: &mut Context<Self>) {
        if self.float_open {
            self.float_open = false;
            cx.notify();
        }
    }

    /// The sidebar is drawn, docked or floating: its rows are on screen.
    #[must_use]
    pub fn sidebar_drawn(&self) -> bool {
        if self.floats {
            self.float_open
        } else {
            !self.sidebar_hidden
        }
    }

    /// The width of what is drawn left of the session in front: the sidebar
    /// at the width its edge was dragged to, or nothing when it is hidden or
    /// floats (a floating sidebar is over the session, not beside it).
    #[must_use]
    pub fn sidebar_width(&self) -> f32 {
        if self.sidebar_hidden || self.floats {
            0.
        } else {
            self.sidebar_dragged
        }
    }

    /// How wide the sidebar is drawn when it floats: the width its edge was
    /// dragged to.
    #[must_use]
    pub(in crate::views) fn float_width(&self) -> f32 {
        self.sidebar_dragged
    }

    /// The sidebar is shown beside the session: neither hidden nor floating.
    #[must_use]
    pub fn sidebar_docked(&self) -> bool {
        !self.sidebar_hidden && !self.floats
    }

    /// Whether the sidebar's edge is drawn: the sidebar is docked. A
    /// floating sidebar does not drag.
    pub(super) fn sidebar_edge_shown(&self) -> bool {
        self.sidebar_docked()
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
    /// beside the transcript (a pane's least when none is open, so a drag
    /// never takes the sidebar past where it docks) and the transcript's
    /// least.
    fn sidebar_room(&self, window: &Window, cx: &Context<Self>) -> f32 {
        let viewport = window.viewport_size().width.as_f32();
        let pane = self
            .front()
            .map(|ws| ws.read(cx))
            .filter(|ws| ws.pane_beside())
            .map_or(0., |ws| ws.pane_shown_width(viewport))
            .max(pane::WIDTH_RANGE.0);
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
    /// up, and when the sidebar is hidden or floats.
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

    /// Say how wide the window is: the sidebar floats where it does not dock
    /// ([`docks_in`]). The floating sidebar is closed whenever the window
    /// crosses that width, either way.
    pub(super) fn set_width(&mut self, width: f32) {
        let floats = !docks_in(width, self.sidebar_dragged);
        if floats != self.floats {
            self.floats = floats;
            self.float_open = false;
        }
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

/// Whether a sidebar `sidebar` wide docks beside the session in a window
/// `viewport` wide (`app.md` §7): it leaves the transcript its least and a
/// pane its least beside it, so opening the pane never moves the sidebar.
/// Narrower, the sidebar floats over the window when it is shown.
#[must_use]
pub(super) fn docks_in(viewport: f32, sidebar: f32) -> bool {
    viewport >= sidebar + pane::TRANSCRIPT_LEAST + pane::WIDTH_RANGE.0
}

#[cfg(test)]
mod tests {
    use super::docks_in;

    #[test]
    fn the_sidebar_docks_while_the_transcript_and_a_pane_fit_beside_it() {
        // 260 + 360 + 320.
        assert!(docks_in(940., 260.));
        assert!(!docks_in(939., 260.));
        assert!(!docks_in(680., 260.), "the narrowest window floats it");
        // A sidebar dragged wider docks from a wider window.
        assert!(!docks_in(1000., 420.));
        assert!(docks_in(1100., 420.));
    }
}
