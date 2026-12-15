use super::*;

fn state(field: &TextField) -> (&str, usize) {
    (field.text(), field.caret())
}

/// The caret starts after the text; the edits move it and change the text
/// around it, in chars, and nothing happens past either end.
#[test]
fn edits_work_around_the_caret_in_chars_and_stop_at_the_ends() {
    let mut field = TextField::new("cé");
    assert_eq!(state(&field), ("cé", 2));
    assert!(field.at_end() && !field.at_start());

    field.apply(FieldEdit::Left);
    field.apply(FieldEdit::Insert('x'));
    assert_eq!(state(&field), ("cxé", 2));
    field.apply(FieldEdit::Delete);
    assert_eq!(state(&field), ("cx", 2));
    field.apply(FieldEdit::Delete);
    assert_eq!(state(&field), ("cx", 2), "nothing after the end");
    field.apply(FieldEdit::Right);
    assert_eq!(field.caret(), 2, "no further than the end");
    field.apply(FieldEdit::Backspace);
    assert_eq!(state(&field), ("c", 1));
    field.apply(FieldEdit::Start);
    assert!(field.at_start());
    field.apply(FieldEdit::Backspace);
    assert_eq!(state(&field), ("c", 0), "nothing before the start");
    field.apply(FieldEdit::Left);
    assert_eq!(field.caret(), 0, "no further than the start");
    field.apply(FieldEdit::Insert('a'));
    field.apply(FieldEdit::End);
    field.apply(FieldEdit::Insert('t'));
    assert_eq!(state(&field), ("act", 3));

    field.clear();
    assert_eq!(field, TextField::default());
    assert!(field.is_empty(), "a field reads as its text");
    assert_eq!(field, "");
}

/// A paste lands at the caret, its control characters dropped.
#[test]
fn a_paste_lands_at_the_caret_without_control_characters() {
    let mut field = TextField::new("sk-DEF");
    field.apply(FieldEdit::Left);
    field.apply(FieldEdit::Left);
    field.apply(FieldEdit::Left);
    field.paste("abc123\tX\n");
    assert_eq!(state(&field), ("sk-abc123XDEF", 10));
    let mut field = TextField::default();
    field.paste("café\r\n");
    assert_eq!(state(&field), ("café", 4));
    assert_eq!(field.into_text(), "café");
}

/// The window keeps the caret on screen: the head whole while it fits, the
/// tail clipped at its end; a head too wide loses its start and puts the
/// caret at the right edge.
#[test]
fn the_window_follows_the_caret() {
    let text = "abcdefghij";
    assert_eq!(window(text, 10, 20), ("abcdefghij".into(), 10));
    assert_eq!(window(text, 3, 20), ("abcdefghij".into(), 3));
    // The caret at the end of a long text: the tail of it, the caret after.
    assert_eq!(window(text, 10, 6), ("…fghij".into(), 6));
    // At the start: the head of it, clipped at the end.
    assert_eq!(window(text, 0, 6), ("abcde…".into(), 0));
    // In the middle, the head fits: it stays whole, the tail is clipped.
    assert_eq!(window(text, 4, 6), ("abcde…".into(), 4));
    // The head alone overflows: its tail, the caret at the edge.
    assert_eq!(window(text, 8, 6), ("…defgh".into(), 6));
    // Wide characters count their cells.
    assert_eq!(window("日本語", 3, 4), ("…語".into(), 3));
    assert_eq!(window("日本語", 0, 4), ("日…".into(), 0));
    assert_eq!(window("", 0, 6), (String::new(), 0));
    // The field's own.
    let mut field = TextField::new(text);
    assert_eq!(field.window(6), ("…fghij".into(), 6));
    field.apply(FieldEdit::Start);
    assert_eq!(field.window(6), ("abcde…".into(), 0));
}
