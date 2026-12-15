//! The terminal's frame: its grid, colours, grounds, styles, wide characters, the cursor.

#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use alacritty_terminal::event::VoidListener;
use alacritty_terminal::term::Config;
use alacritty_terminal::vte::ansi::Processor;

use super::*;
use crate::theme::Tokens;

/// A terminal of `columns` by `rows`, fed `bytes` as a shell would.
fn fed(columns: usize, rows: usize, bytes: &[u8]) -> Term<VoidListener> {
    let mut term = Term::new(Config::default(), &GridSize { columns, rows }, VoidListener);
    let mut parser: Processor = Processor::new();
    parser.advance(&mut term, bytes);
    term
}

/// The style of the span holding the byte at `at` of the row's text.
fn style_at(row: &GridRow, at: usize) -> Style {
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
fn text_of(frame: &TerminalFrame, row: usize) -> String {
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
    let fit = |w, h| GridSize::fit(w, h, (8., 17.));
    assert_eq!(
        fit(640., 340.),
        GridSize {
            columns: 80,
            rows: 20
        }
    );
    assert_eq!(
        fit(647.9, 354.),
        GridSize {
            columns: 80,
            rows: 20
        },
        "whole cells only"
    );
    assert_eq!(fit(3., 3.), GridSize::LEAST);
    assert_eq!(fit(0., 0.), GridSize::LEAST);
    assert_eq!(fit(f32::NAN, -4.), GridSize::LEAST);
    assert_eq!(
        GridSize::fit(100., 100., (0., 0.)),
        GridSize::LEAST,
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
