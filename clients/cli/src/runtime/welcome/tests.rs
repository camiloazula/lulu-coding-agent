//! The welcome block's facts and rows (§9.16).
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::sync::Arc;

use super::*;
use crate::theme::{with_theme, Theme};

use super::{
    beside_neuron, beside_neuron_in, NEURON_TERMINAL_APP_TEXT_NO_COLOR, NEURON_TEXT,
    NEURON_TEXT_NO_COLOR,
};

fn text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>()
        .trim_end()
        .to_string()
}

fn sample() -> Welcome {
    Welcome::sample()
}

fn no_color() -> Theme {
    Theme::new(
        crate::theme::Mode::Dark,
        crate::theme::Depth::None,
        agent::config::DiffPalette::Standard,
    )
}

/// With half blocks, at a width where the tagline fits: the 15-column neuron
/// in the gutter, four blank columns, then three detail rows from the top of
/// the neuron: who this is, the folder, the facts; the neuron's fourth row
/// stands alone.
#[test]
fn the_block_has_three_rows_beside_the_neuron_and_its_fourth_row_alone() {
    let lines: Vec<String> = sample().lines(120).iter().map(text).collect();
    assert_eq!(
        lines,
        [
            String::new(),
            beside_neuron(0, "lulu  0.1.0  ·  coding agent for local LLMs"),
            beside_neuron(1, "~/Development/lulu-coding-agent"),
            beside_neuron(2, "main  ·  Rust  ·  CLAUDE.md"),
            beside_neuron(3, ""),
            String::new(),
        ]
    );
}

/// The tagline is on the identity row only when the whole row fits the
/// room the details have, and never cut: with the neuron the room is the
/// width less 23, so 66 columns is the narrowest that shows it whole.
#[test]
fn the_tagline_shows_only_when_the_whole_row_fits() {
    let rows = |width: usize| -> Vec<String> { sample().lines(width).iter().map(text).collect() };
    let whole = "lulu  0.1.0  ·  coding agent for local LLMs";
    assert_eq!(whole.chars().count(), 43);
    assert_eq!(rows(66)[1], beside_neuron(0, whole));
    assert_eq!(rows(65)[1], beside_neuron(0, "lulu  0.1.0"));
    assert_eq!(rows(80), rows(120));
    assert_eq!(rows(100), rows(120));
    assert_eq!(
        rows(50),
        [
            String::new(),
            beside_neuron(0, "lulu  0.1.0"),
            beside_neuron(1, "…/lulu-coding-agent"),
            beside_neuron(2, "main  ·  Rust  ·  CLAUDE.md"),
            beside_neuron(3, ""),
            String::new(),
        ]
    );
}

/// At no width, with or without the neuron, is the tagline cut: the identity
/// row either ends with the whole tagline or has none of it.
#[test]
fn no_width_draws_a_cut_tagline() {
    for welcome in both_neurons() {
        for width in 14..=200 {
            let lines: Vec<String> = welcome.lines(width).iter().map(text).collect();
            let identity = &lines[1];
            let terminal_app = welcome.terminal_app;
            assert!(
                !identity.contains('·') || identity.ends_with(agent::present::TAGLINE),
                "terminal_app={terminal_app} {width}: {identity}"
            );
            assert!(
                !identity.contains("coding") || identity.ends_with(agent::present::TAGLINE),
                "terminal_app={terminal_app} {width}: {identity}"
            );
        }
    }
}

/// The welcome with each neuron: the ordinary one and Terminal.app's.
fn both_neurons() -> [Welcome; 2] {
    [
        sample(),
        Welcome {
            terminal_app: true,
            ..sample()
        },
    ]
}

/// The facts row: the branch in `text`, then the languages and the guide in
/// `hint`, joined by `  ·  ` in `hint`; a part that is missing is left out
/// with its separator, and with none there is no row.
#[test]
fn the_facts_row_leaves_out_what_is_missing() {
    let t = theme();
    let case = |branch: Option<&str>, languages: &[&str], guide: &[&str]| {
        let welcome = Welcome {
            branch: branch.map(str::to_string),
            languages: languages.iter().map(ToString::to_string).collect(),
            guide: guide.iter().map(ToString::to_string).collect(),
            ..sample()
        };
        welcome.lines(120)
    };
    // The row's text after the neuron's 15 columns and the gap.
    let facts = |lines: &[Line<'static>]| text(&lines[3]).chars().skip(21).collect::<String>();
    let all = case(Some("main"), &["Rust"], &["CLAUDE.md"]);
    assert_eq!(facts(&all), "main  ·  Rust  ·  CLAUDE.md");
    assert_eq!(
        facts(&case(None, &["Rust"], &["CLAUDE.md"])),
        "Rust  ·  CLAUDE.md"
    );
    assert_eq!(
        facts(&case(Some("main"), &[], &["CLAUDE.md"])),
        "main  ·  CLAUDE.md"
    );
    assert_eq!(facts(&case(Some("main"), &["Rust"], &[])), "main  ·  Rust");
    assert_eq!(facts(&case(Some("main"), &[], &[])), "main");
    assert_eq!(facts(&case(None, &["Rust", "Json"], &[])), "Rust, Json");
    assert_eq!(facts(&case(None, &[], &["CLAUDE.md"])), "CLAUDE.md");
    // None: no third row, the neuron's third row has nothing beside it.
    let none = case(None, &[], &[]);
    assert_eq!(none.len(), 6);
    assert_eq!(text(&none[3]), beside_neuron(2, ""));
    assert_eq!(
        text(&none[2]),
        beside_neuron(1, "~/Development/lulu-coding-agent")
    );
    // The colours: the branch `text`, the rest `hint`, the separators `hint`.
    let spans = &all[3].spans;
    let colour = |content: &str| {
        spans
            .iter()
            .find(|span| span.content == content)
            .unwrap_or_else(|| panic!("no {content:?}"))
            .style
            .fg
    };
    assert_eq!(colour("main"), Some(t.text));
    assert_eq!(colour("Rust"), Some(t.hint));
    assert_eq!(colour("CLAUDE.md"), Some(t.hint));
    assert_eq!(colour("  ·  "), Some(t.hint));
}

/// A facts row too long for the details is cut at its end with `…`, two
/// columns before the edge, like any row.
#[test]
fn a_long_facts_row_is_cut_with_an_ellipsis() {
    let long = Welcome {
        branch: Some("feature/a-very-long-branch-name-for-a-small-terminal".to_string()),
        ..sample()
    };
    // 50 columns: 27 for the details.
    let row = text(&long.lines(50)[3]);
    assert_eq!(row, beside_neuron(2, "feature/a-very-long-branch…"));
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
    let t = theme();
    let fg = |colour| (Some(colour), None);
    let solid = |colour| (None, Some(colour));
    let rows = with_theme(Theme::default(), || MADE_UP.rows());
    let want = |glyph, (fg, bg)| (glyph, fg, bg);
    assert_eq!(
        cells_of(&rows),
        [
            vec![
                want(' ', solid(t.accent)),
                want('▄', fg(t.accent)),
                want('▀', fg(t.accent)),
                want(' ', (None, None)),
                // Accent over `axon_mid`: the top's token, the bottom's behind.
                want('▀', (Some(t.accent), Some(t.axon_mid))),
                want('▀', (Some(t.axon_mid), Some(t.accent))),
                want(' ', solid(t.axon_far)),
                want('▄', fg(t.axon_far)),
            ],
            vec![
                want('▀', fg(t.accent)),
                want(' ', (None, None)),
                want(' ', (None, None)),
                want(' ', (None, None)),
                want('▀', fg(t.accent)),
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
    let t = theme();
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
            ("▀".to_string(), Some(t.accent)),
            ("▀".to_string(), Some(t.accent)),
            ("▀▀".to_string(), Some(t.accent)),
            ("▀▀".to_string(), Some(t.axon_mid)),
            ("▀".to_string(), Some(t.axon_far)),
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
    let one = |width| (" ".repeat(width), Some(t.accent));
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
        let t = theme();
        for row in NEURON.rows() {
            for span in row {
                let blank = span.content.trim().is_empty();
                assert_eq!(span.style.fg, (!blank).then_some(t.text));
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
        let t = theme();
        let rows = cells_of(&NEURON_TERMINAL_APP.rows());
        let solid: Vec<usize> = rows[2]
            .iter()
            .enumerate()
            .filter(|(_, cell)| **cell == (' ', None, Some(t.accent)))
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

/// The details start in column 21 (the gutter, the neuron, four columns) at
/// every width that has the neuron.
#[test]
fn the_details_start_in_one_column_at_every_width() {
    for width in [39, 50, 59, 60, 80, 99, 100, 120, 200] {
        let rows = sample().lines(width);
        let first = &rows[1];
        let before: usize = first
            .spans
            .iter()
            .take_while(|span| !span.content.starts_with("lulu"))
            .map(|span| crate::ui_text::display_width(&span.content))
            .sum();
        assert_eq!(before, GUTTER + NEURON.width() + GAP, "{width}");
        assert_eq!(before, 21);
    }
}

/// With fewer than `MIN_DETAILS` (16) columns for the details beside it the
/// neuron is left out and the details start at the gutter: 39 columns is the
/// least that keeps it (the gutter, 15, 4, 16 and the two free columns).
#[test]
fn a_terminal_too_narrow_for_the_details_beside_the_neuron_leaves_it_out() {
    assert_eq!(MIN_DETAILS, 16);
    assert_eq!(GUTTER + NEURON.width() + GAP + MIN_DETAILS + GUTTER, 39);
    let lines: Vec<String> = sample().lines(39).iter().map(text).collect();
    assert_eq!(
        lines,
        [
            String::new(),
            beside_neuron(0, "lulu  0.1.0"),
            beside_neuron(1, "…/lulu-coding-a…"),
            beside_neuron(2, "main  ·  Rust  …"),
            beside_neuron(3, ""),
            String::new(),
        ]
    );
    let lines: Vec<String> = sample().lines(38).iter().map(text).collect();
    assert_eq!(
        lines,
        [
            String::new(),
            "  lulu  0.1.0".to_string(),
            "  ~/Development/lulu-coding-agent".to_string(),
            "  main  ·  Rust  ·  CLAUDE.md".to_string(),
            String::new(),
        ]
    );
    for width in [38, 30, 20, 14] {
        for line in sample().lines(width) {
            assert!(
                line.spans
                    .iter()
                    .all(|span| !"▀▄█".chars().any(|glyph| span.content.contains(glyph))),
                "{width}: no neuron: {}",
                text(&line)
            );
        }
    }
}

/// No row is wider than the terminal, and every row ends two columns
/// before its edge.
#[test]
fn the_block_never_overflows() {
    for welcome in both_neurons() {
        for width in [1, 2, 12, 20, 38, 39, 50, 59, 60, 80, 99, 100, 120, 200] {
            for line in welcome.lines(width) {
                assert!(
                    crate::ui_text::line_width(&line) <= width.saturating_sub(GUTTER),
                    "terminal_app={} {width}: {}",
                    welcome.terminal_app,
                    text(&line)
                );
            }
        }
    }
}

/// The workspace gives up its leading folders to fit its row, but never
/// its own name; it has the whole details width to itself.
#[test]
fn a_long_workspace_is_shortened_from_the_left() {
    let deep = Welcome {
        workspace: "~/Development/clients/acme/team/services/lulu-coding-agent".to_string(),
        ..sample()
    };
    let folder = |width: usize| text(&deep.lines(width)[2]);
    assert_eq!(
        folder(120),
        beside_neuron(
            1,
            "~/Development/clients/acme/team/services/lulu-coding-agent"
        )
    );
    assert_eq!(
        folder(70),
        beside_neuron(1, "…/clients/acme/team/services/lulu-coding-agent")
    );
    assert_eq!(folder(50), beside_neuron(1, "…/lulu-coding-agent"));
}

/// `lulu` in accent bold, the version and tagline in `hint`, the path in
/// `muted`, the branch in `text`, the rest of the facts in `hint`: tokens
/// only.
#[test]
fn the_block_is_drawn_in_its_tokens() {
    let t = theme();
    let lines = sample().lines(120);
    let span = |row: usize, content: &str| {
        lines[row]
            .spans
            .iter()
            .find(|span| span.content.trim() == content)
            .unwrap_or_else(|| panic!("no {content:?} on row {row}"))
            .clone()
    };
    let lulu = span(1, "lulu");
    assert_eq!(lulu.style.fg, Some(t.accent));
    assert!(lulu.style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(span(1, "0.1.0").style.fg, Some(t.hint));
    assert_eq!(
        span(1, "·  coding agent for local LLMs").style.fg,
        Some(t.hint)
    );
    assert_eq!(
        span(2, "~/Development/lulu-coding-agent").style.fg,
        Some(t.muted)
    );
    assert_eq!(span(3, "main").style.fg, Some(t.text));
    assert_eq!(span(3, "Rust").style.fg, Some(t.hint));
    assert_eq!(span(3, "CLAUDE.md").style.fg, Some(t.hint));
}

/// The branch and the path are read from disk: a control or bidi character in
/// either is shown as U+FFFD, not dropped, so the row cannot spell another
/// real folder or branch.
#[test]
fn a_hostile_branch_and_path_are_marked_not_dropped() {
    let repo = tempfile::tempdir().unwrap();
    let dir = repo.path().join("w\u{1b}x\u{202e}y");
    let git = dir.join(".git");
    std::fs::create_dir_all(&git).unwrap();
    std::fs::write(git.join("HEAD"), "ref: refs/heads/f\u{7}o\u{202e}o\n").unwrap();
    let app = App::new_with_workspace_dirs(
        Some("openai:nemotron".parse().unwrap()),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        Vec::new(),
        Arc::from(vec![dir]),
    );
    let welcome = Welcome::gather(&app, Vec::new());
    assert_eq!(welcome.branch.as_deref(), Some("f\u{fffd}o\u{fffd}o"));
    assert!(
        welcome.workspace.ends_with("w\u{fffd}x\u{fffd}y"),
        "{}",
        welcome.workspace
    );
    assert_eq!(one_line("a\nb"), "a\u{fffd}b");
}

/// The welcome shows the branch the workspace-context capability reads for each
/// request: a repository's, one found from a folder inside it, and a linked
/// worktree's, whose `.git` is a file naming its own git folder.
#[test]
fn the_branch_is_the_one_the_capability_reads_for_every_request() {
    fn branch_in(dir: &std::path::Path) -> Option<String> {
        let app = App::new_with_workspace_dirs(
            Some("openai:nemotron".parse().unwrap()),
            Arc::new(agent::Config::default()),
            Arc::new(agent::Config::default()),
            None,
            Vec::new(),
            Arc::from(vec![dir.to_path_buf()]),
        );
        Welcome::gather(&app, Vec::new()).branch
    }
    let repo = tempfile::tempdir().unwrap();
    let git = repo.path().join(".git");
    std::fs::create_dir(&git).unwrap();
    std::fs::write(git.join("HEAD"), "ref: refs/heads/feat/palette\n").unwrap();
    let nested = repo.path().join("clients/cli");
    std::fs::create_dir_all(&nested).unwrap();
    assert_eq!(branch_in(repo.path()).as_deref(), Some("feat/palette"));
    assert_eq!(branch_in(&nested).as_deref(), Some("feat/palette"));

    std::fs::write(git.join("HEAD"), "0123456789abcdef\n").unwrap();
    assert_eq!(branch_in(repo.path()), None, "a detached HEAD");

    // A worktree's `.git` is a file naming its git folder.
    let worktree = tempfile::tempdir().unwrap();
    let admin = repo.path().join("worktrees/one");
    std::fs::create_dir_all(&admin).unwrap();
    std::fs::write(admin.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    // As `git worktree add` lays it out: the common dir, and the worktree
    // named back.
    std::fs::write(admin.join("commondir"), "../..\n").unwrap();
    std::fs::write(
        admin.join("gitdir"),
        format!("{}\n", worktree.path().join(".git").display()),
    )
    .unwrap();
    std::fs::write(
        worktree.path().join(".git"),
        format!("gitdir: {}\n", admin.display()),
    )
    .unwrap();
    assert_eq!(branch_in(worktree.path()).as_deref(), Some("main"));
    assert_eq!(
        capability_workspace_context::branch_of(worktree.path()),
        branch_in(worktree.path()),
        "the same reading as the request's block"
    );
    std::fs::write(worktree.path().join(".git"), "not a pointer").unwrap();
    assert_eq!(branch_in(worktree.path()), None);
}

/// Gathered from the app: its workspace, branch, the languages and the
/// profile's guide.
#[test]
fn the_block_is_gathered_from_the_app() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("AGENTS.md"), "Read GUIDES.md").unwrap();
    let app = App::new_with_workspace_dirs(
        Some("openai:nemotron".parse().unwrap()),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        Vec::new(),
        Arc::from(vec![workspace.path().to_path_buf()]),
    );
    let welcome = Welcome::gather(&app, vec!["rust".into(), "markdown".into()]);
    assert_eq!(welcome.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(welcome.guide, ["AGENTS.md"]);
    assert_eq!(welcome.languages, ["Rust", "Markdown"]);
    assert_eq!(welcome.branch, None);
}

/// A defined project's name leads the folder row, in `text`, at every
/// width: `lulu · ~/Development/…`; the path still gives way first.
#[test]
fn a_defined_project_is_named_before_its_folder() {
    let named = Welcome {
        project: Some("lulu".to_string()),
        ..sample()
    };
    let rows = |width: usize| -> Vec<String> { named.lines(width).iter().map(text).collect() };
    for width in [120, 80] {
        assert_eq!(
            rows(width)[2],
            beside_neuron(1, "lulu · ~/Development/lulu-coding-agent"),
            "{width}"
        );
    }
    assert_eq!(rows(50)[2], beside_neuron(1, "lulu · …/lulu-coding-agent"));
    let t = theme();
    let lines = named.lines(120);
    let name = lines[2]
        .spans
        .iter()
        .find(|span| span.content == "lulu")
        .expect("the project's name");
    assert_eq!(name.style.fg, Some(t.text));
}

/// A long name takes at most half the row, cut with `…`: the path keeps its
/// own room and is shortened, never pushed out.
#[test]
fn a_long_project_name_leaves_the_path_its_room() {
    let named = Welcome {
        project: Some("a".repeat(60)),
        ..sample()
    };
    let row = text(&named.lines(80)[2]);
    // 57 columns of room beside the neuron: 28 for the name, cut with `…`,
    // then the path.
    assert_eq!(
        row,
        beside_neuron(1, &format!("{}… · …/lulu-coding-agent", "a".repeat(27)))
    );
    // In 27 columns the path is shortened to its own folder's name and the
    // row's end gives way.
    let row = text(&named.lines(50)[2]);
    assert_eq!(
        row,
        beside_neuron(1, &format!("{}… · …/lulu-cod…", "a".repeat(12)))
    );
}

/// The name comes from the user's record of projects, for the folder lulu
/// starts in; a folder no entry names (or another project's source) has none.
#[test]
fn the_project_is_gathered_from_the_users_config() {
    let (primary, source) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut global = agent::Config::default();
    global.projects.push(agent::config::ProjectConfig {
        name: "lulu".to_string(),
        folders: vec![primary.path().to_path_buf(), source.path().to_path_buf()],
        guides: None,
    });
    let global = Arc::new(global);
    let project_in = |dir: &std::path::Path| {
        let app = App::new_with_workspace_dirs(
            Some("openai:nemotron".parse().unwrap()),
            Arc::new(agent::Config::default()),
            Arc::clone(&global),
            None,
            Vec::new(),
            Arc::from(vec![dir.to_path_buf()]),
        );
        Welcome::gather(&app, Vec::new()).project
    };
    assert_eq!(project_in(primary.path()).as_deref(), Some("lulu"));
    assert_eq!(project_in(source.path()), None);
}

/// The facts row says the guide's name when the primary has the only one,
/// and how many root guides there are otherwise.
#[test]
fn the_facts_row_counts_more_than_one_root_guide() {
    let facts = |guide: &[&str]| {
        let welcome = Welcome {
            guide: guide.iter().map(ToString::to_string).collect(),
            branch: None,
            languages: Vec::new(),
            ..sample()
        };
        text(&welcome.lines(120)[3])
            .chars()
            .skip(21)
            .collect::<String>()
    };
    assert_eq!(facts(&["CLAUDE.md"]), "CLAUDE.md");
    assert_eq!(facts(&["CLAUDE.md", "/src/lib/AGENTS.md"]), "2 guides");
    assert_eq!(facts(&["/src/lib/AGENTS.md"]), "1 guide");
}

/// Whose guides count is the project's `guides:` setting: with `all` the
/// source folders' root guides are gathered with the primary's.
#[test]
fn the_guides_are_gathered_by_the_projects_scope() {
    let (primary, source) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(primary.path().join("AGENTS.md"), "p").unwrap();
    std::fs::write(source.path().join("AGENTS.md"), "s").unwrap();
    let guides = |scope| {
        let mut global = agent::Config::default();
        global.projects.push(agent::config::ProjectConfig {
            name: "lulu".to_string(),
            folders: vec![primary.path().to_path_buf(), source.path().to_path_buf()],
            guides: Some(scope),
        });
        let app = App::new_with_workspace_dirs(
            Some("openai:nemotron".parse().unwrap()),
            Arc::new(agent::Config::default()),
            Arc::new(global),
            None,
            Vec::new(),
            Arc::from(vec![
                primary.path().to_path_buf(),
                source.path().to_path_buf(),
            ]),
        );
        Welcome::gather(&app, Vec::new()).guide
    };
    assert_eq!(guides(agent::config::GuideScope::Primary), ["AGENTS.md"]);
    assert_eq!(guides(agent::config::GuideScope::All).len(), 2);
}
