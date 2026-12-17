//! What a view asks of a keystroke, read here so that no view matches a key
//! by its name: a key by name, for a place that asks for one or two, and
//! the text a key typed.

use gpui_kit::Keystroke;

/// A key by name, for a place that asks for one or two keys: the keys the
/// views ask for this way, no more. A key held with modifiers is the same
/// key: the place says whether it takes it so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyName {
    Enter,
    Escape,
    Tab,
    Space,
    Left,
    Right,
}

impl KeyName {
    /// The key `keystroke` names, if it is one of these.
    pub(crate) fn of(keystroke: &Keystroke) -> Option<Self> {
        match keystroke.key.as_str() {
            "enter" => Some(Self::Enter),
            "escape" => Some(Self::Escape),
            "tab" => Some(Self::Tab),
            "space" => Some(Self::Space),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }

    /// Whether `keystroke` is this key.
    pub(crate) fn is(self, keystroke: &Keystroke) -> bool {
        Self::of(keystroke) == Some(self)
    }
}

/// The text the key typed, as the platform reports it (`?` for `⇧/`).
pub(crate) fn typed_text(keystroke: &Keystroke) -> Option<&str> {
    keystroke.key_char.as_deref()
}
