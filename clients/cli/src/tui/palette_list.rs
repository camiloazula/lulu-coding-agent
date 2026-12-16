//! The `/` palette (§9.13): with `/` at the start of the input, the
//! commands and skills the word after it matches, drawn as the palette's
//! sheet inside the input box, in the status row's place. The input keeps the keyboard, so the sheet's hint
//! row is the input's keymap (`↑↓ move · enter run · tab complete …`), and
//! the focused row is `cmd_focus`'s: `palette_idx` moves from an exact name.
//! Its title is the group it lists first, in the title row's style.

use ratatui::layout::Rect;

use crate::app::App;
use crate::panels::palette::{command_entries, matching_focused, moved_focus};
use crate::panels::sheet::{Scope, Sheet};
use crate::slash::{command_query, palette};

/// The palette as it shows now, or `None` while it is closed.
fn commands_sheet(app: &App) -> Option<Sheet> {
    let query = command_query(app)?;
    let (mut rows, first) = matching_focused(&command_entries(&palette(app), true), query);
    let focus = rows
        .get(moved_focus(first, app.composer.palette_idx, rows.len()))
        .map(|row| row.id.clone())?;
    // Titled after the group it lists first (`Commands`, or `Skills` when
    // only skills match), as every other sheet is titled; that group's rows
    // then sit under the title without a heading of their own.
    let title = rows
        .first()
        .and_then(|row| row.group.clone())
        .unwrap_or_default();
    for row in &mut rows {
        if row.group.as_deref() == Some(title.as_str()) {
            row.group = None;
        }
    }
    let mut sheet = Sheet::new(&title, Scope::Unnamed, rows)
        .without_filter()
        .read_only();
    sheet.set_focus(&focus);
    Some(sheet)
}

/// The rows the palette asks for (its own borders included), its share of the screen
/// at most (§9.12); 0 while it is closed.
pub(crate) fn palette_height(app: &App) -> u16 {
    commands_sheet(app).map_or(0, |sheet| sheet.height_on(app.screen_rows))
}

/// The rows the palette keeps before the rest of the live area gives up its
/// own (§7): all of them on a short screen; 0 while it is closed.
pub(crate) fn palette_least_height(app: &App) -> u16 {
    commands_sheet(app).map_or(0, |sheet| sheet.least_height_on(app.screen_rows))
}

/// Draw the palette into `area`; its border is `hint` while it
/// `has_keyboard` (the moves act on it), else `line`.
pub(crate) fn render_palette(
    app: &App,
    frame: &mut crate::runtime::terminal::Frame,
    area: Rect,
    has_keyboard: bool,
) {
    if let Some(sheet) = commands_sheet(app) {
        sheet.render_with(
            frame,
            area,
            &crate::events::key_events::input_keymap(app),
            has_keyboard,
        );
    }
}
