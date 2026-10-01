//! The welcome block (design spec §9.16, the design canvas's option B)
//! drawn into a buffer at 120, 80 and 50 columns, in dark and light: the
//! block logo (or the prompt mark) with the details beside it, no border,
//! no recent sessions.

use ratatui::widgets::Paragraph;

use super::*;
use crate::runtime::welcome::{Welcome, LARGE, MARK_WIDTH, SMALL};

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

/// The filled cells at `width`: the logo's `#` cells from the gutter on
/// the first row after the blank one, or the prompt mark's cursor.
fn filled_cells(width: u16) -> Vec<(u16, u16)> {
    let logo = match width {
        120 => Some(&LARGE),
        80 => Some(&SMALL),
        _ => None,
    };
    let Some(logo) = logo else {
        // The mark's cursor: its third row, six and seven columns in.
        return vec![(2 + 6, 3), (2 + 7, 3)];
    };
    let mut cells = Vec::new();
    for (y, row) in (1..).zip(logo.grid()) {
        for (x, cell) in (2..).zip(row.chars()) {
            if cell == '#' {
                cells.push((x, y));
            }
        }
    }
    cells
}

fn dark_and_light() -> [Theme; 2] {
    [
        Theme::default(),
        Theme::new(Mode::Light, Depth::TrueColor, DiffPalette::Standard),
    ]
}

/// What each width shows, row for row.
fn expected(width: u16) -> Vec<String> {
    let at = |columns: usize, text: &str| format!("{}{text}", " ".repeat(columns));
    match width {
        120 => vec![
            String::new(),
            at(52, "lulu  0.1.0  ·  coding agent for local LLMs"),
            at(52, "~/Development/lulu-coding-agent  ·  main  ·  Rust"),
            String::new(),
            at(52, "Model   openai · nemotron-3.5-lightning"),
            at(
                52,
                "Mode    ● default  Confirm every file write/edit and shell comman…",
            ),
            at(52, "Effort  low"),
            at(52, "Guide   CLAUDE.md → GUIDELINES.md"),
            String::new(),
        ],
        80 => vec![
            String::new(),
            at(33, "lulu  0.1.0  ·  coding agent for local LLMs"),
            at(33, "…/lulu-coding-agent  ·  main  ·  Rust"),
            at(33, "Model   openai · nemotron-3.5-lightning"),
            at(33, "Mode    ● default  Confirm every file write/…"),
            at(33, "Effort  low"),
            String::new(),
        ],
        _ => vec![
            String::new(),
            "  ╭────────╮".to_string(),
            "  │  ❯     │    lulu  0.1.0".to_string(),
            "  │        │    ~/Development/lulu-coding-agent".to_string(),
            "  ╰────────╯".to_string(),
            String::new(),
            "  Model   openai · nemotron-3.5-lightning".to_string(),
            "  Mode    ● default  Confirm every file write/e…".to_string(),
            String::new(),
        ],
    }
}

/// At each width, in dark and light: the rows are the mockup's, every
/// filled cell is a space on `accent`, and no other cell has a background.
#[test]
fn the_welcome_draws_at_each_width_in_dark_and_light() {
    for width in [120, 80, 50] {
        let filled = filled_cells(width);
        assert!(!filled.is_empty());
        for theme in dark_and_light() {
            let buffer = drawn(&Welcome::sample(), width, theme);
            assert_eq!(every_row(&buffer), expected(width), "{width}");
            for (at, cell) in buffer.content().iter().enumerate() {
                let (x, y) = buffer.pos_of(at);
                if filled.contains(&(x, y)) {
                    assert_eq!(cell.symbol(), " ", "{width}: ({x}, {y})");
                    assert_eq!(cell.bg, theme.accent, "{width}: ({x}, {y})");
                } else {
                    assert_eq!(cell.bg, Color::Reset, "{width}: ({x}, {y})");
                }
            }
        }
    }
}

/// At 120 columns the seven detail rows sit beside the logo's seven rows,
/// all starting in one column after the gutter, the logo and four blank
/// columns: the third beside the logo is blank, the fourth (Model) beside
/// its blank row, Guide beside its foot.
#[test]
fn the_details_align_with_the_logo_rows() {
    let buffer = drawn(&Welcome::sample(), 120, Theme::default());
    let column = 2 + u16::try_from(LARGE.width()).unwrap() + 4;
    assert_eq!(column, 52);
    let starts = |y: u16| {
        (column..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol().to_string())
            .collect::<String>()
    };
    for (y, start) in [
        (1, "lulu"),
        (2, "~/Development"),
        (4, "Model"),
        (5, "Mode"),
        (6, "Effort"),
        (7, "Guide"),
    ] {
        assert!(starts(y).starts_with(start), "row {y}: {}", starts(y));
        assert_eq!(buffer[(column - 1, y)].symbol(), " ", "row {y}: the gap");
    }
    assert!(starts(3).trim().is_empty(), "the details' blank row");
    let accent = Theme::default().accent;
    // The logo: rows 1 to 7, its 4th blank, its foot the last.
    for y in 1..=7 {
        assert_eq!(buffer[(2, y)].bg == accent, y != 4, "row {y}");
    }
    // The foot: each letter's ten columns filled, two blank between them.
    for x in 2..48 {
        let between = (x - 2) % 12 >= 10;
        assert_eq!(
            buffer[(x, 7)].bg == accent,
            !between,
            "the foot, column {x}"
        );
    }
    assert_eq!(buffer[(48, 7)].bg, Color::Reset);
    assert!(every_row(&buffer)[8].is_empty());
}

/// A model name too long for the row is cut with `…` two columns before
/// the edge.
#[test]
fn a_long_model_name_is_cut_at_the_right_edge() {
    let welcome = Welcome {
        model: Some(format!("openai · {}", "very-long-model-name-".repeat(6))),
        ..Welcome::sample()
    };
    for width in [120, 80, 50] {
        let buffer = drawn(&welcome, width, Theme::default());
        let row = every_row(&buffer)
            .into_iter()
            .find(|row| row.contains("Model   openai"))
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
        }
        // Only the minimal width's prompt mark draws a box, and only around
        // the mark itself.
        let boxed = rows.iter().filter(|row| row.contains('╭')).count();
        assert_eq!(boxed, usize::from(width < 60), "{width}");
        if width < 60 {
            assert_eq!(rows[1].chars().count(), 2 + MARK_WIDTH);
        }
    }
}

/// Under `NO_COLOR` nothing is painted, so a filled cell is a `█` in the
/// terminal's own colour and the logo still reads.
#[test]
fn with_no_color_the_logo_is_drawn_in_blocks() {
    let theme = Theme::new(Mode::Dark, Depth::None, DiffPalette::Standard);
    for width in [120, 80, 50] {
        let buffer = drawn(&Welcome::sample(), width, theme);
        assert_eq!(painted(&buffer), [], "{width}");
        let filled = filled_cells(width);
        for (at, cell) in buffer.content().iter().enumerate() {
            let here = buffer.pos_of(at);
            let block = cell.symbol() == "█";
            assert_eq!(block, filled.contains(&here), "{width}: {here:?}");
        }
    }
}

/// The Mode row's value is the mode as the status line shows it (§9.3):
/// its glyph and word in its own token, the blurb after it in `hint`; at
/// every width, in dark and light.
#[test]
fn the_mode_row_shows_the_modes_glyph_in_its_token() {
    use capability_permission::Mode as Permission;
    for theme in dark_and_light() {
        for (mode, glyph, token) in [
            (Permission::Default, "●", theme.mode_default),
            (Permission::Auto, "◆", theme.mode_auto),
            (Permission::Bypass, "▲", theme.mode_bypass),
        ] {
            let welcome = Welcome {
                mode,
                ..Welcome::sample()
            };
            for width in [120, 80, 50] {
                let buffer = drawn(&welcome, width, theme);
                let label = format!("Mode    {glyph} {}  ", mode.as_str());
                let (y, row) = (0..)
                    .zip(every_row(&buffer))
                    .find(|(_, row)| row.contains("Mode    "))
                    .unwrap();
                let start = row.find(&label).unwrap_or_else(|| panic!("{row}"));
                let x = u16::try_from(row[..start].chars().count()).unwrap() + 8;
                let word = u16::try_from(mode.as_str().len()).unwrap();
                for column in x..x + 2 + word {
                    assert_eq!(buffer[(column, y)].fg, token, "{mode:?} at {width}");
                }
                assert_eq!(buffer[(x, y)].symbol(), glyph);
                assert_eq!(buffer[(x + 4 + word, y)].fg, theme.hint, "the blurb");
                assert_eq!(buffer[(x - 8, y)].fg, theme.hint, "the label");
            }
        }
    }
}
