//! Sheet tests of the list: focus, the filter, groups, each row kind's key and the field editor.

use super::*;
use crate::panels::sheet::activity::CLOSE;

#[test]
fn a_sheet_opens_on_its_chosen_option_or_its_first_row() {
    assert_eq!(focus(&every_kind()), "stdio");
    let rows = vec![Row::choice("a", "A", false), Row::choice("b", "B", true)];
    assert_eq!(focus(&Sheet::new("T", Scope::Saved, rows)), "b");
    let rows = vec![Row::locked("a", "A"), Row::toggle("b", "B", false)];
    assert_eq!(focus(&Sheet::new("T", Scope::Saved, rows)), "b");
}

#[test]
fn arrows_move_the_focus_past_locked_rows_and_stop_at_the_ends() {
    let mut sheet = every_kind();
    press(&mut sheet, KeyCode::Up);
    assert_eq!(focus(&sheet), "stdio", "stops at the top");
    press(&mut sheet, KeyCode::Down);
    press(&mut sheet, KeyCode::Down);
    assert_eq!(focus(&sheet), "enabled");
    press(&mut sheet, KeyCode::Down);
    assert_eq!(focus(&sheet), "timeout", "the locked row is skipped");
    press(&mut sheet, KeyCode::Up);
    assert_eq!(focus(&sheet), "enabled", "and skipped going up");
    for _ in 0..10 {
        press(&mut sheet, KeyCode::Down);
    }
    assert_eq!(focus(&sheet), "delete", "stops at the bottom");
}

/// §6.1: letters filter the list, and no bare letter is ever an action.
#[test]
fn letters_filter_the_list_and_a_bare_letter_is_never_an_action() {
    let mut sheet = every_kind();
    type_text(&mut sheet, "TRAN");
    assert_eq!(labels(&sheet), ["Stdio", "Http"], "the group, either case");
    for _ in 0..4 {
        press(&mut sheet, KeyCode::Backspace);
    }
    assert_eq!(labels(&sheet).len(), 9);
    type_text(&mut sheet, "Tim");
    assert_eq!(labels(&sheet), ["Timeout"]);
    assert_eq!(focus(&sheet), "timeout", "the focus follows the match");
    assert_eq!(sheet.filter(), Some("Tim"));
    type_text(&mut sheet, "eout ser");
    assert_eq!(sheet.filter(), Some("Timeout ser"), "space is text");
    assert!(labels(&sheet).is_empty());
    for _ in 0.."Timeout ser".len() {
        press(&mut sheet, KeyCode::Backspace);
    }
    assert_eq!(labels(&sheet).len(), 9);
    assert_eq!(focus(&sheet), "timeout", "widening keeps the focus");
    type_text(&mut sheet, "zz");
    assert!(labels(&sheet).is_empty());
    assert_eq!(sheet.focused(), None);
    assert_eq!(sheet.keymap().bindings(), [CLOSE], "nothing to move or use");

    // In every row's list state, every letter and space types, none
    // resolves.
    let mut sheet = every_kind();
    for _ in 0..9 {
        let keymap = sheet.keymap();
        for ch in ('a'..='z').chain('A'..='Z').chain([' ']) {
            for modifiers in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
                let event = KeyEvent::new(KeyCode::Char(ch), modifiers);
                assert_eq!(keymap.resolve(event), None, "{ch} on {}", focus(&sheet));
                assert!(keymap.is_typing(event), "{ch} on {}", focus(&sheet));
            }
        }
        press(&mut sheet, KeyCode::Down);
    }
}

/// §9.12: `enter` turns a toggle on or off in place, like it acts on every
/// other row; `space` toggles nothing, it is filter text like a letter.
#[test]
fn enter_toggles_in_place_and_space_is_filter_text() {
    let mut sheet = every_kind();
    type_text(&mut sheet, "en");
    assert_eq!(focus(&sheet), "enabled");
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Toggle("enabled".to_string())
    );
    assert_eq!(focus(&sheet), "enabled", "the focus stays on the toggle");
    assert_eq!(sheet.step, SheetActivity::List);
    assert_eq!(sheet.filter(), Some("en"));
    let space = KeyEvent::from(KeyCode::Char(' '));
    assert_eq!(sheet.keymap().resolve(space), None, "space on a toggle");
    assert_eq!(sheet.apply_key(space), SheetEvent::None);
    assert_eq!(sheet.filter(), Some("en "));
    // The filter is matched trimmed: a space between words narrows, one at
    // the end does not yet.
    assert_eq!(labels(&sheet), ["Enabled", "Token"]);
    assert_eq!(focus(&sheet), "enabled");
}

#[test]
fn a_sheet_without_a_filter_ignores_letters_and_space() {
    let mut sheet = every_kind().without_filter();
    sheet.set_focus("enabled");
    for ch in ['h', ' '] {
        let event = KeyEvent::from(KeyCode::Char(ch));
        assert!(!sheet.keymap().is_typing(event), "{ch:?}");
        assert_eq!(sheet.apply_key(event), SheetEvent::None, "{ch:?}");
    }
    assert_eq!(labels(&sheet).len(), 9);
}

#[test]
fn groups_get_a_heading_and_lose_it_when_filtered_out() {
    let sheet = every_kind();
    let items = Sheet::items(sheet.shown(), false);
    let headings: Vec<&str> = items
        .iter()
        .filter_map(|item| match item {
            Item::Group(name) => Some(*name),
            Item::Row(_) | Item::Gap => None,
        })
        .collect();
    assert_eq!(headings, ["Transport", "Settings"]);
    assert_eq!(items.len(), 11);

    let mut sheet = every_kind();
    type_text(&mut sheet, "reload");
    assert_eq!(
        Sheet::items(sheet.shown(), true),
        [Item::Row(&sheet.rows()[7])]
    );
}

/// §9.12's rhythm: one blank row between groups (the ungrouped rows after
/// a group too) and above a destructive action that follows other rows;
/// none before the first row, and none without `gaps` (a short sheet).
#[test]
fn groups_and_a_destructive_action_are_set_apart_by_one_blank_row() {
    let sheet = every_kind();
    let at = |items: &[Item<'_>]| -> Vec<usize> {
        items
            .iter()
            .enumerate()
            .filter(|(_, item)| **item == Item::Gap)
            .map(|(at, _)| at)
            .collect()
    };
    let items = Sheet::items(sheet.shown(), true);
    // Transport, Stdio, Http, gap, Settings, 5 rows, gap, Reload, gap,
    // Delete this server.
    assert_eq!(at(&items), [3, 10, 12], "{items:#?}");
    assert_eq!(items[4], Item::Group("Settings"));
    assert!(at(&Sheet::items(sheet.shown(), false)).is_empty());
    let actions = [Row::action("a", "A", true), Row::action("b", "B", true)];
    assert!(
        at(&Sheet::items(&actions, true)).is_empty(),
        "no rows before"
    );
}

/// Each kind answers to its one key (§9.12).
#[test]
fn each_row_kind_answers_to_its_key() {
    let mut sheet = every_kind();
    let on = |sheet: &mut Sheet, id: &str| sheet.set_focus(id);
    let words = |sheet: &Sheet| {
        sheet
            .keymap()
            .bindings()
            .iter()
            .map(|binding| format!("{} {}", binding.label(), binding.action.words()))
            .collect::<Vec<_>>()
    };

    on(&mut sheet, "http");
    assert_eq!(words(&sheet), ["↑↓ move", "enter use", "esc close"]);
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Choose("http".into())
    );
    assert_eq!(ctrl(&mut sheet, 's'), SheetEvent::None, "no save key");

    on(&mut sheet, "enabled");
    assert_eq!(
        words(&sheet),
        ["↑↓ move", "enter turn on or off", "esc close"]
    );
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Toggle("enabled".into())
    );

    on(&mut sheet, "tools");
    assert_eq!(words(&sheet), ["↑↓ move", "enter open", "esc close"]);
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Open("tools".into())
    );

    on(&mut sheet, "reload");
    assert_eq!(words(&sheet), ["↑↓ move", "enter run", "esc close"]);
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Run("reload".into())
    );

    on(&mut sheet, "timeout");
    assert_eq!(words(&sheet), ["↑↓ move", "enter edit", "esc close"]);

    on(&mut sheet, "name");
    assert_ne!(focus(&sheet), "name", "a locked row never takes the focus");

    assert_eq!(press(&mut sheet, KeyCode::Esc), SheetEvent::Close);
}

/// The one field editor: enter edits the value, `ctrl+u` clears it, esc
/// cancels (nothing is saved), enter saves and moves to the next row.
#[test]
fn the_field_editor_edits_clears_cancels_and_saves() {
    let mut sheet = every_kind();
    sheet.set_focus("timeout");
    assert_eq!(press(&mut sheet, KeyCode::Enter), SheetEvent::None);
    assert_eq!(
        sheet.step,
        SheetActivity::Editing {
            row: "timeout".into(),
            field: TextField::new("45"),
            revealed: false
        }
    );
    let words: Vec<&str> = sheet
        .keymap()
        .bindings()
        .iter()
        .map(|binding| binding.action.words())
        .collect();
    assert_eq!(
        words,
        ["save the field", "cancel the edit", "clear the field"]
    );

    type_text(&mut sheet, "0 s");
    press(&mut sheet, KeyCode::Backspace);
    press(&mut sheet, KeyCode::Backspace);
    assert!(matches!(&sheet.step, SheetActivity::Editing { field, .. } if field == "450"));
    assert_eq!(
        press(&mut sheet, KeyCode::Up),
        SheetEvent::None,
        "no moving"
    );
    assert_eq!(focus(&sheet), "timeout");

    // esc cancels: no event, the stored value is untouched.
    assert_eq!(press(&mut sheet, KeyCode::Esc), SheetEvent::None);
    assert_eq!(sheet.step, SheetActivity::List);
    assert_eq!(focus(&sheet), "timeout");

    press(&mut sheet, KeyCode::Enter);
    ctrl(&mut sheet, 'u');
    assert!(matches!(&sheet.step, SheetActivity::Editing { field, .. } if field.is_empty()));
    sheet.paste("30\nsec");
    type_text(&mut sheet, "s");
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Save {
            row: "timeout".into(),
            value: "30secs".into()
        }
    );
    assert_eq!(sheet.step, SheetActivity::List);
    assert_eq!(focus(&sheet), "token", "enter moves to the next row");

    // An unset value starts empty; the filter is left alone meanwhile.
    press(&mut sheet, KeyCode::Enter);
    assert!(matches!(&sheet.step, SheetActivity::Editing { field, .. } if field.is_empty()));
    assert_eq!(sheet.filter(), Some(""));
}
