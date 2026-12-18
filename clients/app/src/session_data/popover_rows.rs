//! The tray's popovers as plain data (`app.md` §9.12): a title row with its
//! scope, a filter, rows in groups, a detail
//! line for the focused row, and a keys row. This holds what a popover shows
//! and how its focus and filter move (its rows, filter and focus are an
//! `agent::sheet::List`, the TUI's sheet's); `views::composer::popover` draws it and
//! `popovers` builds one from the agent's facts. Nothing here touches a
//! window, so its tests run without one.
//!
//! The rules are the TUI's sheet (`tui.md` §9.12), except for the filter: only
//! a sheet that is `filterable` has one (the model list and the skills, whose
//! length is the user's data), where letters filter (space is a letter,
//! matching label, description or group in any case; the filter is matched
//! trimmed, so a space at its end narrows nothing). On any other sheet a
//! letter jumps to the next row whose label starts with it, as a macOS menu
//! does, and never filters. `↑↓` move over the rows that can be chosen (a
//! locked row is skipped), `enter` chooses (a setting's choice is saved as the
//! default too), `esc` closes.

use agent::field::FieldEdit;
use agent::sheet::{self, Filtering, ListRow};

/// What the popover's title row says about where a choice applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceScope {
    /// Read only, nothing to choose.
    ReadOnly,
    /// Each choice is written to the config as it is made.
    Saved,
    /// A question before something is done; `esc` keeps things as they are.
    Asks,
}

impl ChoiceScope {
    /// The words after the title.
    pub const fn words(self) -> &'static str {
        match self {
            ChoiceScope::ReadOnly => "read only",
            ChoiceScope::Saved => "saved in your config",
            ChoiceScope::Asks => "asks first",
        }
    }
}

/// What a row is and does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PopoverRowKind {
    /// One of the group: `enter` chooses it; `chosen` marks the one in use.
    Choice { chosen: bool },
    /// Opens elsewhere (Settings): `enter` follows it.
    Link,
    /// Cannot be chosen, and says why; the cursor skips it.
    Locked,
    /// A fact to read (`/status`): the cursor stops on it, `enter` does
    /// nothing.
    Fact,
    /// A switch (a skill's trust): `enter` flips it.
    Toggle { on: bool },
}

/// One row of a popover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PopoverRow {
    /// What the sheet answers with.
    pub id: String,
    pub label: String,
    /// The muted words after the label.
    pub describe: String,
    /// The fact on the right: `in use`, or the link's words.
    pub value: String,
    /// The group heading it sits under, `None` for an ungrouped list.
    pub group: Option<String>,
    /// The line under the list while the row has the focus.
    pub detail: Option<String>,
    pub kind: PopoverRowKind,
    /// Its words are an error and drawn in `err`.
    pub failing: bool,
}

impl PopoverRow {
    fn new(id: &str, label: &str, kind: PopoverRowKind) -> Self {
        Self {
            id: id.to_string(),
            label: label.to_string(),
            describe: String::new(),
            value: String::new(),
            group: None,
            detail: None,
            kind,
            failing: false,
        }
    }

    /// A row to choose; `chosen` marks the one in use.
    pub fn choice(id: &str, label: &str, chosen: bool) -> Self {
        let row = Self::new(id, label, PopoverRowKind::Choice { chosen });
        if chosen {
            row.value("in use")
        } else {
            row
        }
    }

    /// A row that opens elsewhere.
    pub fn link(id: &str, label: &str) -> Self {
        Self::new(id, label, PopoverRowKind::Link)
    }

    /// A fact to read: its words are the value, after the label.
    pub fn fact(id: &str, label: &str, value: &str) -> Self {
        Self::new(id, label, PopoverRowKind::Fact).describe(value)
    }

    /// A switch, `on` or off.
    pub fn toggle(id: &str, label: &str, on: bool) -> Self {
        Self::new(id, label, PopoverRowKind::Toggle { on }).value(if on { "on" } else { "off" })
    }

    /// A row that cannot be chosen.
    pub fn locked(id: &str, label: &str) -> Self {
        Self::new(id, label, PopoverRowKind::Locked)
    }

    pub fn describe(mut self, words: &str) -> Self {
        self.describe = words.to_string();
        self
    }

    pub fn value(mut self, words: &str) -> Self {
        self.value = words.to_string();
        self
    }

    pub fn in_group(mut self, group: &str) -> Self {
        self.group = Some(group.to_string());
        self
    }

    pub fn detail(mut self, words: &str) -> Self {
        self.detail = Some(words.to_string());
        self
    }

    pub fn failing(mut self) -> Self {
        self.failing = true;
        self
    }

    /// Whether `enter` does something on it.
    pub fn actionable(&self) -> bool {
        !matches!(self.kind, PopoverRowKind::Locked)
    }
}

/// What the SDK's list asks of a row (`agent::sheet`).
impl ListRow for PopoverRow {
    fn id(&self) -> &str {
        &self.id
    }

    /// The filter matches its label, its description or its group.
    fn filter_words(&self) -> Vec<&str> {
        [
            Some(self.label.as_str()),
            Some(self.describe.as_str()),
            self.group.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn takes_cursor(&self) -> bool {
        self.actionable()
    }

    /// The focus rests on any row it is named on, a locked one too: a click
    /// names its row, then asks `enter` of it.
    fn holds_focus(&self) -> bool {
        true
    }

    fn is_chosen(&self) -> bool {
        matches!(self.kind, PopoverRowKind::Choice { chosen: true })
    }
}

/// What a key in a popover asks of the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Nothing for the window to do.
    None,
    /// Choose the row `id`.
    Choose { id: String },
    /// Follow the link row `id`.
    Follow(String),
    /// Close the popover.
    Close,
}

/// A popover: its words, its rows, its filter and its focus.
#[derive(Clone, Debug)]
pub struct PopoverSheet {
    pub title: String,
    pub scope: ChoiceScope,
    /// The link in the title row's corner (`Providers…`), if the popover has
    /// one: its label and the id it follows.
    pub corner: Option<(String, String)>,
    /// A line of guidance under the list, above the keys.
    pub note: Option<String>,
    /// What the list says when it has no rows.
    pub empty: String,
    /// The rows, the filter and the focus, kept by the SDK's rules. Whether
    /// the sheet has a filter is set by the builder, never derived from the
    /// rows: only a list whose length is the user's data has one.
    list: sheet::List<PopoverRow>,
    /// The person moved the focus or typed: the rows no longer pull it back
    /// to the one in use.
    moved: bool,
    /// No row shows the focus until a key or the pointer picks one, as in a
    /// menu opened by a press (the Add menu): `↓` then lands on the first
    /// row, `↑` on the last, and `enter` does nothing.
    quiet: bool,
}

impl PopoverSheet {
    pub fn new(
        title: &str,
        scope: ChoiceScope,
        filtering: Filtering,
        rows: Vec<PopoverRow>,
    ) -> Self {
        let mut sheet = Self {
            title: title.to_string(),
            scope,
            corner: None,
            note: None,
            empty: "nothing to choose".to_string(),
            list: sheet::List::new(rows, filtering),
            moved: false,
            quiet: false,
        };
        sheet.focus_chosen();
        sheet
    }

    /// A sheet whose focus shows only once a key or the pointer picks a row.
    #[must_use]
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// The focused row as drawn: none on a quiet sheet nothing picked yet.
    pub fn shown_focus(&self) -> Option<&PopoverRow> {
        if self.quiet && !self.moved {
            return None;
        }
        self.focused()
    }

    pub fn with_corner(mut self, label: &str, id: &str) -> Self {
        self.corner = Some((label.to_string(), id.to_string()));
        self
    }

    pub fn with_note(mut self, words: &str) -> Self {
        self.note = Some(words.to_string());
        self
    }

    pub fn with_empty(mut self, words: &str) -> Self {
        self.empty = words.to_string();
        self
    }

    /// Whether the sheet has a filter.
    pub fn filterable(&self) -> bool {
        self.list.filtering() != Filtering::Off
    }

    /// Every row, filtered or not.
    pub fn rows(&self) -> &[PopoverRow] {
        self.list.rows()
    }

    /// The rows the filter keeps, in order. The filter is matched trimmed,
    /// as the TUI's is: a space narrows only once a word follows it.
    pub fn visible(&self) -> Vec<&PopoverRow> {
        self.list.shown()
    }

    /// The filter as typed.
    pub fn filter(&self) -> &str {
        self.list.filter().text()
    }

    /// The focused row, if the filter leaves any.
    pub fn focused(&self) -> Option<&PopoverRow> {
        self.list.focused()
    }

    /// Put the focus on the row `id`, if the filter shows it.
    pub fn focus_on(&mut self, id: &str) {
        if self.list.shown().iter().any(|row| row.id == id) {
            self.list.name_focus(Some(id));
            self.moved = true;
        }
    }

    /// The focus starts on the row in use.
    fn focus_chosen(&mut self) {
        let chosen = self.list.chosen().map(|row| row.id.clone());
        self.list.name_focus(chosen.as_deref());
    }

    /// Replace the rows (a model list that arrived, a setting that moved):
    /// the focus and the filter stay where they were.
    pub fn set_rows(&mut self, rows: Vec<PopoverRow>) {
        self.list.set_rows(rows);
        if !self.moved {
            self.focus_chosen();
        }
    }

    /// A character typed. On a filterable sheet it goes on the filter, and
    /// the focus goes to the first row that can be chosen; on any other it
    /// jumps (`jump_to`) and the list is never narrowed.
    pub fn type_char(&mut self, ch: char) {
        if ch.is_control() {
            return;
        }
        if !self.list.edit_filter(FieldEdit::Insert(ch)) {
            self.jump_to(ch);
            return;
        }
        self.list.name_focus(None);
        self.moved = true;
    }

    /// A letter on a sheet without a filter: the focus goes to the next row
    /// that can be chosen whose label starts with it, in any case, wrapping
    /// past the end (and back to the focused row when it is the only one). A
    /// locked row is skipped; a letter nothing starts with leaves the focus
    /// where it is.
    fn jump_to(&mut self, ch: char) {
        let letter: String = ch.to_lowercase().collect();
        let order = self.list.cursor_rows();
        let after = self
            .focused()
            .and_then(|focused| order.iter().position(|row| row.id == focused.id))
            .map_or(0, |at| at + 1);
        let target = (0..order.len())
            .map(|step| order[(after + step) % order.len()])
            .find(|row| row.label.to_lowercase().starts_with(&letter))
            .map(|row| row.id.clone());
        if let Some(id) = target {
            self.list.name_focus(Some(&id));
            self.moved = true;
        }
    }

    /// `backspace`: one character off the filter, if the sheet has one.
    pub fn backspace(&mut self) {
        if !self.list.edit_filter(FieldEdit::Backspace) {
            return;
        }
        self.list.name_focus(None);
        self.moved = true;
    }

    /// `↑` (negative) or `↓` (positive): over the rows that can be chosen,
    /// stopping at the ends. The row it lands on is named, at an end too.
    pub fn move_focus(&mut self, by: isize) {
        let order = self.list.cursor_rows();
        // A quiet sheet's first key picks an end.
        let end = if by < 0 { order.last() } else { order.first() };
        let Some(end) = end.map(|row| row.id.clone()) else {
            return;
        };
        if self.quiet && !self.moved {
            self.list.name_focus(Some(&end));
        } else {
            self.list.move_focus(by);
            self.list.pin_focus();
        }
        self.moved = true;
    }

    /// `enter`.
    pub fn enter(&self) -> Answer {
        let Some(row) = self.shown_focus() else {
            return Answer::None;
        };
        match &row.kind {
            PopoverRowKind::Choice { .. } | PopoverRowKind::Toggle { .. } => {
                Answer::Choose { id: row.id.clone() }
            }
            PopoverRowKind::Link => Answer::Follow(row.id.clone()),
            PopoverRowKind::Locked | PopoverRowKind::Fact => Answer::None,
        }
    }

    /// The detail line: the focused row's, else the sheet's note.
    pub fn detail(&self) -> Option<&str> {
        self.focused()
            .and_then(|row| row.detail.as_deref())
            .or(self.note.as_deref())
    }
}

#[cfg(test)]
mod tests;
