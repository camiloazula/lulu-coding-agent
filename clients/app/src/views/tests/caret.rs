//! The composer's caret, put at a byte of its text: where a character
//! begins, never inside one.

use gpui::TestAppContext;

use super::{session_of, Time};

/// A caret asked for inside a character goes back to where it begins; past
/// the end it is at the end. Each entry is the line and the column the editor
/// reports for the bytes 0 to 13 of `aé€\n😀b`. The column is set in UTF-16
/// units (`😀` is two) and the editor reports the end of `😀b` as column 2,
/// so a caret asked for after `😀` is reported at the end of the line:
/// today's behaviour; phase 9c-b.
#[gpui::test]
fn a_caret_inside_a_character_goes_back_to_where_it_begins(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    let mut carets = Vec::new();
    for caret in 0..=13 {
        session.update(cx, |session_view, window, cx| {
            session_view.set_text_caret_at("aé€\n😀b", caret, window, cx);
        });
        carets.push(session.read(cx, |session_view, cx| {
            let position = session_view.composer.editor.read(cx).cursor_position();
            (position.line, position.character)
        }));
    }
    assert_eq!(
        carets,
        [
            (0, 0),
            (0, 1),
            (0, 1),
            (0, 2),
            (0, 2),
            (0, 2),
            (0, 3),
            (1, 0),
            (1, 0),
            (1, 0),
            (1, 0),
            (1, 2),
            (1, 2),
            (1, 2),
        ]
    );
}
