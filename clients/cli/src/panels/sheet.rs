//! The sheet (design spec §9.12): the one component for every setting,
//! picker and list. A title row that states the scope, optional tabs, an
//! optional filter, rows of six kinds (optionally grouped), a detail line
//! for the focused row and a hint row drawn from its keymap. It keeps the
//! focused row on screen, edits a value in its one field editor, and asks
//! before a destructive action runs.
//!
//! The sheet holds only what the user is doing (focus, filter, the field
//! being edited, the question being asked). Its owner builds the rows and
//! answers the [`SheetEvent`] each key produces ([`SheetOwner`]).

use std::sync::Arc;

use agent::Config;
use crossterm::event::{KeyCode, KeyEvent};

use crate::config_writer::ConfigWriter;
use crate::keymap::{Action, Binding, Key, Keymap, Typing};
use crate::panels::PanelAction;

mod render;
#[cfg(test)]
mod tests;

/// The most list rows a sheet asks for; longer lists scroll.
const MAX_LIST_ROWS: usize = 12;

/// Where a sheet's changes go, stated on its title row (§8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// The current session only; `ctrl+s` saves as default where offered.
    Session,
    /// The user-global config file.
    Saved,
}

impl Scope {
    pub(crate) const fn words(self) -> &'static str {
        match self {
            Scope::Session => "applies to this session",
            Scope::Saved => "saved to ~/.lulu/config.yaml",
        }
    }
}

/// The six row kinds (§9.12), each with one rendering and one key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RowKind {
    /// One of a choose-one list: `●` chosen, `○` the others; enter chooses.
    Choice { chosen: bool },
    /// `on` / `off`; space turns it on or off.
    Toggle { on: bool },
    /// A value, or its §8 empty word (`unset`); enter edits it inline.
    Value {
        value: Option<String>,
        unset: String,
    },
    /// The current value and `▸`; enter opens a sub-screen.
    Link { value: String },
    /// A label only; enter runs it. A destructive one is in `err` and asks.
    Action { destructive: bool },
    /// `locked`; no key, and the cursor skips it.
    Locked,
}

/// One row of a sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    /// What the owner knows the row by; events name it.
    pub(crate) id: String,
    pub(crate) label: String,
    /// Secondary text after the label, in `muted`.
    pub(crate) description: String,
    /// The group heading the row sits under, if any.
    pub(crate) group: Option<String>,
    /// The detail line while the row has the focus.
    pub(crate) detail: String,
    pub(crate) kind: RowKind,
}

impl Row {
    fn new(id: &str, label: &str, kind: RowKind) -> Self {
        Self {
            id: id.to_string(),
            label: label.to_string(),
            description: String::new(),
            group: None,
            detail: String::new(),
            kind,
        }
    }

    pub(crate) fn choice(id: &str, label: &str, chosen: bool) -> Self {
        Self::new(id, label, RowKind::Choice { chosen })
    }

    pub(crate) fn toggle(id: &str, label: &str, on: bool) -> Self {
        Self::new(id, label, RowKind::Toggle { on })
    }

    /// A value row; `unset` is what it shows without a value of its own.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "value rows arrive with roadmap PRs 7 and 8")
    )]
    pub(crate) fn value(
        id: &str,
        label: &str,
        value: Option<&str>,
        unset: crate::format::Unset<'_>,
    ) -> Self {
        Self::new(
            id,
            label,
            RowKind::Value {
                value: value.map(str::to_string),
                unset: unset.render(),
            },
        )
    }

    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "link rows arrive with roadmap PRs 7 and 8")
    )]
    pub(crate) fn link(id: &str, label: &str, value: &str) -> Self {
        Self::new(
            id,
            label,
            RowKind::Link {
                value: value.to_string(),
            },
        )
    }

    /// An action row; a `destructive` one asks before it runs.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "action rows arrive with roadmap PRs 7 and 8")
    )]
    pub(crate) fn action(id: &str, label: &str, destructive: bool) -> Self {
        Self::new(id, label, RowKind::Action { destructive })
    }

    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "locked rows arrive with roadmap PR 7")
    )]
    pub(crate) fn locked(id: &str, label: &str) -> Self {
        Self::new(id, label, RowKind::Locked)
    }

    pub(crate) fn describe(mut self, description: &str) -> Self {
        self.description = description.to_string();
        self
    }

    pub(crate) fn in_group(mut self, group: &str) -> Self {
        self.group = Some(group.to_string());
        self
    }

    pub(crate) fn detail(mut self, detail: &str) -> Self {
        self.detail = detail.to_string();
        self
    }

    const fn focusable(&self) -> bool {
        !matches!(self.kind, RowKind::Locked)
    }

    /// Whether the filter `query` (already lower-cased) keeps this row.
    fn matches(&self, query: &str) -> bool {
        [
            self.label.as_str(),
            self.description.as_str(),
            self.group.as_deref().unwrap_or_default(),
        ]
        .iter()
        .any(|text| text.to_lowercase().contains(query))
    }
}

/// What a key did that the sheet's owner must answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SheetEvent {
    /// Nothing for the owner: the sheet moved, filtered or changed step.
    None,
    Close,
    /// Enter on a choice.
    Choose(String),
    /// `ctrl+s` on a choice: use it, and save it as the default.
    SaveDefault(String),
    /// Space on a toggle.
    Toggle(String),
    /// Enter on a link.
    Open(String),
    /// Enter on an action; a destructive one after its question.
    Run(String),
    /// Enter in the field editor: the row's new text.
    Save {
        row: String,
        value: String,
    },
    /// `←` `→` moved to the tab at this index.
    Tab(usize),
}

/// What the sheet is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    List,
    /// The one field editor: the row being edited and its text.
    Editing {
        row: String,
        text: String,
    },
    /// A destructive action's question.
    Confirming {
        row: String,
    },
}

/// A group heading or a row, as the list draws them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item<'a> {
    Group(&'a str),
    Row(&'a Row),
}

#[derive(Debug)]
pub(crate) struct Sheet {
    title: String,
    scope: Scope,
    tabs: Vec<String>,
    tab: usize,
    /// `None` for a sheet without a filter.
    filter: Option<String>,
    rows: Vec<Row>,
    /// The focused row's id; the first focusable row shown when it is gone.
    focus: Option<String>,
    /// The detail line when the focused row has none.
    note: String,
    /// Offers `ctrl+s` on choices (a session-scoped sheet).
    saves_default: bool,
    step: Step,
}

const MOVE: Binding = Binding::new(&[Key::UP, Key::DOWN], Action::Move);
const CLOSE: Binding = Binding::new(&[Key::ESC], Action::Close);

impl Sheet {
    /// A sheet with a filter, focused on its chosen option if it has one.
    pub(crate) fn new(title: &str, scope: Scope, rows: Vec<Row>) -> Self {
        let focus = rows
            .iter()
            .find(|row| row.kind == RowKind::Choice { chosen: true })
            .or_else(|| rows.iter().find(|row| row.focusable()))
            .map(|row| row.id.clone());
        Self {
            title: title.to_string(),
            scope,
            tabs: Vec::new(),
            tab: 0,
            filter: Some(String::new()),
            rows,
            focus,
            note: String::new(),
            saves_default: false,
            step: Step::List,
        }
    }

    /// Without a filter: letters do nothing.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "read-only sheets arrive with roadmap PR 7")
    )]
    pub(crate) fn without_filter(mut self) -> Self {
        self.filter = None;
        self
    }

    /// Tabs across the top, `active` selected; `←` `→` switch them.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "tabs arrive with roadmap PRs 8 and 9")
    )]
    pub(crate) fn with_tabs(mut self, tabs: &[&str], active: usize) -> Self {
        self.tabs = tabs.iter().map(|tab| (*tab).to_string()).collect();
        self.tab = active.min(self.tabs.len().saturating_sub(1));
        self
    }

    /// The detail line for rows without their own.
    pub(crate) fn with_note(mut self, note: &str) -> Self {
        self.note = note.to_string();
        self
    }

    /// Offer `ctrl+s save as default` on choices.
    pub(crate) fn saving_default(mut self) -> Self {
        self.saves_default = true;
        self
    }

    /// New rows, as the owner sees them now. The focus stays on its row
    /// while that row is there.
    pub(crate) fn set_rows(&mut self, rows: Vec<Row>) {
        self.rows = rows;
        self.refocus();
    }

    #[cfg(test)]
    pub(crate) fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Focus the row `id`, if the filter shows it.
    pub(crate) fn set_focus(&mut self, id: &str) {
        self.focus = Some(id.to_string());
        self.refocus();
    }

    /// The focused row: the one focus names while the filter shows it, else
    /// the first focusable row shown.
    pub(crate) fn focused(&self) -> Option<&Row> {
        let shown = self.shown();
        shown
            .iter()
            .find(|row| Some(&row.id) == self.focus.as_ref() && row.focusable())
            .or_else(|| shown.iter().find(|row| row.focusable()))
            .copied()
    }

    /// The rows the filter keeps, in order.
    fn shown(&self) -> Vec<&Row> {
        let query = self
            .filter
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        self.rows.iter().filter(|row| row.matches(&query)).collect()
    }

    /// `rows` with a heading before each change of group.
    fn items<'a>(rows: impl IntoIterator<Item = &'a Row>) -> Vec<Item<'a>> {
        let mut items = Vec::new();
        let mut group: Option<&str> = None;
        for row in rows {
            if row.group.as_deref() != group {
                group = row.group.as_deref();
                if let Some(name) = group {
                    items.push(Item::Group(name));
                }
            }
            items.push(Item::Row(row));
        }
        items
    }

    /// Pin the focus to the row it resolves to. With nothing shown it stays
    /// where it was, so clearing the filter brings it back.
    fn refocus(&mut self) {
        if let Some(id) = self.focused().map(|row| row.id.clone()) {
            self.focus = Some(id);
        }
    }

    /// The rows this sheet asks for below the input: its borders, title
    /// and gap, tabs and filter when present, the list (at most
    /// [`MAX_LIST_ROWS`], at least one), the detail line and the hint row.
    pub(crate) fn height(&self) -> u16 {
        let list = Self::items(&self.rows).len().clamp(1, MAX_LIST_ROWS);
        let optional = usize::from(!self.tabs.is_empty()) + usize::from(self.filter.is_some());
        u16::try_from(2 + 2 + optional + list + 2).unwrap_or(u16::MAX)
    }

    /// What the sheet answers to now: the focused row's key, `ctrl+s` where
    /// a choice can be saved, and the filter's letters; the field editor's
    /// keys while a value is edited; `enter` / `esc` while it asks.
    pub(crate) fn keymap(&self) -> Keymap {
        match &self.step {
            Step::Editing { .. } => Keymap::sheet(vec![
                Binding::new(&[Key::ENTER], Action::SaveField),
                Binding::new(&[Key::ESC], Action::CancelEdit),
                Binding::new(const { &[Key::ctrl('u')] }, Action::ClearField),
            ])
            .with_typing(Typing::Field),
            Step::Confirming { .. } => Keymap::sheet(vec![
                Binding::new(&[Key::ENTER], Action::Delete),
                Binding::new(&[Key::ESC], Action::Keep),
            ]),
            Step::List => {
                let mut bindings = Vec::new();
                if self.shown().iter().filter(|row| row.focusable()).count() > 1 {
                    bindings.push(MOVE);
                }
                if self.tabs.len() > 1 {
                    bindings.push(Binding::new(&[Key::LEFT, Key::RIGHT], Action::Section));
                }
                if let Some(row) = self.focused() {
                    bindings.extend(match row.kind {
                        RowKind::Choice { .. } => Some(Binding::new(&[Key::ENTER], Action::Choose)),
                        RowKind::Toggle { .. } => Some(Binding::new(&[Key::SPACE], Action::Toggle)),
                        RowKind::Value { .. } => Some(Binding::new(&[Key::ENTER], Action::Edit)),
                        RowKind::Link { .. } => Some(Binding::new(&[Key::ENTER], Action::Open)),
                        RowKind::Action { destructive } => Some(Binding::new(
                            &[Key::ENTER],
                            if destructive {
                                Action::Delete
                            } else {
                                Action::Run
                            },
                        )),
                        // Never focused.
                        RowKind::Locked => None,
                    });
                    if self.saves_default && matches!(row.kind, RowKind::Choice { .. }) {
                        bindings.push(Binding::new(
                            const { &[Key::ctrl('s')] },
                            Action::SaveDefault,
                        ));
                    }
                }
                bindings.push(CLOSE);
                let typing = if self.filter.is_some() {
                    Typing::Filter
                } else {
                    Typing::Off
                };
                Keymap::sheet(bindings).with_typing(typing)
            }
        }
    }

    /// Handle `key`: move, filter, switch tab, edit, ask, or hand the owner
    /// an event. A key the keymap neither binds nor types does nothing.
    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> SheetEvent {
        let keymap = self.keymap();
        let Some(action) = keymap.resolve(key) else {
            if keymap.is_typing(key) {
                self.type_key(key);
            }
            return SheetEvent::None;
        };
        let focused = self.focused().map(|row| row.id.clone());
        match (action, focused) {
            (Action::Move, _) => self.move_focus(key.code == KeyCode::Up),
            (Action::Section, _) => return self.switch_tab(key.code == KeyCode::Right),
            (Action::Close, _) => return SheetEvent::Close,
            (Action::SaveField, _) => return self.save_field(),
            (Action::CancelEdit | Action::Keep, _) => self.step = Step::List,
            (Action::ClearField, _) => {
                if let Step::Editing { text, .. } = &mut self.step {
                    text.clear();
                }
            }
            // The first `enter` asks; the second, the answer, runs it.
            (Action::Delete, focused) => match std::mem::replace(&mut self.step, Step::List) {
                Step::Confirming { row } => return SheetEvent::Run(row),
                _ => {
                    if let Some(row) = focused {
                        self.step = Step::Confirming { row };
                    }
                }
            },
            (Action::Edit, Some(row)) => {
                let text = match self.focused().map(|row| &row.kind) {
                    Some(RowKind::Value {
                        value: Some(value), ..
                    }) => value.clone(),
                    _ => String::new(),
                };
                self.step = Step::Editing { row, text };
            }
            (Action::Choose, Some(row)) => return SheetEvent::Choose(row),
            (Action::SaveDefault, Some(row)) => return SheetEvent::SaveDefault(row),
            (Action::Toggle, Some(row)) => return SheetEvent::Toggle(row),
            (Action::Open, Some(row)) => return SheetEvent::Open(row),
            (Action::Run, Some(row)) => return SheetEvent::Run(row),
            _ => {}
        }
        SheetEvent::None
    }

    /// A paste: into the field being edited, else into the filter. Control
    /// characters are dropped, so a copied newline never saves the field.
    pub(crate) fn paste(&mut self, text: &str) {
        match &mut self.step {
            Step::Editing { text: field, .. } => crate::panels::paste_into_buffer(field, text),
            Step::List => {
                if let Some(filter) = &mut self.filter {
                    crate::panels::paste_into_buffer(filter, text);
                    self.refocus();
                }
            }
            Step::Confirming { .. } => {}
        }
    }

    /// The filter's or the field's typing: a character, or backspace.
    fn type_key(&mut self, key: KeyEvent) {
        let text = match &mut self.step {
            Step::Editing { text, .. } => text,
            Step::List => match &mut self.filter {
                Some(filter) => filter,
                None => return,
            },
            Step::Confirming { .. } => return,
        };
        match key.code {
            KeyCode::Backspace => {
                text.pop();
            }
            KeyCode::Char(ch) => text.push(ch),
            _ => {}
        }
        if self.step == Step::List {
            self.refocus();
        }
    }

    /// Move the focus to the next focusable row shown above or below.
    fn move_focus(&mut self, up: bool) {
        let shown: Vec<&Row> = self
            .shown()
            .into_iter()
            .filter(|row| row.focusable())
            .collect();
        let Some(at) = self
            .focused()
            .and_then(|focused| shown.iter().position(|row| row.id == focused.id))
        else {
            return;
        };
        let next = if up {
            at.checked_sub(1)
        } else {
            Some(at + 1).filter(|next| *next < shown.len())
        };
        if let Some(next) = next {
            self.focus = Some(shown[next].id.clone());
        }
    }

    fn switch_tab(&mut self, right: bool) -> SheetEvent {
        let next = if right {
            Some(self.tab + 1).filter(|next| *next < self.tabs.len())
        } else {
            self.tab.checked_sub(1)
        };
        match next {
            Some(next) => {
                self.tab = next;
                SheetEvent::Tab(next)
            }
            None => SheetEvent::None,
        }
    }

    /// Enter in the field editor: hand the text over and move to the next
    /// row (§9.12).
    fn save_field(&mut self) -> SheetEvent {
        let Step::Editing { row, text } = std::mem::replace(&mut self.step, Step::List) else {
            return SheetEvent::None;
        };
        self.move_focus(false);
        SheetEvent::Save { row, value: text }
    }
}

/// A panel that is a sheet: it builds the rows and answers the sheet's
/// events. Everything else a panel does (its height, keys, drawing and
/// pastes) is the sheet's.
pub(crate) trait SheetOwner {
    fn sheet(&self) -> &Sheet;
    fn sheet_mut(&mut self) -> &mut Sheet;
    /// Answer `event`. `cfg` and `global_cfg` are the runtime and global
    /// configs; a change to them is saved through `writer`.
    fn answer(
        &mut self,
        event: SheetEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction;
}
