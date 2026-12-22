//! The palette and the file picker drawn into a buffer at 120 and 50 columns,
//! against the `palette` and `files` mockups. The welcome block is
//! `welcome_tests`.

use crossterm::event::{KeyCode, KeyEvent};

use super::*;

const WIDTHS: [u16; 2] = [120, 50];

/// The rows inside the input box under its rule, where the status line is
/// when no list is open: the open list's own rows, from its title to its
/// keys row. The rule and the box's bottom border are not in them.
fn in_the_box(buffer: &Buffer) -> Vec<String> {
    let rows: Vec<String> = (0..buffer.area.height).map(|y| row_at(buffer, y)).collect();
    let rule = rows
        .iter()
        .position(|row| row.starts_with('├'))
        .unwrap_or_else(|| panic!("no rule in the input box: {rows:#?}"));
    let bottom = rows
        .iter()
        .rposition(|row| row.starts_with('╰'))
        .unwrap_or_else(|| panic!("no input box: {rows:#?}"));
    assert_eq!(bottom, rows.len() - 1, "nothing under the box: {rows:#?}");
    rows[rule + 1..bottom].to_vec()
}

/// Where `text` sits on the buffer's rows: its first cell.
fn cell_of(buffer: &Buffer, text: &str) -> (u16, u16) {
    (0..buffer.area.height)
        .find_map(|y| {
            let row = row_at(buffer, y);
            row.find(text)
                .map(|at| (u16::try_from(row[..at].chars().count()).unwrap(), y))
        })
        .unwrap_or_else(|| panic!("no `{text}`: {:#?}", rows(buffer)))
}

/// The palette mockup: `/mo` typed, and in the input box, under its rule and
/// in the status line's place, a list titled `Commands` in bold text with
/// `esc close` on its right, as every sheet's title is, a blank row, then
/// `/mode` focused (it starts with the typed word) and `/model`, the typed
/// part bold, then the input's keys on the palette's own keys row, the
/// box's last; no status line while it is open, and nothing under the box.
#[test]
fn the_slash_palette_lists_the_commands_the_word_matches() {
    for width in WIDTHS {
        let mut app = status_app();
        set_input(&mut app, "/mo");
        let buffer = live_area_buffer(&mut app, width);
        let list = in_the_box(&buffer);
        let inner: Vec<String> = list
            .iter()
            .map(|row| inside(row).trim_end().to_string())
            .collect();
        assert!(inner[0].starts_with(" Commands"), "{width}: {inner:#?}");
        assert!(inner[0].ends_with("esc close"), "{width}: {inner:#?}");
        assert_eq!(inner[1], "", "{width}: {inner:#?}");
        assert!(inner[2].starts_with("  › /mode"), "{width}: {inner:#?}");
        assert!(inner[3].starts_with("    /model"), "{width}: {inner:#?}");
        let (x, y) = cell_of(&buffer, "Commands");
        assert!(look(&buffer, x, y).1, "{width}: the title is bold");
        let keys = inner[inner.len() - 1].trim();
        if width == 120 {
            assert_eq!(
                keys,
                "↑↓ move  ·  enter run  ·  tab complete  ·  shift+tab mode  ·  ctrl+c clear  ·  \
                 esc close"
            );
        } else {
            assert!(keys.starts_with("↑↓ move"), "{keys}");
            assert!(keys.ends_with("esc close"), "{keys}");
        }
        // The typed `mo` is bold; the rest of the name is not.
        let (x, y) = cell_of(&buffer, "/model");
        assert!(look(&buffer, x + 1, y).1 && look(&buffer, x + 2, y).1);
        assert!(!look(&buffer, x + 3, y).1);
        assert!(
            !rows(&buffer).iter().any(|row| row.contains("‖ Manual")),
            "{width}: no status line while the list is open"
        );
        for row in rows(&buffer) {
            assert!(crate::ui_text::display_width(&row) <= usize::from(width));
        }
    }
}

/// A very long command or skill name never takes its description's place:
/// at 50 columns its label is cut with `…` to the label column, the row
/// stays between the box's sides, and the description still starts on it.
#[test]
fn long_names_are_capped_to_preserve_description_space() {
    let mut app = status_app();
    let name = "a-project-command-with-an-extremely-long-name";
    assert_eq!(name.len(), 45);
    app.settings
        .slash_commands
        .push(agent::SlashCommandSpec::new(name, "Describes it"));
    set_input(&mut app, "/a-project");
    let buffer = live_area_buffer(&mut app, 50);
    let list = in_the_box(&buffer);
    let row = list
        .iter()
        .find(|row| row.contains("/a-project"))
        .unwrap_or_else(|| panic!("no long name: {list:#?}"));
    assert!(row.starts_with('│') && row.ends_with('│'), "{row}");
    assert_eq!(crate::ui_text::display_width(row), 50, "{row}");
    let inner = inside(row);
    assert!(!inner.contains(name), "the name is cut: {inner}");
    let cut = inner.find('…').unwrap_or_else(|| panic!("no `…`: {inner}"));
    let label = inner[..cut].trim_start_matches([' ', '›']);
    assert_eq!(label.chars().count() + 1, crate::panels::sheet::MAX_LABEL);
    assert!(
        inner[cut..].contains("Desc"),
        "the description starts on the row: {inner}"
    );
}

/// `ctrl+k`: the same untitled list with its own filter row, every group,
/// and the input unfocused above it, in the box's status line's place. Typing narrows it; a setting is found
/// by its value and listed as `Tab › Row` with it.
#[test]
fn the_ctrl_k_palette_finds_a_setting_by_its_value() {
    for width in WIDTHS {
        let mut app = status_app();
        let mut cfg = (*app.settings.config).clone();
        cfg.providers
            .entry(agent::ProviderName::openai())
            .or_default()
            .base_url = Some("http://localhost:8000/v1".to_string());
        app.settings.config = std::sync::Arc::new(cfg);
        let session = agent::capabilities_core::SessionMeta {
            id: "3fa2c1".to_string(),
            timestamp: "2026-09-28T14:03:11Z".to_string(),
            model: "openai:gpt".to_string(),
            cwd: "/work".to_string(),
            turns: 14,
            title: Some("Turns end early".to_string()),
            archived: false,
            pinned: None,
        };
        app.open_palette(&[session]);
        let buffer = live_area_buffer(&mut app, width);
        let list = in_the_box(&buffer);
        let inner: Vec<String> = list
            .iter()
            .map(|row| inside(row).trim_end().to_string())
            .collect();
        assert!(
            inner[0].starts_with(" filter  type to narrow the list"),
            "{inner:#?}"
        );
        // The filter's rule, then a blank row (the sheet's rhythm).
        assert!(inner[1].starts_with(" ─"), "{width}: {inner:#?}");
        assert_eq!(inner[2], "", "{width}: {inner:#?}");
        assert_eq!(inner[3], " Commands", "{width}: {inner:#?}");
        assert!(inner[4].starts_with("  › /archive"), "{width}: {inner:#?}");
        assert!(
            !rows(&buffer).iter().any(|row| row.contains("42%")),
            "{width}"
        );

        for ch in "8000".chars() {
            app.panel.send_key(
                KeyEvent::from(KeyCode::Char(ch)),
                &mut app.settings.config,
                &mut app.settings.global_config,
                &app.settings.config_writer,
            );
        }
        let buffer = live_area_buffer(&mut app, width);
        let inner: Vec<String> = in_the_box(&buffer)
            .iter()
            .map(|row| inside(row).trim_end().to_string())
            .collect();
        assert!(inner[0].starts_with(" filter 8000"), "{inner:#?}");
        assert_eq!(inner[3], " Settings", "{width}: {inner:#?}");
        let found = &inner[4];
        assert!(
            found.starts_with("  › Model › Base URL"),
            "{width}: {found}"
        );
        assert!(found.contains("http://localhost"), "{width}: {found}");
        if width == 120 {
            assert!(
                found.ends_with("openai") || found.contains("openai"),
                "{found}"
            );
            assert!(found.ends_with("http://localhost:8000/v1 ▸"), "{found}");
            assert_eq!(
                inner[inner.len() - 1].trim(),
                "enter open  ·  esc close",
                "one row: nothing to move to"
            );
        }
    }
}

/// `ctrl+k` finds a command by a word of its description or a keyword, not
/// only its name: `detail`, `inspect` and `diff` each find `/expand`, whose
/// row reads its description then its key, `· ctrl+o` (the keymap's).
#[test]
fn the_ctrl_k_palette_finds_expand_by_its_words_and_shows_its_key() {
    let key = crate::keymap::DETAIL.label();
    assert_eq!(key, "ctrl+o");
    for query in ["detail", "inspect", "diff", "Reason"] {
        let mut app = status_app();
        app.open_palette(&[]);
        for ch in query.chars() {
            app.panel.send_key(
                KeyEvent::from(KeyCode::Char(ch)),
                &mut app.settings.config,
                &mut app.settings.global_config,
                &app.settings.config_writer,
            );
        }
        let buffer = live_area_buffer(&mut app, 120);
        let inner: Vec<String> = in_the_box(&buffer)
            .iter()
            .map(|row| inside(row).trim_end().to_string())
            .collect();
        assert_eq!(inner[3], " Commands", "{query}: {inner:#?}");
        let row = inner
            .iter()
            .find(|row| row.contains("/expand"))
            .unwrap_or_else(|| panic!("{query}: no /expand: {inner:#?}"));
        assert!(
            row.ends_with(&format!(
                "Open the last step in full: output, diff, reasoning · {key}"
            )),
            "{query}: {row}"
        );
    }
    // The `/` list under the input is found by names alone.
    let mut app = status_app();
    set_input(&mut app, "/detail");
    assert!(crate::slash::cmd_matches(&app).is_empty());
    set_input(&mut app, "/exp");
    let buffer = live_area_buffer(&mut app, 120);
    let (x, y) = cell_of(&buffer, "/expand");
    let row = row_at(&buffer, y);
    assert!(row.contains(&format!("reasoning · {key}")), "{x}: {row}");
}

pub(super) fn picker_app() -> crate::app::App {
    let mut app = status_app();
    let home = std::env::home_dir().unwrap_or_else(|| std::path::PathBuf::from("/home/me"));
    app.composer.fp_root = home.join("Development/lulu-coding-agent");
    set_input(
        &mut app,
        "why is the status bar hidden when @clients/cli/src/tu",
    );
    // What `file_picker::query_files` lists for `clients/cli/src/tu`: the
    // entries of that folder whose name holds `tu`, folders first.
    app.composer.picker = agent::file_picker::Picker::listing(
        "clients/cli/src/tu",
        [
            ("clients/cli/src/tui", true),
            ("clients/cli/src/turn", true),
            ("clients/cli/src/setup.rs", false),
        ]
        .into_iter()
        .map(|(path, is_dir)| agent::file_picker::FileEntry {
            rel_path: path.to_string(),
            name: path.rsplit('/').next().unwrap().to_string(),
            is_dir,
            len: 0,
        })
        .collect(),
    );
    app
}

/// The picker's title words for [`picker_app`]'s folder, as this platform
/// spells a folder.
pub(super) const IN_PICKED_FOLDER: &str = if cfg!(windows) {
    r"in ~\Development\lulu-coding-agent"
} else {
    "in ~/Development/lulu-coding-agent"
};

/// The files mockup: a list titled `Files` inside the box with the workspace, a folder
/// ending in `/` with `folder` on the right, the folder a path sits in in
/// `muted`, the typed part bold, and the picker's keys.
#[test]
fn the_file_picker_is_a_sheet_titled_files() {
    for width in WIDTHS {
        let mut app = picker_app();
        let buffer = live_area_buffer(&mut app, width);
        let inner: Vec<String> = in_the_box(&buffer)
            .iter()
            .map(|row| inside(row).trim_end().to_string())
            .collect();
        assert!(
            inner[0].starts_with(&format!(" Files   {IN_PICKED_FOLDER}")),
            "{width}: {inner:#?}"
        );
        assert_eq!(inner[1], "");
        for (row, path) in inner[2..4].iter().zip(["tui/", "turn/"]) {
            assert!(row.contains(&format!("clients/cli/src/{path}")), "{row}");
            assert!(row.ends_with("folder"), "{width}: {row}");
        }
        assert!(
            inner[2].starts_with("  › clients/cli/src/tui/"),
            "{inner:#?}"
        );
        assert_eq!(inner[4], "    clients/cli/src/setup.rs");
        // The files mockup: nothing for a detail line, so one blank row and
        // the keys.
        assert_eq!(inner[5], "", "{width}: {inner:#?}");
        assert_eq!(inner.len(), 7, "{width}: {inner:#?}");
        assert!(inner[inner.len() - 1].trim().ends_with("esc close"));
        let current_theme = crate::theme::theme();
        let (x, y) = cell_of(&buffer, "clients/cli/src/setup.rs");
        assert_eq!(
            look(&buffer, x, y),
            (Some(current_theme.muted), false),
            "its folder"
        );
        assert_eq!(
            look(&buffer, x + 16, y),
            (Some(current_theme.text), false),
            "`se`"
        );
        assert_eq!(
            look(&buffer, x + 18, y),
            (Some(current_theme.text), true),
            "`tu` typed"
        );
        assert_eq!(
            look(&buffer, x + 19, y),
            (Some(current_theme.text), true),
            "`tu` typed"
        );
        assert_eq!(
            look(&buffer, x + 20, y),
            (Some(current_theme.text), false),
            "the rest"
        );
        assert!(!rows(&buffer).iter().any(|row| row.contains("‖ Manual")));
    }
}
