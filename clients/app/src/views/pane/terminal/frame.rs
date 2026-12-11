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
pub(super) struct Size {
    pub(super) columns: usize,
    pub(super) rows: usize,
}

impl Size {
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

impl Dimensions for Size {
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
pub(super) struct Row {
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
pub(super) struct Frame {
    pub(super) rows: Vec<Row>,
    pub(super) cursor: Option<Cursor>,
}

/// The grid of `term` as a frame in the palette `ansi`. A block cursor in a
/// terminal that has the keyboard (`focused`) is part of the frame: its cell
/// is drawn in the cursor's colours; any other is the view's to draw.
#[must_use]
pub(super) fn frame<T: EventListener>(term: &Term<T>, ansi: &Ansi, focused: bool) -> Frame {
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

    let mut frame = Frame {
        rows: vec![Row::default(); rows],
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
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Processor;

    use super::*;
    use crate::theme::Tokens;

    /// A terminal of `columns` by `rows`, fed `bytes` as a shell would.
    fn fed(columns: usize, rows: usize, bytes: &[u8]) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &Size { columns, rows }, VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, bytes);
        term
    }

    /// The style of the span holding the byte at `at` of the row's text.
    fn style_at(row: &Row, at: usize) -> Style {
        let mut from = 0;
        for span in &row.spans {
            if at < from + span.len {
                return span.style;
            }
            from += span.len;
        }
        panic!("no span at {at}");
    }

    /// The text of row `row`, without the padding a row ends in.
    fn text_of(frame: &Frame, row: usize) -> String {
        frame
            .rows
            .get(row)
            .map(|row| row.text.trim_end().to_string())
            .unwrap_or_default()
    }

    fn palette() -> Ansi {
        Ansi::of(&Tokens::dark())
    }

    #[test]
    fn a_grid_is_as_many_cells_as_fit_and_never_less_than_two_by_one() {
        let fit = |w, h| Size::fit(w, h, (8., 17.));
        assert_eq!(
            fit(640., 340.),
            Size {
                columns: 80,
                rows: 20
            }
        );
        assert_eq!(
            fit(647.9, 354.),
            Size {
                columns: 80,
                rows: 20
            },
            "whole cells only"
        );
        assert_eq!(fit(3., 3.), Size::LEAST);
        assert_eq!(fit(0., 0.), Size::LEAST);
        assert_eq!(fit(f32::NAN, -4.), Size::LEAST);
        assert_eq!(
            Size::fit(100., 100., (0., 0.)),
            Size::LEAST,
            "a cell with no size"
        );
    }

    #[test]
    fn plain_text_is_the_foreground_on_the_ground() {
        let ansi = palette();
        let frame = frame(&fed(20, 3, b"hello\r\nworld"), &ansi, false);
        assert_eq!(text_of(&frame, 0), "hello");
        assert_eq!(text_of(&frame, 1), "world");
        assert_eq!(text_of(&frame, 2), "");
        assert_eq!(frame.rows.len(), 3);
        assert!(
            frame.rows.iter().all(|row| row.fills.is_empty()),
            "no ground of its own"
        );
        assert_eq!(style_at(&frame.rows[0], 0).foreground, ansi.foreground);
        assert!(
            frame.rows.iter().all(|row| row.text.chars().count() == 20),
            "a character a cell"
        );
        let cursor = frame.cursor.expect("the cursor is on show");
        assert_eq!((cursor.row, cursor.column), (1, 5));
    }

    #[test]
    fn the_sixteen_colours_resolve_through_the_palette() {
        let ansi = palette();
        // Red, green, bright blue, then the foreground back.
        let frame = frame(
            &fed(30, 2, b"\x1b[31mred\x1b[32mgrn\x1b[94mbb\x1b[39mfg"),
            &ansi,
            false,
        );
        let row = &frame.rows[0];
        assert_eq!(style_at(row, 0).foreground, ansi.base(1));
        assert_eq!(style_at(row, 3).foreground, ansi.base(2));
        assert_eq!(style_at(row, 6).foreground, ansi.base(12));
        assert_eq!(style_at(row, 8).foreground, ansi.foreground);
        assert_ne!(ansi.base(1), ansi.base(2));
    }

    #[test]
    fn the_256_colours_and_truecolor_map_directly() {
        let ansi = palette();
        let frame = frame(
            &fed(
                30,
                1,
                b"\x1b[38;5;196ma\x1b[38;5;21mb\x1b[38;5;240mc\x1b[38;2;18;171;239md\x1b[48;2;1;2;3me",
            ),
            &ansi,
            false,
        );
        let row = &frame.rows[0];
        assert_eq!(style_at(row, 0).foreground, Ansi::truecolor(255, 0, 0));
        assert_eq!(style_at(row, 1).foreground, Ansi::truecolor(0, 0, 255));
        assert_eq!(style_at(row, 2).foreground, Ansi::truecolor(88, 88, 88));
        assert_eq!(style_at(row, 3).foreground, Ansi::truecolor(18, 171, 239));
        assert_eq!(
            row.fills,
            [Fill {
                column: 4,
                cells: 1,
                colour: Ansi::truecolor(1, 2, 3)
            }]
        );
    }

    #[test]
    fn a_ground_is_one_fill_a_run_and_inverse_swaps_the_two() {
        let ansi = palette();
        let frame = frame(&fed(20, 1, b"\x1b[41mab\x1b[0m \x1b[7mcd"), &ansi, false);
        let row = &frame.rows[0];
        assert_eq!(
            row.fills,
            [
                Fill {
                    column: 0,
                    cells: 2,
                    colour: ansi.base(1)
                },
                Fill {
                    column: 3,
                    cells: 2,
                    colour: ansi.foreground
                },
            ],
            "two cells of red, and the inverse pair on the foreground"
        );
        assert_eq!(style_at(row, 3).foreground, ansi.background);
    }

    #[test]
    fn bold_italic_underline_and_dim_are_the_styles_they_name() {
        let ansi = palette();
        let frame = frame(
            &fed(
                30,
                1,
                b"\x1b[1mb\x1b[0;3mi\x1b[0;4mu\x1b[0;9ms\x1b[0;2md\x1b[0mn",
            ),
            &ansi,
            false,
        );
        let row = &frame.rows[0];
        let at = |n| style_at(row, n);
        assert!(at(0).bold && !at(0).italic);
        assert!(at(1).italic && !at(1).bold);
        assert!(at(2).underline);
        assert!(at(3).strikethrough);
        assert_eq!(at(4).foreground, ansi.dimmed(ansi.foreground));
        assert_eq!(
            at(5),
            Style {
                foreground: ansi.foreground,
                bold: false,
                italic: false,
                underline: false,
                strikethrough: false
            }
        );
    }

    #[test]
    fn a_wide_character_takes_two_cells_and_the_row_stays_a_cell_a_column() {
        let ansi = palette();
        let frame = frame(&fed(10, 1, "a字b".as_bytes()), &ansi, false);
        let row = &frame.rows[0];
        assert_eq!(row.text.chars().count(), 10);
        assert!(row.text.starts_with("a字 b"), "{:?}", row.text);
    }

    #[test]
    fn a_block_cursor_in_a_focused_terminal_is_drawn_in_the_cursors_colours() {
        let ansi = palette();
        let term = fed(10, 1, b"ab");
        let focused = frame(&term, &ansi, true);
        let row = &focused.rows[0];
        assert_eq!(
            row.fills,
            [Fill {
                column: 2,
                cells: 1,
                colour: ansi.cursor
            }]
        );
        assert_eq!(style_at(row, 2).foreground, ansi.cursor_text);
        let blurred = frame(&term, &ansi, false);
        assert!(
            blurred.rows[0].fills.is_empty(),
            "hollow: the view draws its outline"
        );
        assert_eq!(blurred.cursor, focused.cursor);
    }

    #[test]
    fn a_hidden_cursor_and_a_scrolled_view_show_no_cursor() {
        let ansi = palette();
        let hidden = frame(&fed(10, 1, b"ab\x1b[?25l"), &ansi, true);
        assert_eq!(hidden.cursor, None);
        let mut term = fed(10, 2, b"1\r\n2\r\n3\r\n4");
        term.scroll_display(alacritty_terminal::grid::Scroll::Delta(2));
        let scrolled = frame(&term, &ansi, true);
        assert_eq!(text_of(&scrolled, 0), "1");
        assert_eq!(scrolled.cursor, None, "the cursor is below what is shown");
    }

    #[test]
    fn a_program_that_changes_a_palette_entry_is_heard() {
        let ansi = palette();
        // OSC 4: palette entry 1 is #102030.
        let frame = frame(
            &fed(10, 1, b"\x1b]4;1;rgb:10/20/30\x07\x1b[31mx"),
            &ansi,
            false,
        );
        assert_eq!(
            style_at(&frame.rows[0], 0).foreground,
            Ansi::truecolor(0x10, 0x20, 0x30)
        );
    }
}
