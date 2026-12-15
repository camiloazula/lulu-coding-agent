//! A one-line text field with a caret (tui.md §6.1): what a sheet's filter,
//! a sheet's field being edited and the detail view's search hold, edited the
//! same way everywhere. The caret counts chars, so a multi-byte character is
//! one step and one deletion; a frontend decides which key is which
//! [`FieldEdit`], and how the field looks.

use std::ops::Deref;

use crate::present::text::{display_width, truncate_start_to_width, truncate_to_width};

/// One edit of a field: what the typing keys do (§6.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldEdit {
    /// A character typed at the caret.
    Insert(char),
    /// `backspace`: the character before the caret.
    Backspace,
    /// `delete`: the character at the caret.
    Delete,
    /// `←`.
    Left,
    /// `→`.
    Right,
    /// `ctrl+a`: the start of the text.
    Start,
    /// `ctrl+e`: the end of the text.
    End,
}

/// The text and the caret, in chars from the text's start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextField {
    text: String,
    caret: usize,
}

impl TextField {
    /// A field holding `text`, its caret after it.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            caret: text.chars().count(),
            text,
        }
    }

    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The text, the field given up.
    #[must_use]
    pub fn into_text(self) -> String {
        self.text
    }

    /// The caret, in chars from the start.
    #[must_use]
    pub const fn caret(&self) -> usize {
        self.caret
    }

    /// Whether the caret is at the start of the text.
    #[must_use]
    pub const fn at_start(&self) -> bool {
        self.caret == 0
    }

    /// Whether the caret is at the end of the text.
    #[must_use]
    pub fn at_end(&self) -> bool {
        self.caret >= self.text.chars().count()
    }

    /// Apply `edit`. Nothing happens past either end.
    pub fn apply(&mut self, edit: FieldEdit) {
        match edit {
            FieldEdit::Insert(ch) => {
                let byte = self.byte_at(self.caret);
                self.text.insert(byte, ch);
                self.caret += 1;
            }
            FieldEdit::Backspace => {
                if self.caret > 0 {
                    let byte = self.byte_at(self.caret - 1);
                    self.text.remove(byte);
                    self.caret -= 1;
                }
            }
            FieldEdit::Delete => {
                if !self.at_end() {
                    let byte = self.byte_at(self.caret);
                    self.text.remove(byte);
                }
            }
            FieldEdit::Left => self.caret = self.caret.saturating_sub(1),
            FieldEdit::Right => self.caret = (self.caret + 1).min(self.text.chars().count()),
            FieldEdit::Start => self.caret = 0,
            FieldEdit::End => self.caret = self.text.chars().count(),
        }
    }

    /// Paste `pasted` at the caret and move the caret past it. Control
    /// characters are dropped: a clipboard comes with its trailing newline
    /// and its tabs, and a one-line field keeps one line, so a copied
    /// newline never acts as `enter`.
    pub fn paste(&mut self, pasted: &str) {
        let clean: String = pasted.chars().filter(|ch| !ch.is_control()).collect();
        let byte = self.byte_at(self.caret);
        self.text.insert_str(byte, &clean);
        self.caret += clean.chars().count();
    }

    /// `ctrl+u`: no text, the caret at the start.
    pub fn clear(&mut self) {
        self.text.clear();
        self.caret = 0;
    }

    /// What a field `room` cells wide shows, and the caret's column in it,
    /// so the caret is always on screen: [`window`] of this text and caret.
    #[must_use]
    pub fn window(&self, room: usize) -> (String, usize) {
        window(&self.text, self.caret, room)
    }

    fn byte_at(&self, caret: usize) -> usize {
        self.text
            .char_indices()
            .nth(caret)
            .map_or(self.text.len(), |(byte, _)| byte)
    }
}

impl Deref for TextField {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

impl PartialEq<str> for TextField {
    fn eq(&self, other: &str) -> bool {
        self.text == other
    }
}

impl PartialEq<&str> for TextField {
    fn eq(&self, other: &&str) -> bool {
        self.text == *other
    }
}

/// What a one-line field `room` cells wide shows of `text` with its caret at
/// `caret` (in chars), and the caret's column in what is shown. The caret is
/// always on screen: the text before it is kept whole while it fits and the
/// text after it fills what is left (clipped at its end with `…`); a head
/// wider than the room loses its start to `…` and the caret sits at the
/// right edge, which is where a long value being typed at its end puts it.
/// A masked secret is drawn through this too: its mask is one char per
/// char, so the caret counts the same.
#[must_use]
pub fn window(text: &str, caret: usize, room: usize) -> (String, usize) {
    let head_end = text
        .char_indices()
        .nth(caret)
        .map_or(text.len(), |(byte, _)| byte);
    let (head, tail) = text.split_at(head_end);
    let head_width = display_width(head);
    if head_width <= room {
        let mut shown = head.to_string();
        shown.push_str(&truncate_to_width(tail, room - head_width));
        (shown, head_width)
    } else {
        let shown = truncate_start_to_width(head, room);
        let column = display_width(&shown);
        (shown, column)
    }
}

#[cfg(test)]
mod tests;
