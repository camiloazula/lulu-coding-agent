//! The cell diff: no deprecated skip, an unchanged frame, and wide cells' trailing clear.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
};

use super::*;

#[test]
fn diff_uses_cell_diff_option_skip_without_deprecated_skip() {
    let previous = Buffer::with_lines(["abc"]);
    let mut next = Buffer::with_lines(["   "]);
    next.content[1].set_diff_option(CellDiffOption::Skip);

    let updates = diff_buffers(&previous, &next);

    assert!(
        updates
            .iter()
            .any(|command| matches!(command, DrawCommand::Put { x: 0, y: 0, .. })),
        "left cell should be redrawn"
    );
    assert!(
        !updates
            .iter()
            .any(|command| matches!(command, DrawCommand::Put { x: 1, y: 0, .. })),
        "skip cell must not be redrawn"
    );
    assert!(
        updates
            .iter()
            .any(|command| matches!(command, DrawCommand::ClearToEnd { x: 2, y: 0, .. })),
        "clear optimization should start after the skip cell"
    );
}

/// An unchanged frame writes nothing, not even the rows' trailing
/// clears: each moves the cursor, which restarts its blink. A row that
/// changed is still cleared past its last cell.
#[test]
fn an_unchanged_frame_is_no_command() {
    let lines = ["> hi  ", "      ", "esc   "];
    let previous = Buffer::with_lines(lines);
    assert!(diff_buffers(&previous, &Buffer::with_lines(lines)).is_empty());

    let next = Buffer::with_lines(["> h   ", "      ", "esc   "]);
    let updates = diff_buffers(&previous, &next);
    assert!(
        matches!(
            updates.as_slice(),
            [DrawCommand::ClearToEnd { x: 3, y: 0, .. }]
        ),
        "{updates:?}"
    );
}

#[test]
fn diff_preserves_ratatui_wide_cell_trailing_clear() {
    let rect = Rect::new(0, 0, 2, 1);
    let mut previous = Buffer::empty(rect);
    previous.set_string(0, 0, "＋", Style::new().bg(Color::Blue));
    let next = Buffer::empty(rect);

    let updates = diff_buffers(&previous, &next);

    assert!(
        updates
            .iter()
            .any(|command| matches!(command, DrawCommand::Put { x: 0, y: 0, cell } if cell.symbol() == " ")),
        "main cell should be redrawn as a blank"
    );
    assert!(
        updates.iter().any(|command| matches!(
            command,
            DrawCommand::ClearToEnd {
                x: 1,
                y: 0,
                bg: Color::Reset
            }
        )),
        "trailing cell should be cleared by the row clear optimization"
    );
}
