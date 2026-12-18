//! Sheet tests of its height, the keys it shows, and read-only, loading and secret rows.

use super::*;
use crate::panels::sheet::list_page::scroll_offset;

/// On a screen, a sheet takes at most 60% of its rows (§9.12); on a short
/// one, where 60% cannot hold its parts and five rows of its list, it asks
/// for all of its rows (the live area gives it what it has). A sheet that
/// fits its share, and a sheet on no known screen, ask for all of theirs.
#[test]
fn a_sheet_takes_its_share_of_the_screen_or_all_of_a_short_one() {
    let many = (0..40)
        .map(|at| Row::choice(&at.to_string(), &at.to_string(), false))
        .collect();
    let sheet = Sheet::new("T", Scope::Saved, many).with_note("A note");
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
    assert!(matches!(sheet.step, SheetActivity::Confirming { .. }));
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
        let mut sheet = every_kind().with_tabs(&["A", "B"], 0);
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
            let mut copy = Sheet::new(
                &sheet.heading.title,
                sheet.heading.scope.clone(),
                sheet.rows().to_vec(),
            );
            copy.heading.tabs.clone_from(&sheet.heading.tabs);
            copy.heading.tab = sheet.heading.tab;
            copy.list = sheet.list.clone();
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
                copy.apply_key(key_event(*key)) != SheetEvent::None || snapshot(&copy) != before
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
                copy.apply_key(*event),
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
        SheetActivity::Confirming {
            row: "timeout".into(),
            delete: true
        }
    );
    assert_eq!(press(&mut sheet, KeyCode::Esc), SheetEvent::None, "kept");
    assert_eq!(sheet.step, SheetActivity::List);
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
    assert_eq!(sheet.step, SheetActivity::List);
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
    assert_eq!(sheet.step, SheetActivity::List);
}

/// In a read-only sheet a value is a fact: `enter` does nothing on it,
/// while choices, toggles, links and actions keep their keys.
#[test]
fn a_read_only_sheet_never_edits_a_value() {
    let mut sheet = every_kind().read_only();
    sheet.set_focus("timeout");
    assert_eq!(sheet.keymap().binding(Action::Edit), None);
    assert_eq!(press(&mut sheet, KeyCode::Enter), SheetEvent::None);
    assert_eq!(sheet.step, SheetActivity::List);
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
    assert!(matches!(&sheet.step, SheetActivity::Editing { field, .. } if field.is_empty()));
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

#[test]
fn scroll_offset_keeps_selection_in_view() {
    // Everything fits → no scroll.
    assert_eq!(scroll_offset(5, 8, 4), 0);
    // Degenerate page → no scroll, no panic.
    assert_eq!(scroll_offset(10, 0, 3), 0);

    // 16 items, 8-row window.
    assert_eq!(scroll_offset(16, 8, 0), 0, "top stays at offset 0");
    assert_eq!(scroll_offset(16, 8, 3), 0, "still within the top half");
    assert_eq!(scroll_offset(16, 8, 8), 4, "centered (selected - page/2)");

    // The bug the palette had: the last item must stay on-screen. The
    // offset clamps to total - page, keeping the selected row inside the
    // visible window [offset, offset + page).
    let off = scroll_offset(16, 8, 15);
    assert_eq!(off, 8);
    assert!(15 >= off && 15 < off + 8);
}
