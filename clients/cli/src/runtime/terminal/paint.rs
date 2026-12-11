//! Cell-level diff renderer.
//!
//! Two-step pipeline:
//!
//!   1. [`diff_buffers`] compares the previous frame's buffer against
//!      the next frame's buffer and emits the minimum set of
//!      [`DrawCommand`]s (per-cell `Put`s + one trailing `ClearToEnd`
//!      per changed row of trailing spaces; an unchanged frame is none).
//!   2. [`draw`] streams those commands to the writer, batching cursor
//!      moves (skipping `MoveTo` when the next cell is just to the right
//!      of the last write) and emitting SGR colour/modifier changes
//!      only when they differ from the active state.
//!
//! This is the hot path: it runs once per `Terminal::draw` call and
//! produces the actual ANSI bytes sent to the user's terminal.

use std::io::{self, Write};

use crossterm::{
    cursor::MoveTo,
    queue,
    style::{
        Color as CColor, Colors, Print, SetAttribute, SetBackgroundColor, SetColors,
        SetForegroundColor,
    },
    terminal::{Clear as TerminalClear, ClearType as CrosstermClearType},
};
use ratatui::{
    backend::IntoCrossterm,
    buffer::{Buffer, Cell, CellDiffOption, CellWidth},
    layout::Position,
    style::{Color, Modifier},
};

use super::style::ModifierDiff;

#[derive(Debug)]
pub(super) enum DrawCommand {
    Put { x: u16, y: u16, cell: Cell },
    ClearToEnd { x: u16, y: u16, bg: Color },
}

impl DrawCommand {
    pub(super) fn is_put(&self) -> bool {
        matches!(self, DrawCommand::Put { .. })
    }
}

/// Diff `previous` against `next` and produce the minimum set of put/clear
/// commands required to bring the terminal display into sync with `next`.
///
/// Per-cell differences come from Ratatui's current [`Buffer::diff_iter`]
/// implementation so this custom renderer inherits upstream width,
/// [`CellDiffOption`], and wide-cell fixes. We only add a row-level
/// `ClearToEnd` compression pass for trailing blank runs.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn diff_buffers(a: &Buffer, b: &Buffer) -> Vec<DrawCommand> {
    let next_buffer = &b.content;

    let mut updates = vec![];
    let rows = a.area.height.min(b.area.height);
    let mut last_nonblank_columns = vec![a.area.x; rows as usize];
    for y in 0..rows {
        let row_start = y as usize * a.area.width as usize;
        let row_end = row_start + a.area.width as usize;
        let row = &next_buffer[row_start..row_end];
        let bg = row.last().map_or(Color::Reset, |cell| cell.bg);

        // Find the rightmost column that still needs explicit drawing. Cells
        // beyond that point are spaces with matching bg + no modifiers, so a
        // single `ClearToEnd` covers them — cheaper than emitting N spaces.
        let mut last_nonblank_column = 0usize;
        let mut column = 0usize;
        while column < row.len() {
            let cell = &row[column];
            let width = cell.cell_width().max(1) as usize;
            if needs_explicit_cell(cell, bg) {
                last_nonblank_column = column
                    .saturating_add(width.saturating_sub(1))
                    .min(row.len() - 1);
            }
            column += width;
        }

        // Only a row that changed is cleared: an unchanged one is already
        // on screen, and a frame that changes nothing must write nothing
        // (the clear moves the cursor, which restarts its blink).
        let changed = a.content[row_start..row_end] != *row;
        if changed && last_nonblank_column + 1 < row.len() {
            let (x, y) = a.pos_of(row_start + last_nonblank_column + 1);
            updates.push(DrawCommand::ClearToEnd { x, y, bg });
        }

        last_nonblank_columns[y as usize] = a.area.x.saturating_add(last_nonblank_column as u16);
    }

    for (x, y, cell) in a.diff_iter(b) {
        let row = y.saturating_sub(a.area.y) as usize;
        if row < last_nonblank_columns.len() && x <= last_nonblank_columns[row] {
            updates.push(DrawCommand::Put {
                x,
                y,
                cell: cell.clone(),
            });
        }
    }
    updates
}

fn needs_explicit_cell(cell: &Cell, row_clear_bg: Color) -> bool {
    cell.symbol() != " "
        || cell.bg != row_clear_bg
        || cell.modifier != Modifier::empty()
        || !matches!(cell.diff_option, CellDiffOption::None)
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn draw<I, W>(writer: &mut W, commands: I) -> io::Result<()>
where
    I: Iterator<Item = DrawCommand>,
    W: Write,
{
    let mut fg = Color::Reset;
    let mut bg = Color::Reset;
    let mut modifier = Modifier::empty();
    let mut last_pos: Option<Position> = None;
    for command in commands {
        let (x, y) = match command {
            DrawCommand::Put { x, y, .. } => (x, y),
            DrawCommand::ClearToEnd { x, y, .. } => (x, y),
        };
        // Skip the MoveTo when the next cell is directly to the right of the
        // last write — the terminal's natural cursor advance already places us
        // there, and avoiding the explicit move shaves a few bytes per cell.
        if !matches!(last_pos, Some(p) if x == p.x + 1 && y == p.y) {
            queue!(writer, MoveTo(x, y))?;
        }
        last_pos = Some(Position { x, y });
        match command {
            DrawCommand::Put { cell, .. } => {
                if cell.modifier != modifier {
                    ModifierDiff {
                        from: modifier,
                        to: cell.modifier,
                    }
                    .queue(writer)?;
                    modifier = cell.modifier;
                }
                if cell.fg != fg || cell.bg != bg {
                    queue!(
                        writer,
                        SetColors(Colors::new(
                            cell.fg.into_crossterm(),
                            cell.bg.into_crossterm()
                        ))
                    )?;
                    fg = cell.fg;
                    bg = cell.bg;
                }
                queue!(writer, Print(cell.symbol()))?;
            }
            DrawCommand::ClearToEnd { bg: clear_bg, .. } => {
                queue!(writer, SetAttribute(crossterm::style::Attribute::Reset))?;
                modifier = Modifier::empty();
                queue!(writer, SetBackgroundColor(clear_bg.into_crossterm()))?;
                bg = clear_bg;
                queue!(writer, TerminalClear(CrosstermClearType::UntilNewLine))?;
            }
        }
    }
    queue!(
        writer,
        SetForegroundColor(CColor::Reset),
        SetBackgroundColor(CColor::Reset),
        SetAttribute(crossterm::style::Attribute::Reset),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use ratatui::{
        buffer::Buffer,
        layout::Rect,
        style::{Color, Style},
    };

    use super::*;

    #[test]
    fn diff_uses_cell_diff_option_skip_without_deprecated_skip() {
        let prev = Buffer::with_lines(["abc"]);
        let mut next = Buffer::with_lines(["   "]);
        next.content[1].set_diff_option(CellDiffOption::Skip);

        let updates = diff_buffers(&prev, &next);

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
        let prev = Buffer::with_lines(lines);
        assert!(diff_buffers(&prev, &Buffer::with_lines(lines)).is_empty());

        let next = Buffer::with_lines(["> h   ", "      ", "esc   "]);
        let updates = diff_buffers(&prev, &next);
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
        let mut prev = Buffer::empty(rect);
        prev.set_string(0, 0, "＋", Style::new().bg(Color::Blue));
        let next = Buffer::empty(rect);

        let updates = diff_buffers(&prev, &next);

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
}
