//! One focus rule for the rounded boxes of the live area (design spec §4,
//! §9.1, §9.12–§9.14): the input box draws its border in `hint` whenever the
//! input, or a list open inside it (a sheet, the `/` palette, the `@` file
//! picker), has the keyboard, and in `line` only while a question has it;
//! the question card keeps `warn`. Each case is drawn whole, in dark and
//! light, and the border of the input box reads back cell by cell.

use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent};

use super::form_sheet_tests::{integrations, model_cfg};
use super::*;
use crate::app::App;
use crate::panels::{ActivePanel, PermissionsSheet};

const WIDTH: u16 = 100;

fn themes() -> [Theme; 2] {
    [
        Theme::default(),
        Theme::new(Background::Light, Depth::TrueColor, DiffPalette::Standard),
    ]
}

/// The one colour of the box whose top border is row `top` and bottom
/// border row `bottom`, `left` cells in: its corners and an edge cell on
/// each side must all agree.
fn box_colour(buffer: &Buffer, left: u16, top: u16, bottom: u16) -> Color {
    let right = buffer.area.width - 1 - left;
    let cells = [
        (left, top),
        (right, top),
        (left + 3, top),
        (left, top + 1),
        (right, top + 1),
        (left, bottom),
        (right, bottom),
        (left + 3, bottom),
    ];
    let colours: Vec<Option<Color>> = cells
        .iter()
        .map(|(x, y)| style_at(buffer, *x, *y).fg)
        .collect();
    assert!(
        colours.iter().all(|colour| *colour == colours[0]),
        "one colour per box: {colours:?} at {cells:?}"
    );
    colours[0].unwrap_or_else(|| panic!("an unpainted border: {:#?}", rows(buffer)))
}

/// The first row at or after `from` whose text starts, `left` cells in,
/// with `corner`.
fn row_with(buffer: &Buffer, from: u16, left: u16, corner: char) -> Option<u16> {
    (from..buffer.area.height).find(|y| {
        buffer[(left, *y)].symbol().starts_with(corner)
            && (0..left).all(|x| buffer[(x, *y)].symbol() == " ")
    })
}

/// The border colour of the input box, which holds an open sheet, the `/`
/// palette or the `@` file picker inside it. There is no second box: nothing
/// is drawn under the input box, and the sides of every row inside it are in
/// its colour, the list's rows included.
fn border_colour(buffer: &Buffer) -> Color {
    let top =
        row_with(buffer, 0, 0, '╭').unwrap_or_else(|| panic!("no input box: {:#?}", rows(buffer)));
    let bottom = row_with(buffer, top, 0, '╰').unwrap();
    let colour = box_colour(buffer, 0, top, bottom);
    assert_eq!(
        bottom,
        buffer.area.height - 1,
        "nothing under the box: {:#?}",
        rows(buffer)
    );
    let right = buffer.area.width - 1;
    for y in top..=bottom {
        for x in [0, right] {
            assert_eq!(
                style_at(buffer, x, y).fg,
                Some(colour),
                "the side at ({x}, {y}): {:#?}",
                rows(buffer)
            );
        }
    }
    colour
}

/// Whether `cursor` is on a row between the box's rule and its bottom
/// border: in the list that has taken the status line's place.
fn in_the_list(buffer: &Buffer, cursor: Option<ratatui::layout::Position>) -> bool {
    let rule = row_with(buffer, 0, 0, '├').unwrap();
    let bottom = row_with(buffer, rule, 0, '╰').unwrap();
    cursor.is_some_and(|at| rule < at.y && at.y < bottom)
}

fn press(app: &mut App, code: KeyCode) {
    crate::events::key_events::press_key(app, KeyEvent::from(code));
}

/// Nothing open: the input has the keyboard, its border `hint`, the caret
/// in it.
#[test]
fn the_idle_input_has_the_hint_border() {
    for theme in themes() {
        with_theme(theme, || {
            let mut app = status_app();
            let (buffer, cursor) = live_area(&mut app, WIDTH);
            assert_eq!(border_colour(&buffer), theme.hint);
            assert!(cursor.is_some());
        });
    }
}

/// A settings sheet takes the keyboard inside the box: the box stays `hint`
/// and the caret is the sheet's, in its filter; `esc` closes it and gives the
/// input the caret back.
#[test]
fn an_open_sheet_keeps_the_hint_border_and_holds_the_caret() {
    for theme in themes() {
        with_theme(theme, || {
            let mut app = status_app();
            app.panel =
                ActivePanel::settings(PermissionsSheet::new(capability_permission::Mode::Manual));
            let (buffer, cursor) = live_area(&mut app, WIDTH);
            assert_eq!(border_colour(&buffer), theme.hint);
            // The caret, if any, is the sheet's (its filter), under the rule.
            assert!(
                cursor.is_none() || in_the_list(&buffer, cursor),
                "{cursor:?}"
            );

            press(&mut app, KeyCode::Esc);
            assert!(!app.panel.is_open());
            let (buffer, cursor) = live_area(&mut app, WIDTH);
            assert_eq!(border_colour(&buffer), theme.hint);
            assert!(cursor.is_some());
        });
    }
}

/// A sub-screen (`Settings › Integrations › MCP server github`) has the
/// keyboard inside the box as its sheet does; `esc back` leaves the sheet it
/// came from with the keyboard.
#[test]
fn a_sub_screen_has_the_hint_border() {
    for theme in themes() {
        with_theme(theme, || {
            let cfg = Arc::new(model_cfg());
            let mut app = App::new(None, Arc::clone(&cfg), Arc::clone(&cfg), None, Vec::new());
            app.panel = integrations(&cfg, "mcp");
            press(&mut app, KeyCode::Enter);
            press(&mut app, KeyCode::Enter);
            let buffer = live_area_buffer(&mut app, WIDTH);
            assert!(
                rows(&buffer)
                    .iter()
                    .any(|row| row.contains("MCP server github")),
                "{:#?}",
                rows(&buffer)
            );
            assert_eq!(border_colour(&buffer), theme.hint);

            press(&mut app, KeyCode::Esc);
            assert!(app.panel.is_open());
            let buffer = live_area_buffer(&mut app, WIDTH);
            assert_eq!(border_colour(&buffer), theme.hint);
        });
    }
}

/// The `/` palette opens inside the box: typing lands in the input (its
/// caret shown after `/mo`), the moves on the list, and the box stays `hint`.
/// Choosing (`tab` completes) or `esc` closes it, and the box is `hint` still.
#[test]
fn the_slash_palette_keeps_the_hint_border_and_the_input_keeps_its_caret() {
    for theme in themes() {
        with_theme(theme, || {
            for close in [KeyCode::Esc, KeyCode::Tab] {
                let mut app = status_app();
                set_input(&mut app, "/mo");
                let (buffer, cursor) = live_area(&mut app, WIDTH);
                assert_eq!(border_colour(&buffer), theme.hint);
                let (top, _) = input_box(&buffer);
                assert_eq!(cursor, Some(position(4 + 3, top + 1)));
                assert_eq!(style_at(&buffer, 5, top + 1).fg, Some(theme.text), "`m`");

                press(&mut app, close);
                let (buffer, cursor) = live_area(&mut app, WIDTH);
                assert_eq!(border_colour(&buffer), theme.hint, "{close:?}");
                assert!(cursor.is_some());
            }
        });
    }
}

/// The `@` file picker opens inside the box as the palette does: the box
/// stays `hint` and the input keeps its caret; `esc` closes it.
#[test]
fn the_file_picker_keeps_the_hint_border_and_the_input_keeps_its_caret() {
    for theme in themes() {
        with_theme(theme, || {
            let mut app = palette_tests::picker_app();
            let (buffer, cursor) = live_area(&mut app, WIDTH);
            assert_eq!(border_colour(&buffer), theme.hint);
            let (top, _) = input_box(&buffer);
            let typed = app.composer.input_buf.chars().count() as u16;
            assert_eq!(cursor, Some(position(4 + typed, top + 1)));

            press(&mut app, KeyCode::Esc);
            let (buffer, cursor) = live_area(&mut app, WIDTH);
            assert_eq!(border_colour(&buffer), theme.hint);
            assert!(cursor.is_some());
        });
    }
}

/// A question has the keyboard: its card keeps `warn`, and the input box,
/// with a sheet or the palette left open inside it, is `line`.
#[test]
fn a_question_leaves_the_input_box_line() {
    for theme in themes() {
        with_theme(theme, || {
            let asking = || {
                let mut app = status_app();
                app.start_stream();
                app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
                    1,
                    "bash",
                    serde_json::json!({ "command": "cargo test" }),
                ));
                app
            };
            let mut app = asking();
            let (buffer, cursor) = live_area(&mut app, WIDTH);
            assert_eq!(border_colour(&buffer), theme.line);
            assert_eq!(cursor, None);
            let card = row_with(&buffer, 0, 2, '╭').unwrap();
            let card_bottom = row_with(&buffer, card, 2, '╰').unwrap();
            assert_eq!(box_colour(&buffer, 2, card, card_bottom), theme.warn);

            let mut app = asking();
            app.panel =
                ActivePanel::settings(PermissionsSheet::new(capability_permission::Mode::Manual));
            let buffer = live_area_buffer(&mut app, WIDTH);
            assert_eq!(border_colour(&buffer), theme.line);

            let mut app = asking();
            set_input(&mut app, "/mo");
            let buffer = live_area_buffer(&mut app, WIDTH);
            assert_eq!(border_colour(&buffer), theme.line);
        });
    }
}
