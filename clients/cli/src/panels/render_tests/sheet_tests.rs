//! The sheet (design spec §9.12) drawn into a buffer: its box, title row,
//! tabs, filter, every row kind, the field editor, the question, scrolling,
//! and the four settings sheets on it.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Modifier;

use super::*;
use crate::format::Unset;
use crate::panels::sheet::{Row, Scope, Sheet};

const WIDTH: u16 = 80;

/// One row of every kind, in two groups, focused on its first choice.
fn every_kind() -> Sheet {
    Sheet::new(
        "Server",
        Scope::Saved,
        vec![
            Row::choice("stdio", "Stdio", true)
                .describe("A local program")
                .in_group("Transport"),
            Row::choice("http", "Http", false).in_group("Transport"),
            Row::toggle("enabled", "Enabled", true).in_group("Settings"),
            Row::toggle("verbose", "Verbose", false).in_group("Settings"),
            Row::value("timeout", "Timeout", Some("45"), Unset::Default(None))
                .in_group("Settings")
                .detail("Seconds to wait for the server to start"),
            Row::value("token", "Token", None, Unset::NotSet).in_group("Settings"),
            Row::link("tools", "Tools", "12").in_group("Settings"),
            Row::locked("name", "Name").in_group("Settings"),
            Row::action("reload", "Reload", false),
            Row::action("delete", "Delete this server", true),
        ],
    )
    .with_note("A server Lulu starts")
}

/// The scope on the title row names the Lulu home: `~/.lulu` by default (the
/// words every golden screen carries), and wherever `--home` / `LULU_HOME`
/// put it otherwise, for all three scopes that name a place.
#[test]
fn the_scope_words_name_the_lulu_home() {
    let title = |sheet: &Sheet| {
        let (buffer, _) = draw_sheet(sheet, sheet.height(), Theme::default());
        inside(&rows(&buffer)[1]).trim_end().to_string()
    };
    let rows_of = || vec![Row::toggle("a", "A", true)];
    for (scope, default_words, moved_words) in [
        (
            Scope::Saved,
            "saved to ~/.lulu/config.yaml",
            "saved to /tmp/x/config.yaml",
        ),
        (
            Scope::SavedWithKeys,
            "saved to ~/.lulu/config.yaml · API keys in the OS keyring",
            "saved to /tmp/x/config.yaml · API keys in the OS keyring",
        ),
        (
            Scope::Sessions,
            "saved in ~/.lulu/sessions",
            "saved in /tmp/x/sessions",
        ),
    ] {
        let by_default = Sheet::new("Title", scope.clone(), rows_of());
        assert!(
            title(&by_default).contains(default_words),
            "{}",
            title(&by_default)
        );
        let moved = Sheet::new("Title", scope, rows_of()).with_home_label("/tmp/x");
        assert!(title(&moved).contains(moved_words), "{}", title(&moved));
        assert!(!title(&moved).contains("~/.lulu"));
    }
}

/// `sheet` drawn `height` rows tall, in `theme`: the buffer and the cursor.
fn draw_sheet(
    sheet: &Sheet,
    height: u16,
    theme: Theme,
) -> (Buffer, Option<ratatui::layout::Position>) {
    draw_sheet_at(sheet, WIDTH, height, theme)
}

/// `sheet` drawn `width` by `height`, in `theme`: the buffer and the cursor.
fn draw_sheet_at(
    sheet: &Sheet,
    width: u16,
    height: u16,
    theme: Theme,
) -> (Buffer, Option<ratatui::layout::Position>) {
    let area = Rect::new(0, 0, width, height);
    let mut buffer = Buffer::empty(area);
    let cursor = with_theme(theme, || {
        let mut frame = Frame::for_test(&mut buffer);
        sheet.render(&mut frame, area, true);
        frame.cursor_position()
    });
    (buffer, cursor)
}

/// The row whose text (inside the box) contains `text`, and its y.
fn find(buffer: &Buffer, text: &str) -> (u16, String) {
    (0..buffer.area.height)
        .map(|y| (y, row_at(buffer, y)))
        .find(|(_, row)| row.contains(text))
        .unwrap_or_else(|| panic!("no `{text}`: {:#?}", rows(buffer)))
}

/// The style of the first cell of `text` on the row that shows it.
fn style_of(buffer: &Buffer, text: &str) -> ratatui::style::Style {
    let (y, row) = find(buffer, text);
    let x = crate::ui_text::display_width(&row[..row.find(text).unwrap()]) as u16;
    style_at(buffer, x, y)
}

/// The style of `value`'s first cell, the last time it shows on `label`'s row.
fn value_style(buffer: &Buffer, label: &str, value: &str) -> ratatui::style::Style {
    let (y, row) = find(buffer, label);
    let x = crate::ui_text::display_width(&row[..row.rfind(value).unwrap()]) as u16;
    style_at(buffer, x, y)
}

fn press(sheet: &mut Sheet, code: KeyCode) {
    sheet.handle_key(KeyEvent::from(code));
}

/// However narrow the terminal, a sheet draws without a panic: with filter
/// text, mid-edit and mid-question, and in the live area with a sheet open;
/// the cursor stays inside the box.
#[test]
fn a_narrow_sheet_draws_without_a_panic() {
    let mut filtered = every_kind();
    press(&mut filtered, KeyCode::Char('t'));
    let mut editing = every_kind();
    editing.set_focus("timeout");
    press(&mut editing, KeyCode::Enter);
    press(&mut editing, KeyCode::Char('0'));
    let mut asking = every_kind();
    asking.set_focus("delete");
    press(&mut asking, KeyCode::Enter);
    for sheet in [&filtered, &editing, &asking] {
        for width in 0..=12 {
            for height in 0..=sheet.height() {
                let (_, cursor) = draw_sheet_at(sheet, width, height, Theme::default());
                if let Some(cursor) = cursor {
                    assert!(cursor.x < width && cursor.y < height, "{width}x{height}");
                }
            }
        }
    }
    use crate::panels::sheet::SheetOwner;
    for width in 1..=12 {
        let mut app = status_app();
        let mut permissions =
            super::super::PermissionsSheet::new(capability_permission::Mode::Manual);
        press(permissions.sheet_mut(), KeyCode::Char('d'));
        app.panel = super::super::ActivePanel::settings(permissions);
        live_area(&mut app, width);
    }
}

/// The four settings sheets on the sheet: their titles, their scope (every
/// change is saved), and the way out on the title row.
#[test]
fn the_settings_sheets_state_their_scope() {
    use crate::panels::sheet::SheetOwner;
    let cfg = Config::default();
    let sheets: [(&dyn Fn() -> String, &str); 4] = [
        (
            &|| {
                draw_title(
                    super::super::PermissionsSheet::new(capability_permission::Mode::Manual)
                        .sheet(),
                )
            },
            " Permissions   saved to ~/.lulu/config.yaml",
        ),
        (
            &|| draw_title(super::super::EffortSheet::new(&["off", "low"], "low").sheet()),
            " Effort   saved to ~/.lulu/config.yaml",
        ),
        (
            &|| draw_title(super::super::ProfileSheet::new(agent::config::Profile::Agents).sheet()),
            " Profile   saved to ~/.lulu/config.yaml",
        ),
        (
            &|| draw_title(LogsSheet::new(&cfg).sheet()),
            " Logs   saved to ~/.lulu/config.yaml",
        ),
    ];
    for (title, starts) in sheets {
        let title = title();
        assert!(title.starts_with(starts), "{title}");
        assert!(title.ends_with("esc close "), "{title}");
    }
}

fn draw_title(sheet: &Sheet) -> String {
    let (buffer, _) = draw_sheet(sheet, sheet.height(), Theme::default());
    inside(&row_at(&buffer, 1))
}

/// In the live area the sheet sits inside the input box, under its rule and
/// in the status line's place, and the terminal's cursor is in its filter,
/// not the input.
#[test]
fn an_open_sheet_holds_the_cursor_in_its_filter() {
    let mut app = status_app();
    app.panel = super::super::ActivePanel::settings(super::super::PermissionsSheet::new(
        capability_permission::Mode::Manual,
    ));
    let (buffer, cursor) = live_area(&mut app, WIDTH);
    let (y, _) = find(&buffer, "filter");
    assert_eq!(cursor, Some(position(9, y)));
    let text = rows(&buffer);
    let title = text
        .iter()
        .position(|row| row.contains("Settings   saved to ~/.lulu/config.yaml"))
        .unwrap();
    assert_eq!(text[title - 1], border(WIDTH, '├', '┤'), "{text:#?}");
    assert!(
        text[title - 2].starts_with("│ ❯"),
        "the input above: {text:#?}"
    );
    assert_eq!(
        text.last().map(String::as_str),
        Some(border(WIDTH, '╰', '╯').as_str()),
        "the box's bottom border ends the sheet: {text:#?}"
    );
    assert!(
        !text.iter().any(|row| row.contains("‖ Manual")),
        "no status line while the sheet is open: {text:#?}"
    );
}

mod rows;
mod scrolling;
