//! The composer's methods, one script: each step's call on the input as the
//! steps before left it, and the text and caret it leaves. The methods
//! other tests here and the keymap tests reach through `press_key` are in it
//! too, so the script reads as the composer's whole contract.

use super::*;

/// The input's text and caret (in characters).
fn input(app: &App) -> (String, usize) {
    (app.composer.input_buf.clone(), app.composer.cursor_pos)
}

/// What one call of the script did.
type Call = fn(&mut App);

#[test]
fn each_composer_method_leaves_a_stated_text_and_caret() {
    let script: [(&str, Call, &str, usize); 16] = [
        ("insert_char", |app| app.insert_char('a'), "a", 1),
        (
            "insert_str",
            |app| app.insert_str("b\r\nc\rd"),
            "ab\nc\nd",
            6,
        ),
        ("move_left", |app| app.move_left(), "ab\nc\nd", 5),
        (
            "insert_char mid",
            |app| app.insert_char('é'),
            "ab\nc\néd",
            6,
        ),
        ("move_right", |app| app.move_right(), "ab\nc\néd", 7),
        ("move_right at end", |app| app.move_right(), "ab\nc\néd", 7),
        ("delete_before", |app| app.delete_before(), "ab\nc\né", 6),
        (
            "move_left twice",
            |app| {
                app.move_left();
                app.move_left();
            },
            "ab\nc\né",
            4,
        ),
        ("delete_after", |app| app.delete_after(), "ab\ncé", 4),
        ("close_lists", |app| app.close_lists(), "ab\ncé", 4),
        ("take_input", |app| drop(app.take_input()), "", 0),
        ("history_up", |app| app.history_up(), "ab\ncé", 5),
        ("history_down", |app| app.history_down(), "", 0),
        ("insert_str again", |app| app.insert_str("x y"), "x y", 3),
        ("clear_input", |app| app.clear_input(), "", 0),
        ("delete_before on empty", |app| app.delete_before(), "", 0),
    ];
    let mut app = test_app();
    for (name, call, text, caret) in script {
        call(&mut app);
        assert_eq!(input(&app), (text.to_string(), caret), "after {name}");
    }
}

#[test]
fn the_lists_stay_closed_until_the_text_changes() {
    let mut app = test_app();
    app.insert_str("/mo");
    assert!(!app.lists_closed());
    app.close_lists();
    assert!(app.lists_closed());
    assert_eq!(input(&app), ("/mo".to_string(), 3), "the text stays");
    app.insert_char('d');
    assert!(!app.lists_closed());
}

#[test]
fn seeded_history_is_walked_newest_first_and_back_to_an_empty_input() {
    let mut app = test_app();
    app.seed_input_history(vec!["first".to_string(), "second".to_string()]);
    app.history_up();
    assert_eq!(input(&app), ("second".to_string(), 6));
    app.history_up();
    assert_eq!(input(&app), ("first".to_string(), 5));
    app.history_down();
    assert_eq!(input(&app), ("second".to_string(), 6));
    app.history_down();
    assert_eq!(input(&app), (String::new(), 0));
}

#[test]
fn a_long_paste_is_a_chip_the_caret_steps_over_and_a_delete_takes_whole() {
    let mut app = test_app();
    let long = "line\n".repeat(40);
    app.paste_into_input(&long);
    let (text, caret) = input(&app);
    let chars: Vec<char> = text.chars().collect();
    assert_eq!(caret, chars.len());
    let ranges = app.paste_chip_ranges(&chars);
    assert_eq!(ranges, vec![0..chars.len()], "{text:?}");
    assert_eq!(app.chip_at_caret(true), Some(0..chars.len()));
    assert_eq!(app.chip_at_caret(false), None);
    assert_eq!(app.expand_pastes(&text), long);
    app.delete_before();
    assert_eq!(input(&app), (String::new(), 0), "the chip goes whole");
}

#[test]
fn a_paste_or_a_clear_disarms_the_double_presses() {
    let mut app = test_app();
    app.composer.esc_armed_at = Some(std::time::Instant::now());
    app.turn.ctrl_c_armed_at = Some(std::time::Instant::now());
    app.insert_str("x");
    assert!(app.composer.esc_armed_at.is_none());
    assert!(app.turn.ctrl_c_armed_at.is_none());
    app.composer.esc_armed_at = Some(std::time::Instant::now());
    app.clear_input();
    assert!(app.composer.esc_armed_at.is_none());
}
