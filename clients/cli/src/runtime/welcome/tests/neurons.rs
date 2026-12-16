//! Welcome tests of the neuron: its grid, glyphs and tokens, and the terminal app's own.

use super::*;

fn no_color() -> Theme {
    Theme::new(
        crate::theme::Background::Dark,
        crate::theme::Depth::None,
        agent::config::DiffPalette::Standard,
    )
}

/// The neuron is one grid of 15 pixels by 7 rows, every row as long as the
/// first, and only the pixels the legend names; drawn in half blocks it is 15
/// columns by 4 rows.
#[test]
fn the_neuron_is_a_rectangular_grid_that_draws_in_fifteen_columns_by_four_rows_of_half_blocks() {
    let logo = &NEURON;
    assert_eq!(logo.grid().len(), 7);
    for row in logo.grid() {
        assert_eq!(row.len(), 15, "{row}");
        assert!(row.chars().all(|ch| "#ab.".contains(ch)), "{row}");
    }
    assert_eq!(logo.width(), 15);
    for theme in [Theme::default(), no_color()] {
        with_theme(theme, || {
            let rows = logo.rows();
            assert_eq!(rows.len(), 4);
            for row in &rows {
                let width: usize = row
                    .iter()
                    .map(|span| crate::ui_text::display_width(&span.content))
                    .sum();
                assert_eq!(width, 15);
            }
        });
    }
}

/// The rows as text: `rows` joined per row, each 15 columns.
fn drawn_text(logo: &Logo) -> Vec<String> {
    logo.rows()
        .iter()
        .map(|row| {
            row.iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect()
}

/// The four rows as text: in a painting theme a solid cell is a space (on a
/// background), under `NO_COLOR` a `█`.
#[test]
fn the_neurons_rows_are_these_glyphs() {
    let pad =
        |rows: &[&str; 4]| -> Vec<String> { rows.iter().map(|row| format!("{row:<15}")).collect() };
    with_theme(Theme::default(), || {
        assert_eq!(drawn_text(&NEURON), pad(&NEURON_TEXT));
    });
    with_theme(no_color(), || {
        assert_eq!(drawn_text(&NEURON), pad(&NEURON_TEXT_NO_COLOR));
    });
}

/// A cell as drawn: its glyph and its foreground and background colours.
type Cell = (
    char,
    Option<ratatui::style::Color>,
    Option<ratatui::style::Color>,
);

/// `rows`' cells, a span's glyphs one by one.
fn cells_of(rows: &[Vec<Span<'static>>]) -> Vec<Vec<Cell>> {
    rows.iter()
        .map(|row| {
            row.iter()
                .flat_map(|span| {
                    span.content
                        .chars()
                        .map(|ch| (ch, span.style.fg, span.style.bg))
                })
                .collect()
        })
        .collect()
}

/// The cell rule, on a grid that has every case: two pixels of one kind are
/// a space on the kind's token as a background, the top alone `▀`, the
/// bottom alone `▄`, neither a plain space, two kinds `▀` in the top's token
/// on the bottom's, and a last odd row pairs with an empty one. Under
/// `NO_COLOR`, where no background shows, a solid cell and one of two kinds
/// are `█` and the half blocks stay, all in `text`.
#[test]
fn a_cell_is_the_half_block_its_two_pixels_call_for() {
    const MADE_UP: Logo = Logo {
        // Columns 0..8, the cells they make in the first row of cells:
        // `#`/`#` solid, `.`/`#` ▄, `#`/`.` ▀, `.`/`.` blank, `#`/`a` ▀ on
        // `axon_mid`, `a`/`#` ▀ in `axon_mid` on `accent`, `b`/`b` solid,
        // `.`/`b` ▄.
        rows: &["#.#.#ab.", "##..a#bb", "#...#..."],
    };
    let current_theme = theme();
    let fg = |colour| (Some(colour), None);
    let solid = |colour| (None, Some(colour));
    let rows = with_theme(Theme::default(), || MADE_UP.rows());
    let want = |glyph, (fg, bg)| (glyph, fg, bg);
    assert_eq!(
        cells_of(&rows),
        [
            vec![
                want(' ', solid(current_theme.accent)),
                want('▄', fg(current_theme.accent)),
                want('▀', fg(current_theme.accent)),
                want(' ', (None, None)),
                // Accent over `axon_mid`: the top's token, the bottom's behind.
                want(
                    '▀',
                    (Some(current_theme.accent), Some(current_theme.axon_mid))
                ),
                want(
                    '▀',
                    (Some(current_theme.axon_mid), Some(current_theme.accent))
                ),
                want(' ', solid(current_theme.axon_far)),
                want('▄', fg(current_theme.axon_far)),
            ],
            vec![
                want('▀', fg(current_theme.accent)),
                want(' ', (None, None)),
                want(' ', (None, None)),
                want(' ', (None, None)),
                want('▀', fg(current_theme.accent)),
                want(' ', (None, None)),
                want(' ', (None, None)),
                want(' ', (None, None)),
            ],
        ]
    );
    let none = no_color();
    let rows = with_theme(none, || MADE_UP.rows());
    let text = Some(none.text);
    let glyphs = |glyph| (glyph, text, None);
    assert_eq!(
        cells_of(&rows)[0],
        [
            glyphs('█'),
            glyphs('▄'),
            glyphs('▀'),
            (' ', None, None),
            glyphs('█'),
            glyphs('█'),
            glyphs('█'),
            glyphs('▄'),
        ]
    );
}

/// Each kind of pixel is drawn in its token: a half block as a foreground
/// (the body in `accent`, the axon's middle bead in `axon_mid` and its far
/// bead in `axon_far`), a solid cell as a space on the token as a
/// background, never a glyph; under `NO_COLOR` all glyphs in `text`.
#[test]
fn the_neuron_is_drawn_in_its_tokens() {
    let current_theme = theme();
    let rows = NEURON.rows();
    let foot: Vec<(String, Option<ratatui::style::Color>)> = rows[3]
        .iter()
        .filter(|span| !span.content.trim().is_empty())
        .map(|span| (span.content.to_string(), span.style.fg))
        .collect();
    // `  ▀   ▀ ▀▀ ▀▀ ▀`: the soma's two feet and the axon's first bead are
    // the body, then the middle bead (two pixels), then the far bead.
    assert_eq!(
        foot,
        [
            ("▀".to_string(), Some(current_theme.accent)),
            ("▀".to_string(), Some(current_theme.accent)),
            ("▀▀".to_string(), Some(current_theme.accent)),
            ("▀▀".to_string(), Some(current_theme.axon_mid)),
            ("▀".to_string(), Some(current_theme.axon_far)),
        ]
    );
    // The solid cells: the body's second row (the soma's edges and its
    // middle, between the eyes) and third row, spaces on `accent`.
    let solid = |row: &Vec<Span<'static>>| -> Vec<(String, Option<ratatui::style::Color>)> {
        row.iter()
            .filter(|span| span.style.bg.is_some())
            .map(|span| (span.content.to_string(), span.style.bg))
            .collect()
    };
    let one = |width| (" ".repeat(width), Some(current_theme.accent));
    assert_eq!(solid(&rows[1]), [one(1), one(1), one(1)]);
    assert_eq!(solid(&rows[2]), [one(3)]);
    assert!(solid(&rows[0]).is_empty() && solid(&rows[3]).is_empty());
    for span in rows.iter().flatten() {
        assert!(!span.content.contains('█'), "a solid cell is a background");
        if span.style.bg.is_some() {
            assert!(span.content.chars().all(|ch| ch == ' '));
            assert_eq!(span.style.fg, None);
        }
    }
    with_theme(no_color(), || {
        let current_theme = theme();
        for row in NEURON.rows() {
            for span in row {
                let blank = span.content.trim().is_empty();
                assert_eq!(span.style.fg, (!blank).then_some(current_theme.text));
                assert_eq!(span.style.bg, None);
            }
        }
    });
}

/// How many cells of `logo`'s half-block drawing in a painting theme are a
/// `▀`, and which of them have a filled pixel right above their top half
/// (pixel row `2 * cell_row - 1`; the first cell row has none), as
/// `(column, cell row)`.
fn half_blocks_under_a_filled_pixel(logo: &Logo) -> (usize, Vec<(usize, usize)>) {
    let rows = with_theme(Theme::default(), || logo.rows());
    let grid = logo.grid();
    let (mut looked_at, mut under) = (0, Vec::new());
    for (cell_row, cells) in cells_of(&rows).iter().enumerate() {
        for (column, (glyph, ..)) in cells.iter().enumerate() {
            if *glyph != '▀' {
                continue;
            }
            looked_at += 1;
            // The pixel row above this cell's top half.
            let filled_above = (2 * cell_row)
                .checked_sub(1)
                .is_some_and(|above| grid[above].as_bytes()[column] != b'.');
            if filled_above {
                under.push((column, cell_row));
            }
        }
    }
    (looked_at, under)
}

/// No cell of `logo`'s grid holds two different kinds of pixel.
fn assert_no_cell_holds_two_kinds(logo: &Logo) {
    for (cell_row, pair) in logo.grid().chunks(2).enumerate() {
        let lower = pair.get(1).map_or(&[b'.'; 15][..], |row| row.as_bytes());
        for (column, (top, bottom)) in pair[0].bytes().zip(lower.iter().copied()).enumerate() {
            assert!(
                top == b'.' || bottom == b'.' || top == bottom,
                "cell ({column}, {cell_row}) holds {} over {}",
                char::from(top),
                char::from(bottom)
            );
        }
    }
}

/// Terminal.app draws block glyphs from the font, shorter than its rows, so a
/// `▀` starts below the row's top and leaves a gap above it. A solid cell is a
/// background and has no such gap with colour, but under `NO_COLOR` it is a
/// `█`, which has the gap in Terminal.app too, and nothing can paint it
/// (reverse video is not used). So Terminal.app's neuron has no `▀` under a
/// filled pixel but its two feet, where the hairline falls between the body
/// and a limb; the ordinary neuron has two more, the body's lower corners,
/// which is why Terminal.app has its own grid. This is the guard for an edit
/// of either drawing.
#[test]
fn terminal_apps_neuron_has_no_half_block_under_a_filled_pixel_but_its_feet() {
    let (looked_at, under) = half_blocks_under_a_filled_pixel(&NEURON_TERMINAL_APP);
    assert_eq!(looked_at, 9);
    // Column and cell row: the soma's two feet, in the last cell row.
    assert_eq!(under, [(2, 3), (6, 3)]);
    // No cell holds two kinds: a `▀` on a background would paint the lower
    // kind into the strip above the glyph in Terminal.app.
    assert_no_cell_holds_two_kinds(&NEURON_TERMINAL_APP);
    assert_no_cell_holds_two_kinds(&NEURON);
    // The ordinary neuron has the body's two lower corners as well.
    let (_, under) = half_blocks_under_a_filled_pixel(&NEURON);
    assert_eq!(under, [(2, 2), (6, 2)]);
}

/// Terminal.app's neuron is the ordinary one with its sixth pixel row
/// `..#####........` like the fifth; both are 15 by 7 pixels of the legend and
/// draw in 15 columns by 4 rows.
#[test]
fn the_terminal_app_neuron_differs_from_the_ordinary_one_in_its_sixth_pixel_row() {
    assert_eq!(NEURON.grid()[5], "...###.........");
    assert_eq!(NEURON_TERMINAL_APP.grid()[5], "..#####........");
    for (at, (ordinary, terminal_app)) in NEURON
        .grid()
        .iter()
        .zip(NEURON_TERMINAL_APP.grid())
        .enumerate()
    {
        assert_eq!(ordinary == terminal_app, at != 5, "pixel row {at}");
    }
    assert_eq!(NEURON_TERMINAL_APP.grid()[4], NEURON_TERMINAL_APP.grid()[5]);
    for logo in [&NEURON, &NEURON_TERMINAL_APP] {
        assert_eq!(logo.grid().len(), 7);
        for row in logo.grid() {
            assert_eq!(row.len(), 15, "{row}");
            assert!(row.chars().all(|ch| "#ab.".contains(ch)), "{row}");
        }
        assert_eq!(logo.width(), 15);
        let rows = with_theme(Theme::default(), || logo.rows());
        assert_eq!(rows.len(), 4);
        for row in &rows {
            let width: usize = row
                .iter()
                .map(|span| crate::ui_text::display_width(&span.content))
                .sum();
            assert_eq!(width, 15);
        }
    }
}

/// Terminal.app's neuron in a painting theme: the same four rows as text but
/// for its second and third, whose lower corners are whole cells, the third
/// five background cells, blank as text.
const NEURON_TERMINAL_APP_TEXT: [&str; 4] = ["  ▀▄▄▄▀", "▄▄     ▄▄", "", "  ▀   ▀ ▀▀ ▀▀ ▀"];

/// The Terminal.app neuron's rows as text in a painting theme and under
/// `NO_COLOR`, and the third row's five cells as backgrounds on `accent`.
#[test]
fn the_terminal_app_neurons_rows_are_these_glyphs() {
    let pad =
        |rows: &[&str; 4]| -> Vec<String> { rows.iter().map(|row| format!("{row:<15}")).collect() };
    with_theme(Theme::default(), || {
        assert_eq!(
            drawn_text(&NEURON_TERMINAL_APP),
            pad(&NEURON_TERMINAL_APP_TEXT)
        );
        let current_theme = theme();
        let rows = cells_of(&NEURON_TERMINAL_APP.rows());
        let solid: Vec<usize> = rows[2]
            .iter()
            .enumerate()
            .filter(|(_, cell)| **cell == (' ', None, Some(current_theme.accent)))
            .map(|(column, _)| column)
            .collect();
        assert_eq!(solid, [2, 3, 4, 5, 6]);
    });
    with_theme(no_color(), || {
        assert_eq!(
            drawn_text(&NEURON_TERMINAL_APP),
            pad(&NEURON_TERMINAL_APP_TEXT_NO_COLOR)
        );
    });
}

/// A welcome in Terminal.app draws its neuron with the details at the same
/// column as the ordinary one: 21, the gutter, 15 columns and four.
#[test]
fn a_welcome_in_terminal_app_draws_its_neuron_with_the_details_in_the_same_column() {
    let welcome = Welcome {
        terminal_app: true,
        ..sample()
    };
    let rows = |at: usize, details: &str| beside_neuron_in(&NEURON_TERMINAL_APP_TEXT, at, details);
    let lines: Vec<String> = welcome.lines(120).iter().map(text).collect();
    assert_eq!(
        lines,
        [
            String::new(),
            rows(0, "lulu  0.1.0  ·  coding agent for local LLMs"),
            rows(1, "~/Development/lulu-coding-agent"),
            rows(2, "main  ·  Rust  ·  CLAUDE.md"),
            rows(3, ""),
            String::new(),
        ]
    );
    let plain: Vec<String> =
        with_theme(no_color(), || welcome.lines(120).iter().map(text).collect());
    let rows = |at: usize, details: &str| {
        beside_neuron_in(&NEURON_TERMINAL_APP_TEXT_NO_COLOR, at, details)
    };
    assert_eq!(
        plain[1..5],
        [
            rows(0, "lulu  0.1.0  ·  coding agent for local LLMs"),
            rows(1, "~/Development/lulu-coding-agent"),
            rows(2, "main  ·  Rust  ·  CLAUDE.md"),
            rows(3, ""),
        ]
    );
    let ordinary: Vec<String> = sample().lines(120).iter().map(text).collect();
    for (row, ordinary) in lines.iter().zip(&ordinary).skip(1).take(3) {
        assert_eq!(row.find("lulu"), ordinary.find("lulu"));
        assert_eq!(
            row.chars().skip(21).collect::<String>(),
            ordinary.chars().skip(21).collect::<String>()
        );
    }
}

/// `neuron` picks Terminal.app's grid only for Terminal.app, and a sample or
/// default welcome is not in it.
#[test]
fn only_terminal_app_gets_its_own_neuron() {
    assert_eq!(neuron(false).grid(), NEURON.grid());
    assert_eq!(neuron(true).grid(), NEURON_TERMINAL_APP.grid());
    assert!(!sample().terminal_app);
    assert!(!Welcome::default().terminal_app);
}
