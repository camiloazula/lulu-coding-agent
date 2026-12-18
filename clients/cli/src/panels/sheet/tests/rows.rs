//! Sheet tests of a row's words, a scrolled page's cues, a revealed secret and the filter's caret.

use super::*;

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
/// holds eleven rows at either end of the list (the page less the one cue an
/// end needs) and ten in the middle. The
/// focused row stays on it; a list that fits has no cues.
#[test]
fn a_scrolled_page_gives_a_row_to_each_cue_it_needs() {
    use super::list_page::ListPage;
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
    use super::list_page::ListPage;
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
    use super::list_page::ListPage;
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
    use super::list_page::ListPage;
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
    use super::list_page::ListPage;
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
    matches!(&sheet.step, SheetActivity::Editing { revealed: true, .. })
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
    assert!(matches!(&sheet.step, SheetActivity::Editing { field, .. } if field == "sk-12"));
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
    assert_eq!(sheet.step, SheetActivity::List);
    sheet.set_focus("key");
    press(&mut sheet, KeyCode::Enter);
    assert!(!revealed(&sheet), "after a cancel");
    assert!(matches!(&sheet.step, SheetActivity::Editing { field, .. } if field.is_empty()));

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
    assert!(matches!(&sheet.step, SheetActivity::Editing { field, .. } if field.is_empty()));
    ctrl(&mut sheet, 'r');
    assert!(matches!(&sheet.step, SheetActivity::Editing { field, .. } if field.is_empty()));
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
    assert!(matches!(&sheet.step, SheetActivity::Editing { field, .. } if field == "plain"));
    press(&mut sheet, KeyCode::Esc);
    ctrl(&mut sheet, 'r');
    assert_eq!(sheet.step, SheetActivity::List);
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
    assert!(matches!(&sheet.step, SheetActivity::Editing { field, .. } if field.is_empty()));
    ctrl(&mut sheet, 'r');
    assert!(matches!(&sheet.step, SheetActivity::Editing { field, .. } if field.is_empty()));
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
    assert_eq!(sheet.filter(), Some("Timeout"));
    assert_eq!(labels(&sheet), ["Timeout"], "the list follows the text");
    assert_eq!(focus(&sheet), "timeout");
    press(&mut sheet, KeyCode::Delete);
    assert_eq!(sheet.filter(), Some("Tieout"));
    assert!(labels(&sheet).is_empty());
    press(&mut sheet, KeyCode::Backspace);
    ctrl(&mut sheet, 'e');
    sheet.paste("\tmer");
    assert_eq!(sheet.filter(), Some("Teoutmer"));
    ctrl(&mut sheet, 'a');
    press(&mut sheet, KeyCode::Right);
    sheet.paste("im");
    assert_eq!(sheet.filter(), Some("Timeoutmer"));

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
    assert_eq!(sheet.heading.tab, 1);
    type_text(&mut sheet, "op");
    assert_eq!(sheet.filter(), Some("open"));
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
