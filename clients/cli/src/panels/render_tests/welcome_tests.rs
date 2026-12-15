//! The welcome block (design spec §9.16)
//! drawn into a buffer at several widths, in dark and light, and at the
//! widths too narrow for the neuron: the neuron with the details beside it,
//! no border, no recent sessions.

use ratatui::widgets::Paragraph;

use super::*;
use crate::runtime::welcome::{
    beside_neuron_in, Welcome, NEURON, NEURON_TEXT, NEURON_TEXT_NO_COLOR,
};

/// `welcome` drawn at `width` columns with `theme`, as `insert_before`
/// prints it: one buffer row per line.
fn drawn(welcome: &Welcome, width: u16, theme: Theme) -> Buffer {
    with_theme(theme, || {
        let lines = welcome.lines(usize::from(width));
        let height = u16::try_from(lines.len()).unwrap();
        let area = Rect::new(0, 0, width, height);
        let mut buffer = Buffer::empty(area);
        let mut frame = Frame::for_test(&mut buffer);
        frame.render_widget(Paragraph::new(lines), area);
        buffer
    })
}

/// Every row of `buffer`, blank rows kept, trailing blanks dropped.
fn every_row(buffer: &Buffer) -> Vec<String> {
    (0..buffer.area.height).map(|y| row_at(buffer, y)).collect()
}

fn no_color_theme() -> Theme {
    Theme::new(Background::Dark, Depth::None, DiffPalette::Standard)
}

fn dark_and_light() -> [Theme; 2] {
    [
        Theme::default(),
        Theme::new(Background::Light, Depth::TrueColor, DiffPalette::Standard),
    ]
}

/// What each width shows, row for row, with the neuron's rows `neuron`: its
/// text in a painting theme or under `NO_COLOR`.
fn expected_with(neuron: &[&str; 4], width: u16) -> Vec<String> {
    let with_neuron = |at, details: &str| beside_neuron_in(neuron, at, details);
    // Three rows beside the neuron's first three, its fourth alone.
    let (tagline, folder) = match width {
        120 | 80 => (
            "lulu  0.1.0  ·  coding agent for local LLMs",
            "~/Development/lulu-coding-agent",
        ),
        _ => ("lulu  0.1.0", "…/lulu-coding-agent"),
    };
    vec![
        String::new(),
        with_neuron(0, tagline),
        with_neuron(1, folder),
        with_neuron(2, "main  ·  Rust  ·  CLAUDE.md"),
        with_neuron(3, ""),
        String::new(),
    ]
}

/// What each width shows in a painting theme.
fn expected(width: u16) -> Vec<String> {
    expected_with(&NEURON_TEXT, width)
}

/// The token each neuron cell is drawn in, by its column in the neuron:
/// the axon's middle bead (pixels 11 and 12) in `axon_mid`, its far bead
/// (pixel 14) in `axon_far`, everything else the body in `accent`.
fn token_of(theme: &Theme, column: u16) -> Color {
    match column {
        11 | 12 => theme.axon_mid,
        14 => theme.axon_far,
        _ => theme.accent,
    }
}

/// The solid cells of the neuron on the buffer: its second row's soma edges
/// and middle (pixel columns 2, 4 and 6) and its third row's body (3 to 5),
/// two columns in, on rows 2 and 3 (row 0 is the blank one).
const SOLID: [(u16, u16); 6] = [(4, 2), (6, 2), (8, 2), (5, 3), (6, 3), (7, 3)];

/// At each width, in dark and light: the rows are the mockup's; a solid cell
/// is a space on `accent` as a background; every half block of the neuron
/// is in its pixel's token as a foreground (the axon's beads on the bottom
/// row); and no other cell has a background.
#[test]
fn the_welcome_draws_at_each_width_in_dark_and_light() {
    for width in [120, 80, 50] {
        for theme in dark_and_light() {
            let buffer = drawn(&Welcome::sample(), width, theme);
            assert_eq!(every_row(&buffer), expected(width), "{width}");
            for (at, cell) in buffer.content().iter().enumerate() {
                let (x, y) = buffer.pos_of(at);
                if SOLID.contains(&(x, y)) {
                    assert_eq!(cell.symbol(), " ", "{width}: ({x}, {y})");
                    assert_eq!(cell.bg, theme.accent, "{width}: ({x}, {y})");
                    continue;
                }
                assert_eq!(cell.bg, Color::Reset, "{width}: ({x}, {y})");
                let in_neuron = (1..=4).contains(&y) && (2..17).contains(&x);
                if in_neuron && "▀▄".contains(cell.symbol()) {
                    // The bottom row is the only one with the axon's beads.
                    let want = if y == 4 {
                        token_of(&theme, x - 2)
                    } else {
                        theme.accent
                    };
                    assert_eq!(cell.fg, want, "{width}: ({x}, {y})");
                }
            }
        }
    }
}

/// The details are top-aligned with the neuron and start in column 21: three
/// rows beside its first three, its fourth row standing alone.
#[test]
fn the_details_align_with_the_logo_rows() {
    let buffer = drawn(&Welcome::sample(), 120, Theme::default());
    let column = 2 + u16::try_from(NEURON.width()).unwrap() + 4;
    assert_eq!(column, 21);
    let starts = |y: u16| {
        (column..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol().to_string())
            .collect::<String>()
    };
    for (y, start) in [(1, "lulu"), (2, "~/Development"), (3, "main")] {
        assert!(starts(y).starts_with(start), "row {y}: {}", starts(y));
        assert_eq!(buffer[(column - 1, y)].symbol(), " ", "row {y}: the gap");
    }
    // The neuron's fourth row, the axon, has nothing beside it.
    assert!(starts(4).trim().is_empty(), "row 4: {}", starts(4));
    // Its last pixel, the far bead, is 15 columns in; the gap follows it.
    assert_eq!(buffer[(2 + 14, 4)].symbol(), "▀");
    for gap in 17..21 {
        assert_eq!(buffer[(gap, 4)].symbol(), " ");
    }
    assert_eq!(every_row(&buffer).len(), 6, "the blank rows around four");
}

/// A facts row too long for the row is cut with `…` two columns before the
/// edge, at every width.
#[test]
fn a_long_facts_row_is_cut_at_the_right_edge() {
    let welcome = Welcome {
        branch: Some("a-branch-with-a-very-long-name-".repeat(6)),
        ..Welcome::sample()
    };
    for width in [120, 80, 50] {
        let buffer = drawn(&welcome, width, Theme::default());
        let row = every_row(&buffer)
            .into_iter()
            .find(|row| row.contains("a-branch-with"))
            .unwrap();
        assert!(row.ends_with('…'), "{width}: {row}");
        assert_eq!(
            row.chars().count(),
            usize::from(width) - 2,
            "{width}: {row}"
        );
    }
}

/// No border, and nothing of the recent sessions: they are in `/resume`
/// and the `ctrl+k` palette.
#[test]
fn the_welcome_has_no_recent_sessions_and_no_border() {
    for width in [120, 80, 50] {
        let rows = every_row(&drawn(&Welcome::sample(), width, Theme::default()));
        for row in &rows {
            assert!(!row.contains("Recent"), "{width}: {row}");
            assert!(!row.contains("/resume"), "{width}: {row}");
            assert!(!row.contains(['╭', '╮', '╰', '╯', '│']), "{width}: {row}");
        }
    }
}

/// Under `NO_COLOR` nothing is painted, so a solid cell is a `█` in the
/// terminal's own colour, and the half blocks are as with colour; the axon's
/// fade is not shown, the three kinds of pixel drawing alike.
#[test]
fn with_no_color_the_neuron_is_drawn_in_one_colour() {
    for width in [120, 80, 50] {
        let buffer = drawn(&Welcome::sample(), width, no_color_theme());
        assert_eq!(painted(&buffer), [], "{width}");
        assert_eq!(
            every_row(&buffer),
            expected_with(&NEURON_TEXT_NO_COLOR, width),
            "{width}"
        );
        let colour = drawn(&Welcome::sample(), width, Theme::default());
        for (at, (plain, coloured)) in buffer.content().iter().zip(colour.content()).enumerate() {
            // The same cell, a solid one a `█` here and a background there.
            let solid = SOLID.contains(&buffer.pos_of(at));
            let want = if solid { "█" } else { coloured.symbol() };
            assert_eq!(plain.symbol(), want, "{width}: {:?}", buffer.pos_of(at));
        }
    }
}

/// The welcome's own width limits: at 39 columns (the least with 16 columns
/// for the details beside the neuron) the neuron is drawn, at 38 it is left
/// out and the block starts with the details in the gutter; no glyph of it
/// is painted or cut, whatever the width.
#[test]
fn the_neuron_is_left_out_below_its_boundary_width() {
    let welcome = Welcome::sample();
    for theme in [Theme::default(), no_color_theme()] {
        let glyphs = |width: u16| {
            drawn(&welcome, width, theme)
                .content()
                .iter()
                .filter(|cell| ["▀", "▄", "█"].contains(&cell.symbol()))
                .count()
        };
        // The half blocks, and under `NO_COLOR` the six solid cells too.
        assert_eq!(glyphs(39), if theme.paints() { 18 } else { 24 });
        assert_eq!(glyphs(38), 0);
        for width in [29, 20, 14] {
            assert_eq!(glyphs(width), 0, "{width}");
        }
        for width in [38, 20] {
            let rows = every_row(&drawn(&welcome, width, theme));
            assert!(rows[1].starts_with("  lulu"), "{width}: {rows:#?}");
        }
    }
}
