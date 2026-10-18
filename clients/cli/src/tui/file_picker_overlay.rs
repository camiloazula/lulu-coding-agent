//! The `@` file picker (§9.14): a sheet titled `Files` with the workspace
//! it lists from, under the input. Each row is a path: the folder it sits
//! in in `muted`, the part the typed query matched bold, a folder ending in
//! `/` with `folder` on the right. The input keeps the keyboard (typing
//! narrows the list), so the hint row is the file picker's keymap.

use ratatui::layout::Rect;

use crate::app::App;
use crate::panels::sheet::{Row, Scope, Sheet};
use agent::file_picker::{self, FileEntry};

/// The picker as it shows now, or `None` while it is closed.
fn picker_sheet(app: &App) -> Option<Sheet> {
    let composer = &app.composer;
    let focus = composer.fp_entries.get(composer.fp_idx)?.rel_path.clone();
    let rows = composer
        .fp_entries
        .iter()
        .map(|entry| row(entry, &composer.fp_last_query))
        .collect();
    let home = std::env::home_dir();
    let folder = crate::format::home(&composer.fp_root, home.as_deref());
    let mut sheet = Sheet::new("Files", Scope::Folder(folder), rows)
        .without_filter()
        .read_only();
    sheet.set_focus(&focus);
    Some(sheet)
}

/// One entry's row for `query` (what follows the `@`).
fn row(entry: &FileEntry, query: &str) -> Row {
    let pick = file_picker::pick(entry, query);
    let row = if pick.is_dir {
        Row::tagged(&pick.path, &pick.label, file_picker::FOLDER)
    } else {
        Row::fact(&pick.path, &pick.label, None)
    };
    row.muted_lead(pick.lead).matched(pick.hits)
}

/// The rows the picker asks for under the input, its share of the screen
/// at most (§9.12); 0 while it is closed.
pub(crate) fn file_picker_height(app: &App) -> u16 {
    picker_sheet(app).map_or(0, |sheet| sheet.height_on(app.screen_rows))
}

/// The rows the picker keeps before the rest of the live area gives up its
/// own (§7): all of them on a short screen; 0 while it is closed.
pub(crate) fn file_picker_least_height(app: &App) -> u16 {
    picker_sheet(app).map_or(0, |sheet| sheet.least_height_on(app.screen_rows))
}

/// Draw the picker into `area`; its border is `hint` while it
/// `has_keyboard` (the moves act on it), else `line`.
pub(crate) fn render_file_picker(
    app: &App,
    frame: &mut crate::runtime::terminal::Frame,
    area: Rect,
    has_keyboard: bool,
) {
    if let Some(sheet) = picker_sheet(app) {
        sheet.render_with(
            frame,
            area,
            &crate::keymap::Keymap::file_picker(),
            has_keyboard,
        );
    }
}
