//! What a sheet is doing, the keys it offers in each step, and what a key
//! does to it.

use crossterm::event::{KeyCode, KeyEvent};

use super::{Row, RowKind, Sheet, SheetEvent};
use crate::keymap::{Action, Binding, Key, Keymap, Typing};
use agent::field::{FieldEdit, TextField};

/// What the sheet is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SheetActivity {
    List,
    /// The one field editor: the row being edited and its text, edited
    /// around a caret like every field (§6.1); an edit starts with the
    /// caret after the text.
    Editing {
        row: String,
        field: TextField,
        /// A secret's text shown in clear, until the edit ends. Never carried
        /// to another edit: each one starts masked.
        revealed: bool,
    },
    /// The question before a destructive action runs, or before `ctrl+d`
    /// deletes the row (`delete`).
    Confirming {
        row: String,
        delete: bool,
    },
}

/// Every key a sheet can show, each bound once: the keymap of any sheet
/// in any step is drawn from these, and the keys sheet lists them.
const MOVE: Binding = Binding::new(&[Key::UP, Key::DOWN], Action::Move);
const SECTION: Binding = Binding::new(&[Key::LEFT, Key::RIGHT], Action::Section);
const DETAILS: Binding = Binding::new(const { &[Key::ctrl('e')] }, Action::EditProvider);
const CHOOSE: Binding = Binding::new(&[Key::ENTER], Action::Choose);
const TOGGLE: Binding = Binding::new(&[Key::ENTER], Action::Toggle);
const EDIT: Binding = Binding::new(&[Key::ENTER], Action::Edit);
const OPEN: Binding = Binding::new(&[Key::ENTER], Action::Open);
pub(super) const RUN: Binding = Binding::new(&[Key::ENTER], Action::Run);
pub(super) const LOAD: Binding = Binding::new(&[Key::ENTER], Action::Load);
const ASK: Binding = Binding::new(&[Key::ENTER], Action::Delete);
const DELETE: Binding = Binding::new(const { &[Key::ctrl('d')] }, Action::Delete);
pub(super) const CLOSE: Binding = Binding::new(&[Key::ESC], Action::Close);
const BACK: Binding = Binding::new(&[Key::ESC], Action::Back);
const SAVE_FIELD: Binding = Binding::new(&[Key::ENTER], Action::SaveField);
const CANCEL_EDIT: Binding = Binding::new(&[Key::ESC], Action::CancelEdit);
const CLEAR_FIELD: Binding = Binding::new(const { &[Key::ctrl('u')] }, Action::ClearField);
const REVEAL_FIELD: Binding = Binding::new(const { &[Key::ctrl('r')] }, Action::RevealField);
const HIDE_FIELD: Binding = Binding::new(const { &[Key::ctrl('r')] }, Action::HideField);
const KEEP: Binding = Binding::new(&[Key::ESC], Action::Keep);
const COMPLETE: Binding = Binding::new(&[Key::TAB], Action::Complete);

/// The sheet's keys for the keys sheet, in the order a user meets them.
pub(crate) const KEYS: &[Binding] = &[
    MOVE,
    SECTION,
    CHOOSE,
    TOGGLE,
    EDIT,
    OPEN,
    RUN,
    LOAD,
    COMPLETE,
    DETAILS,
    DELETE,
    ASK,
    KEEP,
    SAVE_FIELD,
    CANCEL_EDIT,
    CLEAR_FIELD,
    REVEAL_FIELD,
    HIDE_FIELD,
    CLOSE,
    BACK,
];

/// The one field editor's keys (§9.12), in every sheet. It types as the
/// input does: `←` `→`, `delete` and the caret keys edit anywhere in the
/// text, not only at its end.
pub(crate) fn field_keymap() -> Keymap {
    Keymap::sheet(vec![SAVE_FIELD, CANCEL_EDIT, CLEAR_FIELD]).with_typing(Typing::Input)
}

/// The field editor of a secret: the same keys and `ctrl+r`, which says what
/// it will do (`show` while masked, `hide` while shown).
pub(crate) fn secret_field_keymap(revealed: bool) -> Keymap {
    let toggle = if revealed { HIDE_FIELD } else { REVEAL_FIELD };
    Keymap::sheet(vec![SAVE_FIELD, CANCEL_EDIT, CLEAR_FIELD, toggle]).with_typing(Typing::Input)
}

impl Sheet {
    /// What the sheet answers to now: the focused row's key and the
    /// filter's letters; the field editor's keys while a value is edited; `enter` / `esc` while it asks.
    pub(crate) fn keymap(&self) -> Keymap {
        match &self.step {
            SheetActivity::Editing { row, revealed, .. } if self.is_secret(row) => {
                secret_field_keymap(*revealed)
            }
            SheetActivity::Editing { .. } => field_keymap(),
            // While it asks, only the answer: `←→` switch no tab here, nor
            // in a field (design spec §10).
            SheetActivity::Confirming { .. } => Keymap::sheet(vec![ASK, KEEP]),
            SheetActivity::List => {
                let mut bindings = Vec::new();
                if self.list.cursor_rows().len() > 1 {
                    bindings.push(MOVE);
                }
                if self.heading.tabs.len() > 1 {
                    bindings.push(SECTION);
                }
                if let Some(row) = self.focused().filter(|_| !self.busy) {
                    bindings.extend(match row.kind {
                        RowKind::Choice { .. } => Some(CHOOSE),
                        RowKind::Toggle { .. } => Some(TOGGLE),
                        RowKind::Value { .. } if self.read_only || row.fixed => None,
                        RowKind::Value { .. } => Some(EDIT),
                        RowKind::Link { .. } => Some(OPEN),
                        RowKind::Action { destructive: true } => Some(ASK),
                        RowKind::Action { destructive: false } if row.keys.loads => Some(LOAD),
                        RowKind::Action { destructive: false } => Some(self.runs),
                        // Never focused.
                        RowKind::Locked => None,
                    });
                    if row.keys.completes {
                        bindings.push(COMPLETE);
                    }
                    if self.deletes
                        && !row.keys.undeletable
                        && row.kind != (RowKind::Action { destructive: true })
                    {
                        bindings.push(DELETE);
                    }
                }
                if self.details || self.focused().is_some_and(|row| row.keys.edits_details) {
                    bindings.push(DETAILS);
                }
                bindings.push(if self.back { BACK } else { CLOSE });
                let typing = if self.has_filter() {
                    Typing::Input
                } else {
                    Typing::Off
                };
                Keymap::sheet(bindings).with_typing(typing)
            }
        }
    }

    /// Handle `key`: move, filter, switch tab, edit, ask, or hand the owner
    /// an event. A key the keymap neither binds nor types does nothing.
    pub(crate) fn apply_key(&mut self, key: KeyEvent) -> SheetEvent {
        let keymap = self.keymap();
        let Some(action) = keymap.resolve(key) else {
            if keymap.is_typing(key) {
                self.type_key(key);
            }
            return SheetEvent::None;
        };
        let focused = self.focused().map(|row| row.id.clone());
        // A row whose value has no effect now is not changed: the owner says so.
        if matches!(action, Action::Toggle | Action::Edit)
            && self.focused().is_some_and(|row| row.dormant)
        {
            return focused.map_or(SheetEvent::None, SheetEvent::Dormant);
        }
        match (action, focused) {
            (Action::Move, _) => self.move_focus(key.code == KeyCode::Up),
            (Action::Section, _) => {
                // Inside the filter's text `←` `→` move the caret; from its
                // ends they switch the section (§6.1), so an empty filter
                // switches at once.
                let right = key.code == KeyCode::Right;
                if self.has_filter() {
                    let filter = self.list.filter();
                    let inside = if right {
                        !filter.at_end()
                    } else {
                        !filter.at_start()
                    };
                    if inside {
                        self.list.edit_filter(if right {
                            FieldEdit::Right
                        } else {
                            FieldEdit::Left
                        });
                        return SheetEvent::None;
                    }
                }
                return self.switch_tab(right);
            }
            (Action::EditProvider, _) => return SheetEvent::Details,
            (Action::Close, _) => return SheetEvent::Close,
            (Action::Back, _) => return SheetEvent::Back,
            (Action::SaveField, _) => return self.save_field(),
            (Action::CancelEdit | Action::Keep, _) => self.step = SheetActivity::List,
            (Action::ClearField, _) => {
                if let SheetActivity::Editing { field, .. } = &mut self.step {
                    field.clear();
                }
            }
            (Action::RevealField | Action::HideField, _) => {
                if let SheetActivity::Editing { revealed, .. } = &mut self.step {
                    *revealed = action == Action::RevealField;
                }
            }
            // The first `enter` or `ctrl+d` asks; the answer, `enter`, runs
            // the action or deletes the row.
            (Action::Delete, focused) => {
                match std::mem::replace(&mut self.step, SheetActivity::List) {
                    SheetActivity::Confirming { row, delete: true } => {
                        return SheetEvent::Delete(row)
                    }
                    SheetActivity::Confirming { row, delete: false } => {
                        return SheetEvent::Run(row)
                    }
                    _ => {
                        if let Some(row) = focused {
                            let delete = DELETE.matches(key);
                            self.step = SheetActivity::Confirming { row, delete };
                        }
                    }
                }
            }
            (Action::Edit, Some(row)) => {
                // A secret's edit starts empty whatever the row holds: a stored
                // secret is never put on screen, so there is nothing to show.
                let text = match self.focused() {
                    Some(Row {
                        secret: false,
                        kind:
                            RowKind::Value {
                                value: Some(value), ..
                            },
                        ..
                    }) => value.clone(),
                    _ => String::new(),
                };
                self.step = SheetActivity::Editing {
                    row,
                    field: TextField::new(text),
                    revealed: false,
                };
            }
            (Action::Choose, Some(row)) => return SheetEvent::Choose(row),
            (Action::Toggle, Some(row)) => return SheetEvent::Toggle(row),
            (Action::Open, Some(row)) => return SheetEvent::Open(row),
            (Action::Run | Action::Load, Some(row)) => return SheetEvent::Run(row),
            (Action::Complete, Some(row)) => return SheetEvent::Complete(row),
            _ => {}
        }
        SheetEvent::None
    }

    /// A paste: into the field being edited, else into the filter, at its
    /// caret. The field drops control characters, so a copied newline never
    /// saves the field. A paste on a secret row is most likely the secret: it
    /// is dropped, never shown in clear on the filter row.
    pub(crate) fn paste(&mut self, text: &str) {
        let on_secret = self.focused().is_some_and(|row| row.secret);
        match &mut self.step {
            SheetActivity::Editing { field, .. } => field.paste(text),
            SheetActivity::List if on_secret => {}
            SheetActivity::List => {
                if self.list.paste_into_filter(text) {
                    self.list.pin_focus();
                }
            }
            SheetActivity::Confirming { .. } => {}
        }
    }

    /// The field's or the filter's typing: one edit around its caret, the
    /// same keys in every one-line field (§6.1).
    fn type_key(&mut self, key: KeyEvent) {
        let Some(edit) = crate::keymap::edit_of(key) else {
            return;
        };
        match &mut self.step {
            SheetActivity::Editing { field, .. } => field.apply(edit),
            SheetActivity::List => {
                if self.list.edit_filter(edit) {
                    self.list.pin_focus();
                }
            }
            SheetActivity::Confirming { .. } => {}
        }
    }

    /// Move the focus to the next focusable row shown above or below.
    fn move_focus(&mut self, up: bool) {
        self.list.move_focus(if up { -1 } else { 1 });
    }

    fn switch_tab(&mut self, right: bool) -> SheetEvent {
        let next = if right {
            Some(self.heading.tab + 1).filter(|next| *next < self.heading.tabs.len())
        } else {
            self.heading.tab.checked_sub(1)
        };
        match next {
            Some(next) => {
                self.heading.tab = next;
                SheetEvent::Tab(next)
            }
            None => SheetEvent::None,
        }
    }

    /// Enter in the field editor: hand the text over and move to the next
    /// row (§9.12).
    fn save_field(&mut self) -> SheetEvent {
        let SheetActivity::Editing { row, field, .. } =
            std::mem::replace(&mut self.step, SheetActivity::List)
        else {
            return SheetEvent::None;
        };
        self.move_focus(false);
        SheetEvent::Save {
            row,
            value: field.into_text(),
        }
    }
}
