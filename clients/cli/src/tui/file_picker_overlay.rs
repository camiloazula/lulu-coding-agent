//! The `@` file picker (§9.14): a sheet titled `Files` with the workspace
//! it lists from, under the input. Each row is a path: the folder it sits
//! in in `muted`, the part the typed query matched bold, a folder ending in
//! `/` with `folder` on the right. The input keeps the keyboard (typing
//! narrows the list), so the hint row is the file picker's keymap.

use ratatui::layout::Rect;

use crate::app::App;
use crate::file_picker::FileEntry;
use crate::panels::palette::fuzzy;
use crate::panels::sheet::{Row, Scope, Sheet};

/// What a folder shows on the right.
const FOLDER: &str = "folder";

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
    let mut label = entry.rel_path.clone();
    if entry.is_dir {
        label.push('/');
    }
    // The folder the entry sits in: everything up to its last `/`.
    let lead = entry
        .rel_path
        .rfind('/')
        .map_or(0, |at| entry.rel_path[..=at].chars().count());
    let row = if entry.is_dir {
        Row::tagged(&entry.rel_path, &label, FOLDER)
    } else {
        Row::fact(&entry.rel_path, &label, None)
    };
    row.muted_lead(lead).matched(hits(entry, query, lead))
}

/// Where `query` sits in the entry's path, as `file_picker::query_files`
/// found it: after a `/`, the rest in the entry's name; otherwise in its
/// name first, then anywhere in its path.
fn hits(entry: &FileEntry, query: &str, lead: usize) -> Vec<usize> {
    let tail = query.rsplit_once('/').map_or(query, |(_, tail)| tail);
    let in_name = fuzzy::within(&entry.rel_path.chars().skip(lead).collect::<String>(), tail)
        .map(|found| found.hits.iter().map(|at| at + lead).collect());
    if query.contains('/') {
        return in_name.unwrap_or_default();
    }
    in_name
        .or_else(|| fuzzy::within(&entry.rel_path, query).map(|found| found.hits))
        .unwrap_or_default()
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
