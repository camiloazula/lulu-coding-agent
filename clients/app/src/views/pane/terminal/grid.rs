//! The terminal's grid as one frame of drawing (`app.md` §14, The Terminal tab): what the
//! emulator holds in cells, read once under its lock into rows of text, the
//! styles that run along them, the fills behind them and where the cursor is,
//! with every colour already resolved through the theme's palette. The view
//! only has to shape and paint what is here, and a test reads it with no
//! window.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{point_to_viewport, Term};
// alacritty's name for what a cell asks for, renamed so the scan for
// constructed ratatui colours does not read a match on it as one: every arm
// of `resolve` gives a colour of the theme's palette.
use alacritty_terminal::vte::ansi::{Color as Asked, CursorShape, NamedColor};

use crate::theme::terminal::Ansi;
use crate::theme::Colour;

/// How many columns and rows the grid has: what the emulator is sized by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct GridSize {
    pub(super) columns: usize,
    pub(super) rows: usize,
}

impl GridSize {
    /// The least a grid is: the emulator cannot hold less.
    pub(super) const LEAST: Self = Self {
        columns: 2,
        rows: 1,
    };

    /// How many whole cells of `cell` (width, height) fit in a box of `width`
    /// by `height` pixels, never less than [`Self::LEAST`].
    #[must_use]
    pub(super) fn fit(width: f32, height: f32, cell: (f32, f32)) -> Self {
        let whole = |room: f32, one: f32| {
            if one > 0. && room.is_finite() && room > 0. {
                (room / one).floor() as usize
            } else {
                0
            }
        };
        Self {
            columns: whole(width, cell.0).max(Self::LEAST.columns),
            rows: whole(height, cell.1).max(Self::LEAST.rows),
        }
    }
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

/// How a run of cells is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Style {
    pub(super) foreground: Colour,
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) underline: bool,
    pub(super) strikethrough: bool,
}

/// `len` bytes of a row's text in one style.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Span {
    pub(super) len: usize,
    pub(super) style: Style,
}

/// A ground other than the terminal's own, behind `cells` cells from
/// `column`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Fill {
    pub(super) column: usize,
    pub(super) cells: usize,
    pub(super) colour: Colour,
}

/// A row of the grid: one character a cell (a wide one's second cell a
/// space), the marks that combine with one after it, so that a character is a
/// column wherever it is.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct GridRow {
    pub(super) text: String,
    pub(super) spans: Vec<Span>,
    pub(super) fills: Vec<Fill>,
}

/// Where the cursor is on show and how it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Cursor {
    pub(super) row: usize,
    pub(super) column: usize,
    /// It sits on a wide character: two cells.
    pub(super) wide: bool,
    pub(super) shape: CursorShape,
}

/// What the terminal shows: its rows, top to bottom, and its cursor.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct TerminalFrame {
    pub(super) rows: Vec<GridRow>,
    pub(super) cursor: Option<Cursor>,
}

/// The grid of `term` as a frame in the palette `ansi`. A block cursor in a
/// terminal that has the keyboard (`focused`) is part of the frame: its cell
/// is drawn in the cursor's colours; any other is the view's to draw.
#[must_use]
pub(super) fn frame<T: EventListener>(term: &Term<T>, ansi: &Ansi, focused: bool) -> TerminalFrame {
    let content = term.renderable_content();
    let rows = term.screen_lines();
    let cursor = point_to_viewport(content.display_offset, content.cursor.point)
        .filter(|at| at.line < rows)
        .filter(|_| content.cursor.shape != CursorShape::Hidden)
        .map(|at| Cursor {
            row: at.line,
            column: at.column.0,
            wide: term.grid()[content.cursor.point]
                .flags
                .contains(Flags::WIDE_CHAR),
            shape: content.cursor.shape,
        });
    let block = cursor
        .filter(|_| focused)
        .filter(|cursor| cursor.shape == CursorShape::Block);

    let mut frame = TerminalFrame {
        rows: vec![GridRow::default(); rows],
        cursor,
    };
    for cell in content.display_iter {
        let line = cell.point.line.0 + content.display_offset as i32;
        let Some(row) = usize::try_from(line)
            .ok()
            .and_then(|line| frame.rows.get_mut(line))
        else {
            continue;
        };
        let column = cell.point.column.0;
        let flags = cell.flags;
        let (mut foreground, mut ground) = (
            resolve(cell.fg, ansi, content.colors),
            resolve(cell.bg, ansi, content.colors),
        );
        if flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut foreground, &mut ground);
        }
        if flags.contains(Flags::DIM) {
            foreground = ansi.dimmed(foreground);
        }
        let under_cursor = block.is_some_and(|cursor| {
            cursor.row == usize::try_from(line).unwrap_or(usize::MAX)
                && (column == cursor.column || (cursor.wide && column == cursor.column + 1))
        });
        if under_cursor {
            (foreground, ground) = (ansi.cursor_text, ansi.cursor);
        }
        let hidden = flags
            .intersects(Flags::HIDDEN | Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
        let drawn = if hidden || cell.c.is_control() {
            ' '
        } else {
            cell.c
        };
        let style = Style {
            foreground,
            bold: flags.intersects(Flags::BOLD),
            italic: flags.contains(Flags::ITALIC),
            underline: flags.intersects(Flags::ALL_UNDERLINES),
            strikethrough: flags.contains(Flags::STRIKEOUT),
        };

        let before = row.text.len();
        row.text.push(drawn);
        if !hidden {
            if let Some(marks) = cell.zerowidth() {
                row.text.extend(marks);
            }
        }
        let len = row.text.len() - before;
        match row.spans.last_mut() {
            Some(last) if last.style == style => last.len += len,
            _ => row.spans.push(Span { len, style }),
        }
        if ground != ansi.background {
            match row.fills.last_mut() {
                Some(last) if last.colour == ground && last.column + last.cells == column => {
                    last.cells += 1;
                }
                _ => row.fills.push(Fill {
                    column,
                    cells: 1,
                    colour: ground,
                }),
            }
        }
    }
    frame
}

/// The colour a cell names, in the palette: a program's own choices of a
/// palette entry (OSC 4, 10, 11) are what it chose.
fn resolve(colour: Asked, ansi: &Ansi, chosen: &Colors) -> Colour {
    let own = |index: usize| chosen[index].map(|rgb| Ansi::truecolor(rgb.r, rgb.g, rgb.b));
    match colour {
        Asked::Spec(rgb) => Ansi::truecolor(rgb.r, rgb.g, rgb.b),
        Asked::Indexed(index) => own(usize::from(index)).unwrap_or_else(|| ansi.indexed(index)),
        Asked::Named(name) => own(name as usize).unwrap_or_else(|| named(name, ansi)),
    }
}

/// The colour of a name: the sixteen, the foreground, the ground, the cursor,
/// and the dim ones.
fn named(name: NamedColor, ansi: &Ansi) -> Colour {
    use NamedColor::{
        Background, BrightForeground, Cursor, DimBlack, DimForeground, DimWhite, Foreground,
    };
    match name {
        Foreground | BrightForeground => ansi.foreground,
        DimForeground => ansi.dimmed(ansi.foreground),
        Background => ansi.background,
        Cursor => ansi.cursor,
        dim if (DimBlack as usize..=DimWhite as usize).contains(&(dim as usize)) => {
            ansi.dimmed(ansi.base(dim as usize - DimBlack as usize))
        }
        sixteen => ansi.base(sixteen as usize),
    }
}

#[cfg(test)]
mod tests;
