//! The tray's popovers as data: focus, the arrows, filtering, letters, enter, a refresh.

use super::*;

fn sheet() -> PopoverSheet {
    PopoverSheet::new(
        "Model",
        ChoiceScope::Saved,
        Filtering::Words,
        vec![
            PopoverRow::choice("a", "qwen3-coder", false).in_group("OLLAMA"),
            PopoverRow::choice("b", "nemotron", true)
                .describe("mlx_lm · 32k window")
                .in_group("OPENAI"),
            PopoverRow::locked("c", "thinking").describe("no switch"),
            PopoverRow::link("d", "Provider")
                .describe("No API key used")
                .in_group("GROQ"),
            PopoverRow::choice("e", "gpt-oss", false).in_group("OPENAI"),
        ],
    )
}

/// The same rows on a sheet with no filter.
fn plain() -> PopoverSheet {
    PopoverSheet::new(
        "Mode",
        ChoiceScope::Saved,
        Filtering::Off,
        sheet().rows().to_vec(),
    )
}

#[test]
fn the_focus_starts_on_the_row_in_use() {
    assert_eq!(sheet().focused().unwrap().id, "b");
    let none = PopoverSheet::new(
        "X",
        ChoiceScope::Saved,
        Filtering::Off,
        vec![PopoverRow::choice("a", "a", false)],
    );
    assert_eq!(none.focused().unwrap().id, "a", "else the first row");
}

#[test]
fn the_arrows_skip_a_locked_row_and_stop_at_the_ends() {
    let mut sheet = sheet();
    sheet.move_focus(1);
    assert_eq!(sheet.focused().unwrap().id, "d", "locked c is skipped");
    sheet.move_focus(1);
    sheet.move_focus(1);
    assert_eq!(sheet.focused().unwrap().id, "e", "stops at the last");
    sheet.move_focus(-10);
    assert_eq!(sheet.focused().unwrap().id, "a", "stops at the first");
}

#[test]
fn letters_filter_by_label_description_or_group_in_any_case() {
    let mut sheet = sheet();
    for ch in "OPENAI".chars() {
        sheet.type_char(ch);
    }
    let ids: Vec<_> = sheet.visible().iter().map(|row| row.id.clone()).collect();
    assert_eq!(ids, ["b", "e"], "the group matches");
    assert_eq!(sheet.focused().unwrap().id, "b");
    sheet.backspace();
    sheet.type_char('x');
    assert!(sheet.visible().is_empty(), "OPENA + x matches nothing");
    assert!(sheet.focused().is_none());
    assert_eq!(sheet.enter(), Answer::None);
    let mut spaced = self::sheet();
    spaced.type_char('3');
    spaced.type_char(' ');
    spaced.type_char('c');
    assert!(spaced.visible().is_empty(), "a space is filter text");
    spaced.type_char('\u{7}');
    assert_eq!(spaced.filter(), "3 c", "a control char is not text");
}

#[test]
fn a_space_at_the_end_of_the_filter_keeps_the_rows() {
    let mut sheet = sheet();
    for ch in "gpt ".chars() {
        sheet.type_char(ch);
    }
    let ids: Vec<_> = sheet.visible().iter().map(|row| row.id.clone()).collect();
    assert_eq!(ids, ["e"], "the filter is matched trimmed");
    assert_eq!(sheet.filter(), "gpt ", "and shown as typed");
}

#[test]
fn a_sheet_without_a_filter_never_filters() {
    let mut sheet = plain();
    assert!(
        !sheet.filterable(),
        "a sheet is not filterable unless built so"
    );
    assert!(self::sheet().filterable());
    for ch in "gpt".chars() {
        sheet.type_char(ch);
    }
    assert_eq!(sheet.filter(), "", "letters never reach the filter");
    assert_eq!(sheet.visible().len(), 5, "and the list is whole");
    sheet.backspace();
    assert_eq!(sheet.filter(), "");
    assert_eq!(sheet.visible().len(), 5);
}

#[test]
fn a_letter_jumps_to_the_next_row_it_starts_wrapping_and_skipping_locked() {
    let mut sheet = plain();
    assert_eq!(sheet.focused().unwrap().id, "b", "starts on the one in use");
    sheet.type_char('G');
    assert_eq!(sheet.focused().unwrap().id, "e", "gpt-oss, in any case");
    sheet.type_char('q');
    assert_eq!(sheet.focused().unwrap().id, "a", "wraps past the end");
    sheet.type_char('t');
    assert_eq!(
        sheet.focused().unwrap().id,
        "a",
        "thinking is locked and skipped; nothing else starts with t"
    );
    sheet.type_char('z');
    assert_eq!(sheet.focused().unwrap().id, "a", "no row: the focus stays");
    sheet.type_char('p');
    assert_eq!(sheet.focused().unwrap().id, "d");
    sheet.type_char('p');
    assert_eq!(
        sheet.focused().unwrap().id,
        "d",
        "alone, it stays on itself"
    );
    sheet.type_char(' ');
    sheet.type_char('\u{7}');
    assert_eq!(
        sheet.focused().unwrap().id,
        "d",
        "space and controls do not jump"
    );
    assert_eq!(sheet.enter(), Answer::Follow("d".into()));
}

#[test]
fn a_letter_on_a_sheet_with_nothing_to_choose_moves_nothing() {
    let mut locked = PopoverSheet::new(
        "Effort",
        ChoiceScope::Saved,
        Filtering::Off,
        vec![
            PopoverRow::locked("a", "thinking").describe("no switch"),
            PopoverRow::locked("b", "effort").describe("no levels"),
        ],
    );
    let before = locked.focused().map(|row| row.id.clone());
    for ch in "teq".chars() {
        locked.type_char(ch);
    }
    assert_eq!(locked.focused().map(|row| row.id.clone()), before);
    assert_eq!(locked.visible().len(), 2, "and the list is whole");
    assert_eq!(locked.enter(), Answer::None);

    let mut empty = PopoverSheet::new("Status", ChoiceScope::ReadOnly, Filtering::Off, Vec::new());
    empty.type_char('s');
    empty.backspace();
    assert!(empty.focused().is_none());
    assert_eq!(empty.enter(), Answer::None);
}

#[test]
fn repeating_a_letter_walks_the_rows_that_share_it() {
    let mut sheet = PopoverSheet::new(
        "Profile",
        ChoiceScope::Saved,
        Filtering::Off,
        vec![
            PopoverRow::choice("a", "auto", true),
            PopoverRow::choice("b", "claude", false),
            PopoverRow::choice("c", "agents", false),
        ],
    );
    sheet.type_char('a');
    assert_eq!(sheet.focused().unwrap().id, "c");
    sheet.type_char('a');
    assert_eq!(sheet.focused().unwrap().id, "a");
    sheet.move_focus(1);
    assert_eq!(sheet.focused().unwrap().id, "b", "the arrows still move");
}

#[test]
fn enter_chooses_a_choice_and_follows_a_link() {
    let mut sheet = sheet();
    assert_eq!(sheet.enter(), Answer::Choose { id: "b".into() });
    sheet.move_focus(1);
    assert_eq!(sheet.enter(), Answer::Follow("d".into()));
}

#[test]
fn a_refresh_of_the_rows_keeps_the_focus_and_the_filter() {
    let mut sheet = sheet();
    sheet.type_char('p');
    sheet.move_focus(1);
    let rows = sheet.rows().to_vec();
    sheet.set_rows(rows);
    assert_eq!(sheet.filter(), "p");
    assert_eq!(sheet.focused().unwrap().id, "d");
}

#[test]
fn the_detail_line_is_the_focused_rows() {
    let mut sheet = PopoverSheet::new(
        "Mode",
        ChoiceScope::Saved,
        Filtering::Off,
        vec![
            PopoverRow::choice("a", "a", true).detail("about a"),
            PopoverRow::choice("b", "b", false),
        ],
    );
    assert_eq!(sheet.detail(), Some("about a"));
    sheet.move_focus(1);
    assert_eq!(sheet.detail(), None);
    let sheet = sheet.with_note("about all of them");
    assert_eq!(
        sheet.detail(),
        Some("about all of them"),
        "a row with no detail leaves the note"
    );
}

#[test]
fn a_fact_is_read_and_a_toggle_is_flipped_with_enter() {
    let mut sheet = PopoverSheet::new(
        "Status",
        ChoiceScope::ReadOnly,
        Filtering::Off,
        vec![
            PopoverRow::fact("a", "Git", "main"),
            PopoverRow::toggle("b", "skill", false),
        ],
    );
    assert_eq!(sheet.focused().unwrap().id, "a", "a fact has the cursor");
    assert_eq!(sheet.enter(), Answer::None, "nothing to do on it");
    sheet.move_focus(1);
    assert_eq!(sheet.enter(), Answer::Choose { id: "b".into() });
}

#[test]
fn the_scope_says_where_a_choice_applies() {
    assert_eq!(ChoiceScope::Saved.words(), "saved in your config");
}

/// A quiet sheet shows no focus and `enter` does nothing until a key
/// picks a row: `↓` the first, `↑` the last; the pointer's row too.
#[test]
fn a_quiet_sheet_shows_no_focus_until_one_is_picked() {
    let rows = || {
        vec![
            PopoverRow::choice("a", "Add files", false),
            PopoverRow::choice("b", "Add folder", false),
            PopoverRow::choice("c", "Plugins", false),
        ]
    };
    let quiet = || PopoverSheet::new("Add", ChoiceScope::Saved, Filtering::Off, rows()).quiet();
    let mut sheet = quiet();
    assert!(sheet.shown_focus().is_none());
    assert_eq!(sheet.enter(), Answer::None);
    sheet.move_focus(1);
    assert_eq!(sheet.shown_focus().map(|row| row.id.as_str()), Some("a"));
    let mut sheet = quiet();
    sheet.move_focus(-1);
    assert_eq!(sheet.shown_focus().map(|row| row.id.as_str()), Some("c"));
    let mut sheet = quiet();
    sheet.focus_on("b");
    assert_eq!(sheet.enter(), Answer::Choose { id: "b".into() });
    // A sheet that is not quiet shows its first row at once, as before.
    let loud = PopoverSheet::new("Add", ChoiceScope::Saved, Filtering::Off, rows());
    assert_eq!(loud.shown_focus().map(|row| row.id.as_str()), Some("a"));
}
