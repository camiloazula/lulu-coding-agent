//! Per-draw "what should the frame look like" view.
//!
//! `Frame` is the API surface widgets see during `InlineTerminal::draw`. It
//! owns a mutable borrow of the *current* buffer plus the per-frame
//! cursor target so a render closure can write cells and call
//! `set_cursor_position` without seeing the diff machinery underneath.

use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    widgets::Widget,
};

/// A consistent view into the terminal state for rendering a single frame.
///
/// API surface mirrors `ratatui::Frame` for the methods we actually use:
/// `area()`, `render_widget()`, `set_cursor_position()`.
pub(crate) struct Frame<'a> {
    /// Where the cursor should be after drawing this frame. `None` ⇒ hidden.
    pub(super) cursor_position: Option<Position>,
    /// The area of the viewport (stable across this frame).
    pub(super) viewport_area: Rect,
    /// The buffer that this frame draws into.
    pub(super) buffer: &'a mut Buffer,
}

impl Frame<'_> {
    /// A frame over a caller-owned buffer, for rendering tests: what a panel
    /// draws lands in `buffer`, where a test reads it back as text.
    #[cfg(test)]
    pub(crate) fn for_test(buffer: &mut Buffer) -> Frame<'_> {
        Frame {
            cursor_position: None,
            viewport_area: buffer.area,
            buffer,
        }
    }

    /// Where the last `set_cursor_position` asked the cursor to go, so a
    /// rendering test can draw the caret where the terminal would.
    #[cfg(test)]
    pub(crate) const fn cursor_position(&self) -> Option<Position> {
        self.cursor_position
    }

    /// The viewport area for this frame.
    pub(crate) const fn area(&self) -> Rect {
        self.viewport_area
    }

    /// Render a [`Widget`] into the current buffer.
    pub(crate) fn render_widget<W: Widget>(&mut self, widget: W, area: Rect) {
        widget.render(area, self.buffer);
    }

    /// After drawing, place the cursor at `position` (and make it visible).
    pub(crate) fn set_cursor_position<P: Into<Position>>(&mut self, position: P) {
        self.cursor_position = Some(position.into());
    }
}
