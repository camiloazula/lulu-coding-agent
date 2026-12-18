//! The sheet's behaviour (§9.12, §6): focus, the filter, groups, tabs, the
//! field editor and the question, driven through its own keymap.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::*;
use crate::format::Unset;
use crate::keymap::test_keys::{press as key_event, universe};
use crate::keymap::Action;

fn press(sheet: &mut Sheet, code: KeyCode) -> SheetEvent {
    sheet.apply_key(KeyEvent::from(code))
}

fn ctrl(sheet: &mut Sheet, ch: char) -> SheetEvent {
    sheet.apply_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL))
}

fn type_text(sheet: &mut Sheet, text: &str) {
    for ch in text.chars() {
        assert_eq!(press(sheet, KeyCode::Char(ch)), SheetEvent::None);
    }
}

fn focus(sheet: &Sheet) -> String {
    sheet
        .focused()
        .map(|row| row.id.clone())
        .unwrap_or_default()
}

fn labels(sheet: &Sheet) -> Vec<String> {
    sheet.shown().iter().map(|row| row.label.clone()).collect()
}

/// One row of every kind, in two groups.
fn every_kind() -> Sheet {
    Sheet::new(
        "Server",
        Scope::Saved,
        vec![
            Row::choice("stdio", "Stdio", true).in_group("Transport"),
            Row::choice("http", "Http", false).in_group("Transport"),
            Row::toggle("enabled", "Enabled", true).in_group("Settings"),
            Row::locked("name", "Name").in_group("Settings"),
            Row::value("timeout", "Timeout", Some("45"), Unset::Default(None)).in_group("Settings"),
            Row::value("token", "Token", None, Unset::NotSet).in_group("Settings"),
            Row::link("tools", "Tools", "12").in_group("Settings"),
            Row::action("reload", "Reload", false),
            Row::action("delete", "Delete this server", true),
        ],
    )
}

mod editing;
mod layout;
mod options;
mod rows;
