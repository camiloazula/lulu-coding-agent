//! The sheet's behaviour (§9.12, §6): focus, the filter, groups, tabs, the
//! field editor and the question, driven through its own keymap.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::*;
use crate::format::Unset;
use crate::keymap::test_keys::{press as key_event, universe};

fn press(sheet: &mut Sheet, code: KeyCode) -> SheetEvent {
    sheet.handle_key(KeyEvent::from(code))
}

fn ctrl(sheet: &mut Sheet, ch: char) -> SheetEvent {
    sheet.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL))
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

#[test]
fn a_sheet_opens_on_its_chosen_option_or_its_first_row() {
    assert_eq!(focus(&every_kind()), "stdio");
    let rows = vec![Row::choice("a", "A", false), Row::choice("b", "B", true)];
    assert_eq!(focus(&Sheet::new("T", Scope::Session, rows)), "b");
    let rows = vec![Row::locked("a", "A"), Row::toggle("b", "B", false)];
    assert_eq!(focus(&Sheet::new("T", Scope::Session, rows)), "b");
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
    assert_eq!(sheet.filter.as_deref(), Some("Tim"));
    type_text(&mut sheet, "eout ser");
    assert_eq!(
        sheet.filter.as_deref(),
        Some("Timeout ser"),
        "space is text"
    );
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
    assert_eq!(sheet.step, Step::List);
    assert_eq!(sheet.filter.as_deref(), Some("en"));
    let space = KeyEvent::from(KeyCode::Char(' '));
    assert_eq!(sheet.keymap().resolve(space), None, "space on a toggle");
    assert_eq!(sheet.handle_key(space), SheetEvent::None);
    assert_eq!(sheet.filter.as_deref(), Some("en "));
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
        assert_eq!(sheet.handle_key(event), SheetEvent::None, "{ch:?}");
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
        [Item::Row(&sheet.rows[7])]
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
    let mut sheet = every_kind().saving_default();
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
    assert_eq!(
        words(&sheet),
        [
            "↑↓ move",
            "enter use",
            "ctrl+s save as default",
            "esc close"
        ]
    );
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Choose("http".into())
    );
    assert_eq!(
        ctrl(&mut sheet, 's'),
        SheetEvent::SaveDefault("http".into())
    );

    on(&mut sheet, "enabled");
    assert_eq!(
        words(&sheet),
        ["↑↓ move", "enter turn on or off", "esc close"]
    );
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Toggle("enabled".into())
    );
    assert_eq!(ctrl(&mut sheet, 's'), SheetEvent::None, "choices only");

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

/// Without `saving_default`, `ctrl+s` is not offered.
#[test]
fn only_a_sheet_that_saves_defaults_offers_ctrl_s() {
    let mut sheet = every_kind();
    assert_eq!(sheet.keymap().binding(Action::SaveDefault), None);
    assert_eq!(ctrl(&mut sheet, 's'), SheetEvent::None);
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
        Step::Editing {
            row: "timeout".into(),
            field: Field::new("45"),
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
    assert!(matches!(&sheet.step, Step::Editing { field, .. } if field == "450"));
    assert_eq!(
        press(&mut sheet, KeyCode::Up),
        SheetEvent::None,
        "no moving"
    );
    assert_eq!(focus(&sheet), "timeout");

    // esc cancels: no event, the stored value is untouched.
    assert_eq!(press(&mut sheet, KeyCode::Esc), SheetEvent::None);
    assert_eq!(sheet.step, Step::List);
    assert_eq!(focus(&sheet), "timeout");

    press(&mut sheet, KeyCode::Enter);
    ctrl(&mut sheet, 'u');
    assert!(matches!(&sheet.step, Step::Editing { field, .. } if field.is_empty()));
    sheet.paste("30\nsec");
    type_text(&mut sheet, "s");
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Save {
            row: "timeout".into(),
            value: "30secs".into()
        }
    );
    assert_eq!(sheet.step, Step::List);
    assert_eq!(focus(&sheet), "token", "enter moves to the next row");

    // An unset value starts empty; the filter is left alone meanwhile.
    press(&mut sheet, KeyCode::Enter);
    assert!(matches!(&sheet.step, Step::Editing { field, .. } if field.is_empty()));
    assert_eq!(sheet.filter.as_deref(), Some(""));
}

/// The field editor types around a caret, as the input does (§6.1): `←` `→`
/// move it, `ctrl+a` / `ctrl+e` take it to the ends, a character goes in at
/// it, `backspace` and `delete` remove the characters on either side, a
/// paste lands at it, and `ctrl+u` puts it back at the start. The value can
/// be changed in the middle without typing it all again.
#[test]
fn the_field_editor_moves_its_caret_and_edits_around_it() {
    fn field(sheet: &Sheet) -> (String, usize) {
        match &sheet.step {
            Step::Editing { field, .. } => (field.text().to_string(), field.caret()),
            step => panic!("not editing: {step:?}"),
        }
    }
    let mut sheet = every_kind();
    sheet.set_focus("timeout");
    press(&mut sheet, KeyCode::Enter);
    assert_eq!(
        field(&sheet),
        ("45".into(), 2),
        "the caret starts at the end"
    );

    // `←` steps back, no further than the start; `→` no further than the end.
    press(&mut sheet, KeyCode::Left);
    assert_eq!(field(&sheet), ("45".into(), 1));
    type_text(&mut sheet, "9");
    assert_eq!(field(&sheet), ("495".into(), 2), "typed at the caret");
    press(&mut sheet, KeyCode::Left);
    press(&mut sheet, KeyCode::Left);
    press(&mut sheet, KeyCode::Left);
    assert_eq!(field(&sheet), ("495".into(), 0));
    press(&mut sheet, KeyCode::Backspace);
    assert_eq!(field(&sheet), ("495".into(), 0), "nothing before the caret");
    press(&mut sheet, KeyCode::Delete);
    assert_eq!(field(&sheet), ("95".into(), 0), "the char after it");
    press(&mut sheet, KeyCode::Right);
    press(&mut sheet, KeyCode::Right);
    press(&mut sheet, KeyCode::Right);
    assert_eq!(field(&sheet), ("95".into(), 2));
    press(&mut sheet, KeyCode::Delete);
    assert_eq!(field(&sheet), ("95".into(), 2), "nothing after the caret");
    press(&mut sheet, KeyCode::Backspace);
    assert_eq!(field(&sheet), ("9".into(), 1), "the char before it");

    // `ctrl+a` and `ctrl+e`: the ends. `ctrl+e` is not `edit the details`
    // while a field is edited.
    assert_eq!(ctrl(&mut sheet, 'a'), SheetEvent::None);
    assert_eq!(field(&sheet), ("9".into(), 0));
    type_text(&mut sheet, "1");
    assert_eq!(field(&sheet), ("19".into(), 1));
    assert_eq!(ctrl(&mut sheet, 'e'), SheetEvent::None);
    assert_eq!(field(&sheet), ("19".into(), 2));
    type_text(&mut sheet, "0");
    assert_eq!(field(&sheet), ("190".into(), 3));

    // A paste lands at the caret, its control characters dropped.
    press(&mut sheet, KeyCode::Left);
    sheet.paste("2\n5");
    assert_eq!(field(&sheet), ("19250".into(), 4));

    // `ctrl+u` empties the field and the caret goes back to the start.
    ctrl(&mut sheet, 'u');
    assert_eq!(field(&sheet), (String::new(), 0));
    type_text(&mut sheet, "7");
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Save {
            row: "timeout".into(),
            value: "7".into()
        }
    );

    // A multi-byte char is one caret step.
    sheet.set_focus("timeout");
    press(&mut sheet, KeyCode::Enter);
    ctrl(&mut sheet, 'u');
    type_text(&mut sheet, "café");
    press(&mut sheet, KeyCode::Left);
    type_text(&mut sheet, "x");
    assert_eq!(field(&sheet), ("cafxé".into(), 4));
    press(&mut sheet, KeyCode::Delete);
    assert_eq!(field(&sheet), ("cafx".into(), 4));
}

/// `←` `→` move the caret in a field and switch no section there; in the
/// list they switch the section as ever (§6.1).
#[test]
fn arrows_move_the_caret_in_a_field_and_switch_sections_in_the_list() {
    let mut sheet = every_kind().with_tabs(&["Model", "Providers"], 1);
    assert_eq!(press(&mut sheet, KeyCode::Left), SheetEvent::Tab(0));
    sheet.set_focus("timeout");
    press(&mut sheet, KeyCode::Enter);
    assert_eq!(press(&mut sheet, KeyCode::Left), SheetEvent::None);
    assert!(matches!(&sheet.step, Step::Editing { field, .. } if field.caret() == 1));
    assert_eq!(press(&mut sheet, KeyCode::Right), SheetEvent::None);
    assert!(matches!(&sheet.step, Step::Editing { field, .. } if field.caret() == 2));
    assert_eq!(sheet.tab, 0, "the section stayed");
}

/// A destructive action asks first: esc keeps, enter runs. While it asks,
/// `←→` switch no tab (§10: from any level but a field or a confirmation).
#[test]
fn a_destructive_action_asks_before_it_runs() {
    let mut sheet = every_kind().with_tabs(&["Model", "Logs"], 0);
    sheet.set_focus("delete");
    let keys = |sheet: &Sheet| {
        sheet
            .keymap()
            .bindings()
            .iter()
            .map(|binding| format!("{} {}", binding.label(), binding.action.words()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        keys(&sheet),
        ["↑↓ move", "←→ section", "enter delete", "esc close"]
    );
    assert_eq!(press(&mut sheet, KeyCode::Enter), SheetEvent::None);
    assert_eq!(keys(&sheet), ["enter delete", "esc keep"]);
    assert_eq!(press(&mut sheet, KeyCode::Char('y')), SheetEvent::None);
    assert_eq!(press(&mut sheet, KeyCode::Down), SheetEvent::None);
    assert_eq!(press(&mut sheet, KeyCode::Right), SheetEvent::None);
    assert_eq!(press(&mut sheet, KeyCode::Left), SheetEvent::None);
    assert_eq!(sheet.tab, 0, "no tab switched while it asks");
    assert_eq!(press(&mut sheet, KeyCode::Esc), SheetEvent::None, "kept");
    assert_eq!(sheet.step, Step::List);

    press(&mut sheet, KeyCode::Enter);
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Run("delete".into())
    );
    assert_eq!(sheet.step, Step::List);
}

#[test]
fn arrows_switch_tabs_and_stop_at_the_ends() {
    let mut sheet = every_kind().with_tabs(&["Model", "Effort", "Logs"], 1);
    assert_eq!(
        sheet.keymap().binding(Action::Section).map(Binding::label),
        Some("←→".to_string())
    );
    assert_eq!(press(&mut sheet, KeyCode::Right), SheetEvent::Tab(2));
    assert_eq!(press(&mut sheet, KeyCode::Right), SheetEvent::None);
    assert_eq!(press(&mut sheet, KeyCode::Left), SheetEvent::Tab(1));
    assert_eq!(press(&mut sheet, KeyCode::Left), SheetEvent::Tab(0));
    assert_eq!(press(&mut sheet, KeyCode::Left), SheetEvent::None);
    // Without tabs, the arrows do nothing.
    let mut sheet = every_kind();
    assert_eq!(sheet.keymap().binding(Action::Section), None);
    assert_eq!(press(&mut sheet, KeyCode::Left), SheetEvent::None);
}

/// `ctrl+e` edits the details of what the sheet lists (a provider) from any
/// row, or with no row at all; tabs over it still say `←→ section`.
#[test]
fn ctrl_e_edits_the_details_from_any_row() {
    let mut sheet = every_kind()
        .with_tabs(&["Model", "Permissions"], 0)
        .editing_provider();
    let keymap = sheet.keymap();
    assert_eq!(
        keymap.binding(Action::Section).map(Binding::label),
        Some("←→".to_string())
    );
    assert_eq!(
        keymap.binding(Action::EditProvider).map(Binding::label),
        Some("ctrl+e".to_string())
    );
    assert_eq!(press(&mut sheet, KeyCode::Right), SheetEvent::Tab(1));
    assert_eq!(ctrl(&mut sheet, 'e'), SheetEvent::Details);
    sheet.set_rows(Vec::new());
    assert_eq!(ctrl(&mut sheet, 'e'), SheetEvent::Details);
    assert_eq!(
        ctrl(&mut every_kind(), 'e'),
        SheetEvent::None,
        "offered only"
    );
}

/// A row that edits its details (a web search provider) offers `ctrl+e`
/// while it has the focus, and no other row does; a choice's aside is its
/// value's words after `in use`.
#[test]
fn ctrl_e_edits_a_rows_details_only_on_that_row() {
    let rows = vec![
        Row::choice("exa", "Exa", true)
            .aside("not set")
            .editing_details(),
        Row::choice("plain", "Plain", false),
    ];
    let mut sheet = Sheet::new("Providers", Scope::Saved, rows);
    assert_eq!(
        sheet
            .keymap()
            .binding(Action::EditProvider)
            .map(Binding::label),
        Some("ctrl+e".to_string())
    );
    assert_eq!(ctrl(&mut sheet, 'e'), SheetEvent::Details);
    assert_eq!(sheet.rows()[0].value_words(), "in use · not set");
    sheet.set_focus("plain");
    assert_eq!(sheet.keymap().binding(Action::EditProvider), None);
    assert_eq!(ctrl(&mut sheet, 'e'), SheetEvent::None);
    assert_eq!(sheet.rows()[1].value_words(), "");
}

#[test]
fn new_rows_keep_the_focus_on_its_row() {
    let mut sheet = every_kind();
    sheet.set_focus("tools");
    let mut rows = every_kind().rows;
    rows.remove(0);
    sheet.set_rows(rows.clone());
    assert_eq!(focus(&sheet), "tools");
    rows.retain(|row| row.id != "tools");
    sheet.set_rows(rows);
    assert_eq!(focus(&sheet), "http", "gone: the first row shown");
}

#[test]
fn a_paste_goes_to_the_field_or_the_filter() {
    let mut sheet = every_kind();
    sheet.paste("Tool\ts\n");
    assert_eq!(sheet.filter.as_deref(), Some("Tools"));
    assert_eq!(focus(&sheet), "tools");
    let mut sheet = every_kind().without_filter();
    sheet.paste("x");
    assert_eq!(sheet.filter, None);
}

/// A paste on a focused secret row is dropped: it never lands in the
/// filter, where it would show in clear and reach `Debug`.
#[test]
fn a_paste_on_a_secret_row_is_dropped() {
    let mut sheet = Sheet::new(
        "T",
        Scope::Saved,
        vec![
            Row::value("key", "Key", None, Unset::Secret).secret(),
            Row::value("name", "Name", None, Unset::NotSet),
        ],
    );
    assert_eq!(focus(&sheet), "key");
    sheet.paste("hunter2");
    assert_eq!(sheet.filter.as_deref(), Some(""));
    assert_eq!(sheet.step, Step::List);
    assert!(!format!("{sheet:?}").contains("hunter2"));
    // Off the secret row, a paste filters as ever.
    press(&mut sheet, KeyCode::Down);
    sheet.paste("Na");
    assert_eq!(sheet.filter.as_deref(), Some("Na"));
}

/// The sheet asks for its rows in §9.12's rhythm: its borders; the title
/// and a blank row; the tabs and a blank row; the filter, its rule and a
/// blank row; a list of at most twelve rows (group headings and the blank
/// rows between groups count); a blank row and the detail line, when it
/// has one; a blank row and the hint row.
#[test]
fn a_sheet_asks_for_its_rows() {
    // Two groups and two actions: 11 items and 3 blank rows, 12 shown.
    assert_eq!(every_kind().height(), 2 + 2 + 3 + 12 + 2 + 2);
    assert_eq!(
        every_kind()
            .with_tabs(&["A", "B"], 0)
            .without_filter()
            .height(),
        2 + 2 + 2 + 12 + 2 + 2
    );
    let rows = || -> Vec<Row> {
        vec![
            Row::toggle("a", "A", true).in_group("One"),
            Row::toggle("b", "B", true).in_group("Two"),
        ]
    };
    // Group, row, blank row, group, row.
    assert_eq!(
        Sheet::new("T", Scope::Session, rows()).height(),
        2 + 2 + 3 + 5 + 2
    );
    // Nothing for the detail line to say: no blank row and detail line.
    let many = (0..40)
        .map(|at| Row::choice(&at.to_string(), &at.to_string(), false))
        .collect();
    assert_eq!(
        Sheet::new("T", Scope::Session, many).height(),
        2 + 2 + 3 + 12 + 2
    );
    assert_eq!(
        Sheet::new("T", Scope::Session, Vec::new())
            .with_note("A note")
            .height(),
        2 + 2 + 3 + 1 + 2 + 2
    );
    // The palette: no title, no filter.
    assert_eq!(
        Sheet::new("T", Scope::Session, rows())
            .untitled()
            .without_filter()
            .height(),
        2 + 5 + 2
    );
}

/// On a screen, a sheet takes at most 60% of its rows (§9.12); on a short
/// one, where 60% cannot hold its parts and five rows of its list, it asks
/// for all of its rows (the live area gives it what it has). A sheet that
/// fits its share, and a sheet on no known screen, ask for all of theirs.
#[test]
fn a_sheet_takes_its_share_of_the_screen_or_all_of_a_short_one() {
    let many = (0..40)
        .map(|at| Row::choice(&at.to_string(), &at.to_string(), false))
        .collect();
    let sheet = Sheet::new("T", Scope::Session, many).with_note("A note");
    let whole = 2 + 2 + 3 + 12 + 2 + 2;
    assert_eq!(sheet.height(), whole);
    assert_eq!(sheet.height_on(None), whole);
    assert_eq!(sheet.height_on(Some(50)), whole, "60% is 30 rows");
    assert_eq!(sheet.height_on(Some(24)), 14, "60% of 24");
    assert_eq!(sheet.height_on(Some(20)), 12, "holds five list rows");
    assert_eq!(sheet.height_on(Some(19)), whole, "short: 60% is 11");
    assert_eq!(sheet.height_on(Some(16)), whole, "short");
    let few = every_kind().without_filter();
    assert_eq!(few.height_on(Some(40)), few.height(), "fits its share");
    assert_eq!(few.height_on(Some(16)), few.height(), "short");

    // Before the rest of the live area gives way it keeps what it needs to
    // be used, or, on a short screen, all it asks for.
    let least = sheet.least_height();
    assert_eq!(sheet.least_height_on(None), least);
    assert_eq!(sheet.least_height_on(Some(24)), least, "capped");
    assert_eq!(sheet.least_height_on(Some(50)), least, "fits its share");
    assert_eq!(sheet.least_height_on(Some(19)), whole, "short");
    assert_eq!(sheet.least_height_on(Some(16)), whole, "short");
    assert_eq!(few.least_height_on(Some(40)), few.least_height(), "fits");
}

/// However short the screen, a sheet keeps its borders, its filter (the
/// cursor's row), a row of its list and its keys, and its question while
/// it asks.
#[test]
fn a_sheet_keeps_what_it_needs_to_be_used() {
    let mut sheet = every_kind();
    assert_eq!(sheet.least_height(), 2 + 1 + 1 + 1);
    assert_eq!(every_kind().without_filter().least_height(), 2 + 1 + 1);
    sheet.set_focus("delete");
    press(&mut sheet, KeyCode::Enter);
    assert!(matches!(sheet.step, Step::Confirming { .. }));
    assert_eq!(sheet.least_height(), 2 + 1 + 1 + 1 + 1);
}

/// In every step and at every focus, each key the keymap shows does
/// something, and a key it neither binds nor types does nothing.
#[test]
fn every_key_a_sheet_shows_acts_and_no_other_key_does() {
    let snapshot = |sheet: &Sheet| format!("{sheet:?}");
    let mut setups: Vec<(String, Sheet)> = Vec::new();
    for id in [
        "stdio", "http", "enabled", "timeout", "token", "tools", "reload", "delete",
    ] {
        let mut sheet = every_kind().saving_default().with_tabs(&["A", "B"], 0);
        sheet.set_focus(id);
        setups.push((id.to_string(), sheet));
    }
    let mut editing = every_kind();
    editing.set_focus("timeout");
    press(&mut editing, KeyCode::Enter);
    setups.push(("editing".into(), editing));
    let mut asking = every_kind();
    asking.set_focus("delete");
    press(&mut asking, KeyCode::Enter);
    setups.push(("asking".into(), asking));
    // `ctrl+d`, `load`, a sub-screen's `esc back` and a read-only sheet.
    for id in ["stdio", "timeout", "tools", "reload", "delete"] {
        let mut sheet = every_kind().deleting().loading().going_back();
        sheet.set_focus(id);
        setups.push((format!("{id}, deleting"), sheet));
        let mut sheet = every_kind().read_only();
        sheet.set_focus(id);
        setups.push((format!("{id}, read-only"), sheet));
    }
    let mut deleting = every_kind().deleting();
    deleting.set_focus("timeout");
    ctrl(&mut deleting, 'd');
    setups.push(("asking to delete".into(), deleting));

    let events = universe();
    for (name, sheet) in &setups {
        let rebuild = || {
            let mut copy = Sheet::new(&sheet.title, sheet.scope.clone(), sheet.rows.clone());
            copy.tabs.clone_from(&sheet.tabs);
            copy.tab = sheet.tab;
            copy.filter.clone_from(&sheet.filter);
            copy.focus.clone_from(&sheet.focus);
            copy.saves_default = sheet.saves_default;
            copy.read_only = sheet.read_only;
            copy.deletes = sheet.deletes;
            copy.runs = sheet.runs;
            copy.back = sheet.back;
            copy.step = sheet.step.clone();
            copy
        };
        let keymap = sheet.keymap();
        for binding in keymap.bindings() {
            let acted = binding.keys.iter().any(|key| {
                let mut copy = rebuild();
                let before = snapshot(&copy);
                copy.handle_key(key_event(*key)) != SheetEvent::None || snapshot(&copy) != before
            });
            assert!(acted, "{name}: `{}` does nothing", binding.label());
        }
        for event in &events {
            if keymap.resolve(*event).is_some() || keymap.is_typing(*event) {
                continue;
            }
            let mut copy = rebuild();
            let before = snapshot(&copy);
            assert_eq!(
                copy.handle_key(*event),
                SheetEvent::None,
                "{name}: {event:?}"
            );
            assert_eq!(snapshot(&copy), before, "{name}: {event:?}");
        }
    }
}

/// `ctrl+d` asks before it deletes (§6.1): the first press only asks, `esc`
/// keeps the row, and `enter` answers with [`SheetEvent::Delete`]. It is
/// offered on every row but a destructive action, which `enter` asks for.
#[test]
fn ctrl_d_asks_before_it_deletes() {
    let mut sheet = every_kind().deleting();
    sheet.set_focus("timeout");
    assert_eq!(
        sheet.keymap().binding(Action::Delete).map(Binding::label),
        Some("ctrl+d".to_string())
    );
    assert_eq!(ctrl(&mut sheet, 'd'), SheetEvent::None, "it only asks");
    assert_eq!(
        sheet.step,
        Step::Confirming {
            row: "timeout".into(),
            delete: true
        }
    );
    assert_eq!(press(&mut sheet, KeyCode::Esc), SheetEvent::None, "kept");
    assert_eq!(sheet.step, Step::List);
    ctrl(&mut sheet, 'd');
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Delete("timeout".into())
    );

    // A destructive action still runs after its question, never deletes.
    sheet.set_focus("delete");
    let keys: Vec<String> = sheet
        .keymap()
        .bindings()
        .iter()
        .map(|binding| binding.label())
        .collect();
    assert!(!keys.contains(&"ctrl+d".to_string()), "{keys:?}");
    press(&mut sheet, KeyCode::Enter);
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Run("delete".into())
    );

    // Without `deleting`, `ctrl+d` does nothing.
    let mut sheet = every_kind();
    sheet.set_focus("timeout");
    assert_eq!(ctrl(&mut sheet, 'd'), SheetEvent::None);
    assert_eq!(sheet.step, Step::List);
}

/// A sub-screen's `esc` goes back one level (§6.2), not out.
#[test]
fn a_sub_screen_goes_back_on_esc() {
    let mut sheet = every_kind().going_back();
    assert_eq!(sheet.keymap().binding(Action::Close), None);
    assert_eq!(
        sheet.keymap().binding(Action::Back).map(Binding::label),
        Some("esc".to_string())
    );
    assert_eq!(press(&mut sheet, KeyCode::Esc), SheetEvent::Back);
    // Editing a field there, `esc` still cancels the edit first.
    sheet.set_focus("timeout");
    press(&mut sheet, KeyCode::Enter);
    assert_eq!(press(&mut sheet, KeyCode::Esc), SheetEvent::None);
    assert_eq!(sheet.step, Step::List);
}

/// In a read-only sheet a value is a fact: `enter` does nothing on it,
/// while choices, toggles, links and actions keep their keys.
#[test]
fn a_read_only_sheet_never_edits_a_value() {
    let mut sheet = every_kind().read_only();
    sheet.set_focus("timeout");
    assert_eq!(sheet.keymap().binding(Action::Edit), None);
    assert_eq!(press(&mut sheet, KeyCode::Enter), SheetEvent::None);
    assert_eq!(sheet.step, Step::List);
    sheet.set_focus("reload");
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Run("reload".into())
    );
}

/// `loading` names what `enter` does on an action: `load`, still a run.
#[test]
fn a_loading_sheet_says_load() {
    let mut sheet = every_kind().loading();
    sheet.set_focus("reload");
    assert_eq!(
        sheet.keymap().binding(Action::Load).map(Binding::label),
        Some("enter".to_string())
    );
    assert_eq!(sheet.keymap().binding(Action::Run), None);
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Run("reload".into())
    );
}

/// A secret's field starts empty and is never in the sheet's `Debug`.
#[test]
fn a_secret_field_is_redacted_from_debug() {
    let mut sheet = Sheet::new(
        "T",
        Scope::Saved,
        vec![
            Row::value("key", "Key", None, Unset::Secret).secret(),
            Row::value("name", "Name", Some("plain"), Unset::NotSet),
        ],
    );
    press(&mut sheet, KeyCode::Enter);
    assert!(matches!(&sheet.step, Step::Editing { field, .. } if field.is_empty()));
    type_text(&mut sheet, "hunter2");
    let debug = format!("{sheet:?}");
    assert!(!debug.contains("hunter2"), "{debug}");
    assert!(debug.contains("<redacted>"), "{debug}");
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Save {
            row: "key".into(),
            value: "hunter2".into()
        }
    );
    // A plain field is shown as it is.
    press(&mut sheet, KeyCode::Enter);
    assert!(format!("{sheet:?}").contains("plain"));
}

/// The palette's rows (§9.13): `tab` completes a completing row, `enter`
/// loads a loading one, and each offers only its own key.
#[test]
fn a_completing_row_answers_tab_and_a_loading_row_says_load() {
    let mut sheet = Sheet::new(
        "T",
        Scope::ReadOnly,
        vec![
            Row::action("/model", "/model", false).completing(),
            Row::action("session:a", "A session", false).loading(),
        ],
    );
    let actions = |sheet: &Sheet| -> Vec<Action> {
        sheet
            .keymap()
            .bindings()
            .iter()
            .map(|binding| binding.action)
            .collect()
    };
    assert_eq!(
        actions(&sheet),
        [Action::Move, Action::Run, Action::Complete, Action::Close]
    );
    assert_eq!(
        press(&mut sheet, KeyCode::Tab),
        SheetEvent::Complete("/model".into())
    );
    press(&mut sheet, KeyCode::Down);
    assert_eq!(actions(&sheet), [Action::Move, Action::Load, Action::Close]);
    assert_eq!(press(&mut sheet, KeyCode::Tab), SheetEvent::None);
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Run("session:a".into())
    );
}

/// Untitled, a sheet asks for two rows less; filtered by its owner, it
/// shows every row it is given whatever the filter says, and hands the
/// owner the filter's text.
#[test]
fn an_untitled_sheet_its_owner_filters_shows_what_it_is_given() {
    assert_eq!(every_kind().untitled().height(), every_kind().height() - 2);
    let mut sheet = every_kind().untitled().filtered_by_owner();
    type_text(&mut sheet, "zzz");
    assert_eq!(sheet.filter_text(), "zzz");
    assert_eq!(labels(&sheet).len(), sheet.rows().len());
    assert_eq!(
        Sheet::new("T", Scope::Saved, Vec::new())
            .without_filter()
            .filter_text(),
        ""
    );
}

/// A row's value as the palette lists a setting with it.
#[test]
fn a_rows_value_reads_as_words() {
    let sheet = every_kind();
    let words: Vec<String> = sheet.rows().iter().map(Row::value_words).collect();
    assert_eq!(
        words,
        ["in use", "", "on", "locked", "45", "not set", "12", "", ""]
    );
    assert_eq!(Row::toggle("t", "T", false).value_words(), "off");
    assert_eq!(Row::tagged("d", "src/", "folder").value_words(), "folder");
    assert_eq!(Scope::Folder("~/work".into()).words("~/.lulu"), "in ~/work");
}

/// A list of `count` rows, no groups, as a page is cut from it.
fn plain_rows(count: usize) -> Vec<Row> {
    (1..=count)
        .map(|at| Row::choice(&at.to_string(), &format!("Option {at}"), at == 1))
        .collect()
}

/// A scrolled page says what it hides (§9.12): `… N above` takes its first
/// row and `… N more` its last, each counting rows, so a twelve-row page
/// holds eleven rows at either end of the list and ten in the middle (the
/// roadmap's "eleven rows": the page less the one cue an end needs). The
/// focused row stays on it; a list that fits has no cues.
#[test]
fn a_scrolled_page_gives_a_row_to_each_cue_it_needs() {
    use super::render::ListPage;
    let rows = plain_rows(31);
    let items = Sheet::items(&rows, true);
    let page = |at: usize| ListPage::of(&items, 12, at);
    // Row 20 in the middle: 14 hidden above, rows 15–24, 7 hidden below.
    assert_eq!(
        page(19),
        ListPage {
            first: 14,
            count: 10,
            above: 14,
            below: 7
        }
    );
    // Row 1 at the top: no `above` cue, eleven rows, then the rest.
    assert_eq!(
        page(0),
        ListPage {
            first: 0,
            count: 11,
            above: 0,
            below: 20
        }
    );
    // Row 31 at the end: the rest, eleven rows, no `more` cue.
    assert_eq!(
        page(30),
        ListPage {
            first: 20,
            count: 11,
            above: 20,
            below: 0
        }
    );
    // Wherever the focus is, it is on the page and every row is accounted
    // for once.
    for at in 0..31 {
        let page = page(at);
        assert!(
            (page.first..page.first + page.count).contains(&at),
            "{at}: {page:?}"
        );
        assert_eq!(page.above + page.count + page.below, 31, "{at}: {page:?}");
        assert_eq!(
            page.count + usize::from(page.above > 0) + usize::from(page.below > 0),
            12,
            "{at}: {page:?}"
        );
    }
    // A list that fits has no cues.
    let few = plain_rows(12);
    let items = Sheet::items(&few, true);
    assert_eq!(
        ListPage::of(&items, 12, 11),
        ListPage {
            first: 0,
            count: 12,
            above: 0,
            below: 0
        }
    );
}

/// The cues count rows, not headings or blank rows, and a page never
/// starts on a blank row.
#[test]
fn the_cues_count_rows_not_headings_or_blank_rows() {
    use super::render::ListPage;
    let rows: Vec<Row> = (1..=24)
        .map(|at| {
            Row::choice(&at.to_string(), &format!("Option {at}"), at == 1)
                .in_group(["One", "Two", "Three"][(at - 1) / 8])
        })
        .collect();
    let items = Sheet::items(&rows, true);
    assert_eq!(items.len(), 24 + 3 + 2);
    // Row 13 is item 15 (two headings and a blank row before it).
    let page = ListPage::of(&items, 12, 15);
    assert_eq!(page.above, 8, "{page:?}");
    assert_eq!(page.below, 8, "{page:?}");
    assert_eq!(items[page.first], Item::Group("Two"), "{page:?}");
    assert!((page.first..page.first + page.count).contains(&15));
    assert_eq!(page.count, 10, "{page:?}");
}

/// Short of rows, the cues go before the rows: a page keeps three rows at
/// least, so a three-row page (all a short terminal leaves the list) shows
/// three rows and no cue, a four-row page in the middle of the list four,
/// and a five-row page three between its two cues.
#[test]
fn a_short_page_drops_its_cues_before_its_rows() {
    use super::render::ListPage;
    let rows = plain_rows(31);
    let items = Sheet::items(&rows, true);
    let page = |rows: usize, at: usize| ListPage::of(&items, rows, at);
    for rows in [3, 4] {
        let page = page(rows, 19);
        assert_eq!((page.above, page.below), (0, 0), "{rows}: {page:?}");
        assert_eq!(page.count, rows, "{rows}: {page:?}");
        assert!((page.first..page.first + page.count).contains(&19));
    }
    let page = page(5, 19);
    assert_eq!(
        page,
        ListPage {
            first: 18,
            count: 3,
            above: 18,
            below: 10
        }
    );
    // At the top a four-row page needs one cue, which leaves three rows.
    let page = ListPage::of(&items, 4, 0);
    assert_eq!(
        page,
        ListPage {
            first: 0,
            count: 3,
            above: 0,
            below: 28
        }
    );
    // No rows at all, no page.
    assert_eq!(ListPage::of(&items, 0, 19).count, 0);
}

/// A page that would scroll past nothing but its group's heading starts at
/// the top instead: no `… 0 above`, the heading stays.
#[test]
fn a_page_scrolled_past_only_a_heading_starts_at_the_top() {
    use super::render::ListPage;
    let rows: Vec<Row> = plain_rows(30)
        .into_iter()
        .map(|row| row.in_group("Group"))
        .collect();
    let items = Sheet::items(&rows, true);
    let page = ListPage::of(&items, 12, 6);
    assert_eq!(page.first, 0, "{page:?}");
    assert_eq!(page.above, 0, "{page:?}");
}

/// A list squeezed to one row (a very short terminal) shows the focused row
/// and no cue: below three rows the cues go first (§7, §9.12).
#[test]
fn a_one_row_page_shows_the_focused_row_alone() {
    use super::render::ListPage;
    let rows = plain_rows(31);
    let items = Sheet::items(&rows, true);
    assert_eq!(
        ListPage::of(&items, 1, 19),
        ListPage {
            first: 19,
            count: 1,
            above: 0,
            below: 0
        }
    );
}

fn hint_words(sheet: &Sheet) -> Vec<&'static str> {
    sheet
        .keymap()
        .bindings()
        .iter()
        .map(|binding| binding.action.words())
        .collect()
}

fn secret_sheet() -> Sheet {
    Sheet::new(
        "T",
        Scope::Saved,
        vec![
            Row::value("key", "Key", None, Unset::Secret).secret(),
            Row::value("name", "Name", Some("plain"), Unset::NotSet),
        ],
    )
}

fn revealed(sheet: &Sheet) -> bool {
    matches!(&sheet.step, Step::Editing { revealed: true, .. })
}

/// `ctrl+r` shows what was typed in a secret field and masks it again on the
/// next press; the hint says what the key will do.
#[test]
fn ctrl_r_shows_a_secret_field_and_hides_it_again() {
    let mut sheet = secret_sheet();
    press(&mut sheet, KeyCode::Enter);
    assert!(!revealed(&sheet), "an edit starts masked");
    assert_eq!(
        hint_words(&sheet),
        [
            "save the field",
            "cancel the edit",
            "clear the field",
            "show"
        ]
    );
    type_text(&mut sheet, "sk-1");
    assert_eq!(ctrl(&mut sheet, 'r'), SheetEvent::None);
    assert!(revealed(&sheet));
    assert_eq!(hint_words(&sheet).last(), Some(&"hide"));
    // Typing goes on while shown, and the text is the same text.
    type_text(&mut sheet, "2");
    assert!(matches!(&sheet.step, Step::Editing { field, .. } if field == "sk-12"));
    ctrl(&mut sheet, 'r');
    assert!(!revealed(&sheet));
    assert_eq!(hint_words(&sheet).last(), Some(&"show"));
}

/// The reveal never outlives its edit: a save, a cancel and a new edit of the
/// same field all start masked. The sheet's `Debug` still redacts the text
/// while it is shown.
#[test]
fn a_reveal_ends_with_its_edit() {
    let mut sheet = secret_sheet();
    press(&mut sheet, KeyCode::Enter);
    type_text(&mut sheet, "hunter2");
    ctrl(&mut sheet, 'r');
    let debug = format!("{sheet:?}");
    assert!(!debug.contains("hunter2"), "{debug}");

    // Cancelled while shown.
    press(&mut sheet, KeyCode::Esc);
    assert_eq!(sheet.step, Step::List);
    sheet.set_focus("key");
    press(&mut sheet, KeyCode::Enter);
    assert!(!revealed(&sheet), "after a cancel");
    assert!(matches!(&sheet.step, Step::Editing { field, .. } if field.is_empty()));

    // Saved while shown.
    type_text(&mut sheet, "hunter2");
    ctrl(&mut sheet, 'r');
    assert!(matches!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Save { .. }
    ));
    sheet.set_focus("key");
    press(&mut sheet, KeyCode::Enter);
    assert!(!revealed(&sheet), "after a save");
    // A stored secret is never read back into the field: nothing to show.
    assert!(matches!(&sheet.step, Step::Editing { field, .. } if field.is_empty()));
    ctrl(&mut sheet, 'r');
    assert!(matches!(&sheet.step, Step::Editing { field, .. } if field.is_empty()));
}

/// Only a secret field has the toggle: another field neither shows the key
/// on its hint row nor answers to it, and out of a field it does nothing.
#[test]
fn only_a_secret_field_has_the_reveal_key() {
    let mut sheet = secret_sheet();
    sheet.set_focus("name");
    press(&mut sheet, KeyCode::Enter);
    assert_eq!(
        hint_words(&sheet),
        ["save the field", "cancel the edit", "clear the field"]
    );
    ctrl(&mut sheet, 'r');
    assert!(!revealed(&sheet));
    assert!(matches!(&sheet.step, Step::Editing { field, .. } if field == "plain"));
    press(&mut sheet, KeyCode::Esc);
    ctrl(&mut sheet, 'r');
    assert_eq!(sheet.step, Step::List);
    assert!(!hint_words(&sheet).contains(&"show"));
}

/// A secret row that holds a value (a caller's slip) still starts its edit
/// empty: a stored secret is never put into the field, so never shown.
#[test]
fn a_secret_edit_starts_empty_whatever_the_row_holds() {
    let mut sheet = Sheet::new(
        "T",
        Scope::Saved,
        vec![Row::value("key", "Key", Some("stored-secret"), Unset::Secret).secret()],
    );
    press(&mut sheet, KeyCode::Enter);
    assert!(matches!(&sheet.step, Step::Editing { field, .. } if field.is_empty()));
    ctrl(&mut sheet, 'r');
    assert!(matches!(&sheet.step, Step::Editing { field, .. } if field.is_empty()));
}

/// The filter is edited around its caret like every field (§6.1): `←` `→`
/// move it, typing inserts at it, `delete` and `backspace` remove around
/// it, a paste lands at it, and the list follows the text. In a sheet with
/// sections, `←` `→` switch the section only from the ends of the text.
#[test]
fn the_filter_edits_around_its_caret_and_switches_sections_from_its_ends() {
    let mut sheet = every_kind();
    type_text(&mut sheet, "Tmeout");
    assert!(labels(&sheet).is_empty());
    for _ in 0..5 {
        assert_eq!(press(&mut sheet, KeyCode::Left), SheetEvent::None);
    }
    type_text(&mut sheet, "i");
    assert_eq!(sheet.filter.as_deref(), Some("Timeout"));
    assert_eq!(labels(&sheet), ["Timeout"], "the list follows the text");
    assert_eq!(focus(&sheet), "timeout");
    press(&mut sheet, KeyCode::Delete);
    assert_eq!(sheet.filter.as_deref(), Some("Tieout"));
    assert!(labels(&sheet).is_empty());
    press(&mut sheet, KeyCode::Backspace);
    ctrl(&mut sheet, 'e');
    sheet.paste("\tmer");
    assert_eq!(sheet.filter.as_deref(), Some("Teoutmer"));
    ctrl(&mut sheet, 'a');
    press(&mut sheet, KeyCode::Right);
    sheet.paste("im");
    assert_eq!(sheet.filter.as_deref(), Some("Timeoutmer"));

    // With sections: inside the text the arrows move the caret; from its
    // ends they switch the section, so an empty filter switches at once.
    let mut sheet = every_kind().with_tabs(&["Model", "Providers", "Logs"], 1);
    assert_eq!(press(&mut sheet, KeyCode::Right), SheetEvent::Tab(2));
    assert_eq!(press(&mut sheet, KeyCode::Left), SheetEvent::Tab(1));
    type_text(&mut sheet, "en");
    assert_eq!(
        press(&mut sheet, KeyCode::Right),
        SheetEvent::Tab(2),
        "at the end"
    );
    assert_eq!(
        press(&mut sheet, KeyCode::Left),
        SheetEvent::None,
        "into the text"
    );
    assert_eq!(press(&mut sheet, KeyCode::Left), SheetEvent::None);
    assert_eq!(
        press(&mut sheet, KeyCode::Left),
        SheetEvent::Tab(1),
        "at the start"
    );
    assert_eq!(sheet.tab, 1);
    type_text(&mut sheet, "op");
    assert_eq!(sheet.filter.as_deref(), Some("open"));
    assert_eq!(
        press(&mut sheet, KeyCode::Right),
        SheetEvent::None,
        "into the text"
    );
    assert_eq!(press(&mut sheet, KeyCode::Right), SheetEvent::None);
    assert_eq!(
        press(&mut sheet, KeyCode::Right),
        SheetEvent::Tab(2),
        "at the end"
    );
}
