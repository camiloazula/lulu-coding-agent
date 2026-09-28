//! Key presses for tests that walk the keymap.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::Key;

/// The event a terminal sends for `key`.
pub(crate) fn press(key: Key) -> KeyEvent {
    KeyEvent::new(key.code, key.modifiers)
}

/// A broad set of key presses: every special key and printable character,
/// bare and with each modifier.
pub(crate) fn universe() -> Vec<KeyEvent> {
    let codes = [
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Left,
        KeyCode::Right,
        KeyCode::Home,
        KeyCode::End,
        KeyCode::PageUp,
        KeyCode::PageDown,
        KeyCode::Enter,
        KeyCode::Esc,
        KeyCode::Tab,
        KeyCode::BackTab,
        KeyCode::Backspace,
        KeyCode::Delete,
        KeyCode::Insert,
        KeyCode::F(1),
    ];
    let modifiers = [
        KeyModifiers::NONE,
        KeyModifiers::SHIFT,
        KeyModifiers::CONTROL,
        KeyModifiers::ALT,
        KeyModifiers::SUPER,
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    ];
    let mut events = Vec::new();
    for modifier in modifiers {
        for code in codes {
            events.push(KeyEvent::new(code, modifier));
        }
        for ch in ' '..='~' {
            events.push(KeyEvent::new(KeyCode::Char(ch), modifier));
        }
    }
    events
}
