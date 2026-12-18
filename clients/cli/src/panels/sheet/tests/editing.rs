//! Sheet tests of editing: the caret, tabs, ctrl+e, a paste, a destructive action, new rows.

use super::*;

/// The field editor types around a caret, as the input does (§6.1): `←` `→`
/// move it, `ctrl+a` / `ctrl+e` take it to the ends, a character goes in at
/// it, `backspace` and `delete` remove the characters on either side, a
/// paste lands at it, and `ctrl+u` puts it back at the start. The value can
/// be changed in the middle without typing it all again.
#[test]
fn the_field_editor_moves_its_caret_and_edits_around_it() {
    fn field(sheet: &Sheet) -> (String, usize) {
        match &sheet.step {
            SheetActivity::Editing { field, .. } => (field.text().to_string(), field.caret()),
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
    assert!(matches!(&sheet.step, SheetActivity::Editing { field, .. } if field.caret() == 1));
    assert_eq!(press(&mut sheet, KeyCode::Right), SheetEvent::None);
    assert!(matches!(&sheet.step, SheetActivity::Editing { field, .. } if field.caret() == 2));
    assert_eq!(sheet.heading.tab, 0, "the section stayed");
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
    assert_eq!(sheet.heading.tab, 0, "no tab switched while it asks");
    assert_eq!(press(&mut sheet, KeyCode::Esc), SheetEvent::None, "kept");
    assert_eq!(sheet.step, SheetActivity::List);

    press(&mut sheet, KeyCode::Enter);
    assert_eq!(
        press(&mut sheet, KeyCode::Enter),
        SheetEvent::Run("delete".into())
    );
    assert_eq!(sheet.step, SheetActivity::List);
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
    let mut rows = every_kind().rows().to_vec();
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
    assert_eq!(sheet.filter(), Some("Tools"));
    assert_eq!(focus(&sheet), "tools");
    let mut sheet = every_kind().without_filter();
    sheet.paste("x");
    assert_eq!(sheet.filter(), None);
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
    assert_eq!(sheet.filter(), Some(""));
    assert_eq!(sheet.step, SheetActivity::List);
    assert!(!format!("{sheet:?}").contains("hunter2"));
    // Off the secret row, a paste filters as ever.
    press(&mut sheet, KeyCode::Down);
    sheet.paste("Na");
    assert_eq!(sheet.filter(), Some("Na"));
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
        Sheet::new("T", Scope::Saved, rows()).height(),
        2 + 2 + 3 + 5 + 2
    );
    // Nothing for the detail line to say: no blank row and detail line.
    let many = (0..40)
        .map(|at| Row::choice(&at.to_string(), &at.to_string(), false))
        .collect();
    assert_eq!(
        Sheet::new("T", Scope::Saved, many).height(),
        2 + 2 + 3 + 12 + 2
    );
    assert_eq!(
        Sheet::new("T", Scope::Saved, Vec::new())
            .with_note("A note")
            .height(),
        2 + 2 + 3 + 1 + 2 + 2
    );
    // The palette: no title, no filter.
    assert_eq!(
        Sheet::new("T", Scope::Saved, rows())
            .untitled()
            .without_filter()
            .height(),
        2 + 5 + 2
    );
}
