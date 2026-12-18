//! The pane's edge: the width it was dragged to, kept between launches,
//! and the drag that sets it while the edge is held.

use gpui_kit::{Context, MouseButton, Window};

use super::{TRANSCRIPT_LEAST, WIDTH, WIDTH_RANGE};
use crate::views::SessionView;

/// The pane's edge: how wide it was dragged to, and whether the edge is
/// held.
pub(in crate::views) struct PaneEdge {
    /// How wide it is beside the transcript.
    width: f32,
    /// The edge is being dragged.
    resizing: bool,
}

impl Default for PaneEdge {
    fn default() -> Self {
        Self {
            width: WIDTH,
            resizing: false,
        }
    }
}

impl PaneEdge {
    /// The width it was dragged to.
    const fn width(&self) -> f32 {
        self.width
    }

    /// How wide it is drawn with `room` beside it: the width it was dragged
    /// to, at most `room`, never under its least.
    fn shown_width(&self, room: f32) -> f32 {
        self.width.min(room).max(WIDTH_RANGE.0)
    }

    /// Take `width`, within what it may be; whether it changed.
    fn set_width(&mut self, width: f32) -> bool {
        let width = width.clamp(WIDTH_RANGE.0, WIDTH_RANGE.1);
        if (self.width - width).abs() > 0.5 {
            self.width = width;
            return true;
        }
        false
    }

    /// Whether the edge is held and dragged.
    const fn is_resizing(&self) -> bool {
        self.resizing
    }

    /// The edge is held.
    pub(super) const fn hold(&mut self) {
        self.resizing = true;
    }

    /// The edge is let go; whether it was held.
    const fn let_go(&mut self) -> bool {
        std::mem::replace(&mut self.resizing, false)
    }
}

impl SessionView {
    /// The width the pane was dragged to: what the window keeps.
    #[must_use]
    pub fn pane_width(&self) -> f32 {
        self.pane.edge.width()
    }

    /// How wide the pane is drawn beside the transcript in a window of
    /// `viewport`: the width it was dragged to, less what the transcript
    /// needs for its least beside a sidebar widened while this pane was
    /// closed or in another session; never under the pane's own least.
    #[must_use]
    pub fn pane_shown_width(&self, viewport: f32) -> f32 {
        let room = viewport - self.sidebar_width() - TRANSCRIPT_LEAST;
        self.pane.edge.shown_width(room)
    }

    /// Set the pane's width, within what it may be.
    pub fn set_pane_width(&mut self, width: f32, cx: &mut Context<Self>) {
        if self.pane.edge.set_width(width) {
            cx.notify();
        }
    }

    /// The pointer moved while the pane's edge is held: the pane is as wide
    /// as the window is from the pointer to its right edge, leaving the
    /// transcript room.
    pub(in crate::views) fn drag_pane_edge(
        &mut self,
        event: &gpui_kit::MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.pane.edge.is_resizing() {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.pane.edge.let_go();
            return;
        }
        let viewport = window.viewport_size().width.as_f32();
        let room = viewport - self.sidebar_width() - TRANSCRIPT_LEAST;
        self.set_pane_width((viewport - event.position.x.as_f32()).min(room), cx);
    }

    /// Whether the pane's edge is held and dragged.
    pub(in crate::views) const fn pane_resizing(&self) -> bool {
        self.pane.edge.is_resizing()
    }

    /// The pointer was let go: the edge is dropped.
    pub(in crate::views) fn drop_pane_edge(&mut self, cx: &mut Context<Self>) {
        if self.pane.edge.let_go() {
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The edge keeps a width within its range, says when it moved, and is
    /// let go once.
    #[test]
    fn the_edge_keeps_its_width_in_range_and_is_let_go_once() {
        let mut edge = PaneEdge::default();
        assert!(!edge.set_width(WIDTH + 0.4), "under half a pixel");
        assert!(edge.set_width(10_000.));
        assert!((edge.width() - WIDTH_RANGE.1).abs() < f32::EPSILON);
        assert!((edge.shown_width(400.) - 400.).abs() < f32::EPSILON);
        assert!((edge.shown_width(0.) - WIDTH_RANGE.0).abs() < f32::EPSILON);
        edge.hold();
        assert!(edge.is_resizing() && edge.let_go() && !edge.let_go());
    }
}
