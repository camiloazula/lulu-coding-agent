//! Cell-level diff renderer.
//!
//! Two-step pipeline:
//!
//!   1. [`diff_buffers`] compares the previous frame's buffer against
//!      the next frame's buffer and emits the minimum set of
//!      [`DrawCommand`]s (per-cell `Put`s + one trailing `ClearToEnd`
//!      per row of trailing spaces).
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
    buffer::{Buffer, Cell},
    layout::Position,
    style::{Color, Modifier},
};
use unicode_width::UnicodeWidthStr;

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
/// This is essentially Codex's `diff_buffers` with one simplification: we use
/// `UnicodeWidthStr::width` directly instead of stripping OSC sequences. We
/// don't emit OSC 8 hyperlinks anywhere in our render pipeline, so the OSC
/// stripping is dead weight.
#[allow(
    deprecated,
    reason = "ratatui 0.30.0 exposes only Cell::skip; newer patch releases deprecate it in favor of CellDiffOption"
)]
pub(super) fn diff_buffers(a: &Buffer, b: &Buffer) -> Vec<DrawCommand> {
    let previous_buffer = &a.content;
    let next_buffer = &b.content;

    let mut updates = vec![];
    let mut last_nonblank_columns = vec![0u16; a.area.height as usize];
    for y in 0..a.area.height {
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
            let width = cell.symbol().width();
            if cell.symbol() != " " || cell.bg != bg || cell.modifier != Modifier::empty() {
                last_nonblank_column = column + width.saturating_sub(1);
            }
            column += width.max(1);
        }

        if last_nonblank_column + 1 < row.len() {
            let (x, y) = a.pos_of(row_start + last_nonblank_column + 1);
            updates.push(DrawCommand::ClearToEnd { x, y, bg });
        }

        last_nonblank_columns[y as usize] = last_nonblank_column as u16;
    }

    // Per-cell diff, with wide-char invalidation handling.
    let mut invalidated: usize = 0;
    let mut to_skip: usize = 0;
    for (i, (current, previous)) in next_buffer.iter().zip(previous_buffer.iter()).enumerate() {
        if !current.skip && (current != previous || invalidated > 0) && to_skip == 0 {
            let (x, y) = a.pos_of(i);
            let row = i / a.area.width as usize;
            if x <= last_nonblank_columns[row] {
                updates.push(DrawCommand::Put {
                    x,
                    y,
                    cell: next_buffer[i].clone(),
                });
            }
        }
        to_skip = current.symbol().width().saturating_sub(1);
        let affected_width = std::cmp::max(current.symbol().width(), previous.symbol().width());
        invalidated = std::cmp::max(affected_width, invalidated).saturating_sub(1);
    }
    updates
}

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
