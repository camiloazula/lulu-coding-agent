//! Pins of the keys a view's own reader answers, before any of it is acted
//! on: the popover's. Each key plain and with ⌘, ⇧, ⌃ and ⌥ held, and keys
//! the reader does not know.

use agent::sheet::Filtering;
use gpui::{KeyDownEvent, Keystroke};

use crate::popover_rows::{Answer, ChoiceScope, PopoverRow, PopoverSheet};
use crate::views::composer::popover::answer_of;

/// Every modifier a pin holds a key with, and none.
const HELD: [&str; 5] = ["", "cmd-", "shift-", "ctrl-", "alt-"];

/// A popover of three rows with a filter, the second in use.
fn sheet() -> PopoverSheet {
    PopoverSheet::new(
        "Model",
        ChoiceScope::Saved,
        Filtering::Words,
        vec![
            PopoverRow::choice("a", "alpha", false),
            PopoverRow::choice("b", "beta", true),
            PopoverRow::choice("c", "gamma", false),
        ],
    )
}

/// What `stroke` answered on a fresh [`sheet`], and the row in focus and
/// the filter after it.
fn answered(stroke: &str) -> (Answer, Option<String>, String) {
    answered_typing(stroke, None)
}

/// [`answered`], the key typing `text` as the platform reports it.
fn answered_typing(stroke: &str, text: Option<&str>) -> (Answer, Option<String>, String) {
    let mut sheet = sheet();
    let mut keystroke = Keystroke::parse(stroke).unwrap();
    keystroke.key_char = text.map(str::to_string);
    let event = KeyDownEvent {
        keystroke,
        is_held: false,
        prefer_character_input: false,
    };
    let answer = answer_of(&mut sheet, &event);
    let focused = sheet.focused().map(|row| row.id.clone());
    (answer, focused, sheet.filter().to_string())
}

/// The popover's keys, whatever is held: `esc` closes, the arrows move,
/// `⏎` chooses and `⌫` edits the filter, with ⌘, ⌃ or ⌥ held too. The
/// popover has the keyboard while it is open, so a key held with it is still
/// the popover's: `⌥⌫` edits the filter as `⌫` does, and no key goes past it
/// to the composer.
#[test]
fn the_popovers_keys_are_its_whatever_is_held() {
    let focus = |id: &str| Some(id.to_string());
    for held in HELD {
        let key = |key: &str| answered(&format!("{held}{key}"));
        assert_eq!(
            key("escape"),
            (Answer::Close, focus("b"), String::new()),
            "{held}"
        );
        assert_eq!(key("up").1, focus("a"), "{held}up");
        assert_eq!(key("down").1, focus("c"), "{held}down");
        let chosen = Answer::Choose {
            id: "b".to_string(),
        };
        assert_eq!(key("enter").0, chosen, "{held}enter");
        // `⌫` on an empty filter puts the focus on the first row.
        assert_eq!(key("backspace"), (Answer::None, focus("a"), String::new()));
    }
}

/// A letter types into the filter, plain or with ⇧ or ⌥ held; with ⌘ or ⌃
/// it is no letter. A key that types nothing does nothing.
#[test]
fn a_letter_filters_unless_cmd_or_ctrl_is_held() {
    let filter = |stroke: &str, text: &str| answered_typing(stroke, Some(text)).2;
    assert_eq!(filter("g", "g"), "g");
    assert_eq!(filter("shift-g", "G"), "G");
    assert_eq!(filter("alt-g", "©"), "©");
    assert_eq!(filter("cmd-g", "g"), "");
    assert_eq!(filter("ctrl-g", "g"), "");
    for stroke in ["f2", "tab", "left", "home"] {
        assert_eq!(
            answered(stroke),
            (Answer::None, Some("b".to_string()), String::new())
        );
    }
}

/// What `stroke` asks of a question's card, as words.
fn asked_of_question(stroke: &str) -> String {
    format!(
        "{:?}",
        crate::keymap::question_key(&Keystroke::parse(stroke).unwrap())
    )
}

/// The question card's reader: the arrows move, `⏎` answers with the
/// choice in focus, and any other key is handed on by its name, whatever is
/// held (the card turns a held `⌘`, `⌃` or `⌥` away before it reads).
#[test]
fn the_question_card_reads_the_arrows_enter_and_any_key_by_its_name() {
    for held in HELD {
        let key = |key: &str| asked_of_question(&format!("{held}{key}"));
        assert_eq!(key("up"), "Move { down: false }", "{held}up");
        assert_eq!(key("down"), "Move { down: true }", "{held}down");
        assert_eq!(key("enter"), "Enter", "{held}enter");
        for letter in 'a'..='z' {
            assert_eq!(
                key(&letter.to_string()),
                format!("Named({:?})", letter.to_string()),
                "{held}{letter}"
            );
        }
        for other in ["tab", "escape", "f2", "space", "1", ";"] {
            assert_eq!(key(other), format!("Named({other:?})"), "{held}{other}");
        }
    }
}
