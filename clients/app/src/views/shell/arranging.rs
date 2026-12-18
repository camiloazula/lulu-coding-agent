//! Arranging the sidebar (`app.md` §7): the width of what the window draws
//! left of the session in front, whether the sidebar docks beside the session
//! or floats over the window, and whether it is shown.
//!
//! The order of the workspaces is the list the window keeps (`workspaces` in
//! `app-state.json`), and a workspace dragged by its header to another place
//! is the window's to move (`Shell::move_workspace`). Nothing else is arranged
//! by hand: a workspace's sessions are listed by last activity, and the memory
//! capability's order is the tie-break.

use gpui_kit::{Context, MouseButton, MouseMoveEvent, Window};

use super::{sidebar, Shell};
use crate::views::pane;
use crate::window_state::WindowState;

/// Where the sidebar is and how wide: docked beside the session, floating over
/// the window, or hidden. What the window keeps of it is its width and
/// whether it is hidden.
#[derive(Debug)]
pub struct Dock {
    /// `⌘B` hid the docked sidebar.
    hidden: bool,
    /// The sidebar's width as its edge was dragged ([`sidebar::WIDTH`] until
    /// it is), kept between launches.
    dragged: f32,
    /// The sidebar's edge is held: a move sets its width.
    resizing: bool,
    /// The window is too narrow for the sidebar beside the session
    /// ([`docks_in`]): it floats over the window when it is shown. Read
    /// from the window each time it is drawn.
    floats: bool,
    /// The floating sidebar is shown over the window. It closes when a
    /// session is chosen, on `esc`, on a press outside it, and when the window
    /// is wide enough to dock it again.
    float_open: bool,
}

impl Dock {
    /// The sidebar as the last launch left it.
    pub(super) fn from_kept(kept: &WindowState) -> Self {
        Self {
            hidden: kept.sidebar_hidden,
            dragged: kept.sidebar_width.map_or(sidebar::WIDTH, |width| {
                width.clamp(sidebar::WIDTH_RANGE.0, sidebar::WIDTH_RANGE.1)
            }),
            resizing: false,
            floats: false,
            float_open: false,
        }
    }

    /// `⌘B` hid the sidebar.
    #[must_use]
    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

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
    pub(in crate::views) fn show(&mut self) {
        if self.floats {
            self.float_open = true;
        } else {
            self.hidden = false;
        }
    }

    /// `⌘B` and the toggles: the docked sidebar hides or comes back; where it
    /// floats, the floating one opens or closes.
    pub(in crate::views) fn toggle(&mut self) {
        if self.floats {
            self.float_open = !self.float_open;
        } else {
            self.hidden = !self.hidden;
        }
    }

    /// Close the floating sidebar, if it is open; whether it was.
    pub(super) fn close_float(&mut self) -> bool {
        std::mem::take(&mut self.float_open)
    }

    /// The sidebar is drawn, docked or floating: its rows are on screen.
    #[must_use]
    pub fn drawn(&self) -> bool {
        if self.floats {
            self.float_open
        } else {
            !self.hidden
        }
    }

    /// The width of what is drawn left of the session in front: the sidebar
    /// at the width its edge was dragged to, or nothing when it is hidden or
    /// floats (a floating sidebar is over the session, not beside it).
    #[must_use]
    pub fn width(&self) -> f32 {
        if self.hidden || self.floats {
            0.
        } else {
            self.dragged
        }
    }

    /// How wide the sidebar is drawn when it floats: the width its edge was
    /// dragged to.
    #[must_use]
    pub(in crate::views) fn float_width(&self) -> f32 {
        self.dragged
    }

    /// The width the window keeps: none while it is the sidebar's own.
    pub(super) fn kept_width(&self) -> Option<f32> {
        ((self.dragged - sidebar::WIDTH).abs() > 0.5).then_some(self.dragged)
    }

    /// The sidebar is shown beside the session: neither hidden nor floating.
    #[must_use]
    pub fn docked(&self) -> bool {
        !self.hidden && !self.floats
    }

    /// Whether the sidebar's edge is drawn: the sidebar is docked. A
    /// floating sidebar does not drag.
    pub(super) fn edge_shown(&self) -> bool {
        self.docked()
    }

    /// The sidebar's edge was pressed: a move now sets its width.
    pub(super) fn hold_edge(&mut self) {
        self.resizing = true;
    }

    /// Set the sidebar's width: within [`sidebar::WIDTH_RANGE`], and never so
    /// wide that the transcript has less than its least beside it (`room`, the
    /// window less the pane and that least). The pane does not move; the
    /// transcript gives. Whether it changed: the window keeps it.
    pub(super) fn drag_to(&mut self, width: f32, room: f32) -> bool {
        let (least, most) = sidebar::WIDTH_RANGE;
        let width = width.min(room).clamp(least, most);
        if (self.dragged - width).abs() > 0.5 {
            self.dragged = width;
            return true;
        }
        false
    }

    /// The most the sidebar may be in a window `viewport` wide: the window
    /// less the pane beside the transcript, `pane` wide (a pane's least when
    /// none is open, so a drag never takes the sidebar past where it docks),
    /// and the transcript's least.
    pub(super) fn room(viewport: f32, pane: f32) -> f32 {
        viewport - pane.max(pane::WIDTH_RANGE.0) - pane::TRANSCRIPT_LEAST
    }

    /// The edge was double clicked: the sidebar goes back to its own width,
    /// or as near it as the `room` allows. Whether it changed.
    pub(super) fn reset_width(&mut self, room: f32) -> bool {
        self.drag_to(sidebar::WIDTH, room)
    }

    /// The pointer moved: whether the sidebar's edge is still held, so the
    /// sidebar is as wide as the pointer is from the window's left edge. The
    /// hold ends when the button is up, and when the sidebar is hidden or
    /// floats.
    pub(super) fn drag_edge(&mut self, event: &MouseMoveEvent) -> bool {
        if !self.resizing {
            return false;
        }
        if event.pressed_button != Some(MouseButton::Left) || !self.edge_shown() {
            self.resizing = false;
            return false;
        }
        true
    }

    /// The pointer was let go: the edge is dropped. Whether it was held.
    pub(super) fn drop_edge(&mut self) -> bool {
        std::mem::take(&mut self.resizing)
    }

    /// Say how wide the window is: the sidebar floats where it does not dock
    /// ([`docks_in`]). The floating sidebar is closed whenever the window
    /// crosses that width, either way.
    pub(super) fn set_width(&mut self, width: f32) {
        let floats = !docks_in(width, self.dragged);
        if floats != self.floats {
            self.floats = floats;
            self.float_open = false;
        }
    }
}

impl Shell {
    /// Where the sidebar is and how wide.
    #[must_use]
    pub fn dock(&self) -> &Dock {
        &self.dock
    }

    /// Close the floating sidebar, if it is open.
    pub(in crate::views) fn close_float(&mut self, cx: &mut Context<Self>) {
        if self.dock.close_float() {
            cx.notify();
        }
    }

    /// The sidebar's edge was pressed: a move now sets its width.
    pub(in crate::views) fn hold_sidebar_edge(&mut self) {
        self.dock.hold_edge();
    }

    /// Set the sidebar's width ([`Dock::drag_to`]), kept a moment later.
    pub(super) fn set_sidebar_drag_width(&mut self, width: f32, room: f32, cx: &mut Context<Self>) {
        if self.dock.drag_to(width, room) {
            self.keep_soon(cx);
            cx.notify();
        }
    }

    /// The most the sidebar may be in this window ([`Dock::room`]), beside
    /// the pane of the session in front.
    fn sidebar_room(&self, window: &Window, cx: &Context<Self>) -> f32 {
        let viewport = window.viewport_size().width.as_f32();
        let pane = self
            .sessions
            .front()
            .map(|session_view| session_view.read(cx))
            .filter(|session_view| session_view.pane_beside())
            .map_or(0., |session_view| session_view.pane_shown_width(viewport));
        Dock::room(viewport, pane)
    }

    /// The edge was double clicked: the sidebar goes back to its own width,
    /// or as near it as the room allows.
    pub(in crate::views) fn reset_sidebar_width(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let room = self.sidebar_room(window, cx);
        if self.dock.reset_width(room) {
            self.keep_soon(cx);
            cx.notify();
        }
    }

    /// The pointer moved while the sidebar's edge is held
    /// ([`Dock::drag_edge`]): the sidebar is as wide as the pointer is from
    /// the window's left edge, leaving the transcript its room beside the
    /// pane.
    pub(super) fn drag_sidebar_edge(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.dock.drag_edge(event) {
            return;
        }
        let room = self.sidebar_room(window, cx);
        self.set_sidebar_drag_width(event.position.x.as_f32(), room, cx);
    }

    /// The pointer was let go: the sidebar's edge is dropped.
    pub(super) fn drop_sidebar_edge(&mut self, cx: &mut Context<Self>) {
        if self.dock.drop_edge() {
            cx.notify();
        }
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
    use super::*;

    /// A table of steps, and where the sidebar is after each.
    #[test]
    fn the_dock_hides_floats_and_takes_the_width_its_edge_is_dragged_to() {
        let mut dock = Dock::from_kept(&WindowState::default());
        assert!(dock.docked() && dock.drawn() && !dock.is_hidden());
        assert!((dock.width() - sidebar::WIDTH).abs() < 0.5);
        assert_eq!(dock.kept_width(), None);
        dock.toggle();
        assert!(dock.is_hidden() && !dock.drawn() && dock.width() == 0.);
        dock.show();
        assert!(dock.docked());
        dock.set_width(800.);
        assert!(dock.floats() && !dock.float_open() && !dock.drawn());
        dock.toggle();
        assert!(dock.float_open() && dock.drawn() && dock.width() == 0.);
        assert!(dock.close_float());
        assert!(!dock.close_float(), "closed already");
        dock.show();
        dock.set_width(1_200.);
        assert!(dock.docked() && !dock.float_open(), "crossing closes it");
        assert!(dock.drag_to(300., 1_000.));
        assert!(!dock.drag_to(300.2, 1_000.), "under half a pixel");
        assert_eq!(dock.kept_width(), Some(300.));
        assert!(dock.drag_to(900., 250.));
        assert!((dock.width() - 250.).abs() < 0.5, "the room gives");
        assert!(dock.reset_width(1_000.));
        assert_eq!(dock.kept_width(), None);
        assert!(!dock.drop_edge(), "never held");
        dock.hold_edge();
        assert!(dock.drop_edge());
    }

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
