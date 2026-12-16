//! The list inside a sheet (tui.md §9.12, app.md §9): its rows, the filter
//! typed above them and the row that has the focus.
//!
//! Each client keeps its own row type, with what it draws; the list asks a
//! row only what it needs to match and focus it ([`ListRow`]). How the
//! filter matches and where the focus rests are written here once.

use crate::input::field::{FieldEdit, TextField};

/// What the list asks of a row.
pub trait ListRow {
    /// The row's id, unique in its list: the focus names a row by it.
    fn id(&self) -> &str;
    /// The words the filter is matched against (label, description, group,
    /// keywords).
    fn filter_words(&self) -> Vec<&str>;
    /// Whether `↑` and `↓` stop on it.
    fn takes_cursor(&self) -> bool;
    /// Whether the focus may rest on it when it is named (a click).
    fn holds_focus(&self) -> bool {
        self.takes_cursor()
    }
    /// Whether it is the option in use.
    fn is_chosen(&self) -> bool {
        false
    }
}

/// Who narrows the rows as the filter is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filtering {
    /// No filter: letters are not filter text and every row is shown.
    Off,
    /// The list keeps the rows whose words hold the filter's text.
    Words,
    /// The owner narrows and orders the rows itself; the list shows all it
    /// is given.
    Owner,
}

/// A sheet's rows, its filter and its focus.
#[derive(Debug, Clone)]
pub struct List<R> {
    rows: Vec<R>,
    filter: TextField,
    filtering: Filtering,
    /// The id of the row the focus was last put on; the focus falls to
    /// another row while that one is not shown (see [`List::focused`]).
    focus: Option<String>,
}

impl<R: ListRow> List<R> {
    /// A list of `rows` with an empty filter; no row is named for the focus.
    #[must_use]
    pub fn new(rows: Vec<R>, filtering: Filtering) -> Self {
        Self {
            rows,
            filter: TextField::default(),
            filtering,
            focus: None,
        }
    }

    /// Every row the owner handed over, shown or not.
    #[must_use]
    pub fn rows(&self) -> &[R] {
        &self.rows
    }

    /// New rows, as the owner sees them now. The focus keeps its name, so it
    /// stays on its row while that row is there.
    pub fn set_rows(&mut self, rows: Vec<R>) {
        self.rows = rows;
    }

    /// Who narrows the rows.
    #[must_use]
    pub fn filtering(&self) -> Filtering {
        self.filtering
    }

    /// Change who narrows the rows; [`Filtering::Off`] empties the filter.
    pub fn set_filtering(&mut self, filtering: Filtering) {
        if filtering == Filtering::Off {
            self.filter.clear();
        }
        self.filtering = filtering;
    }

    /// The filter, with its caret; empty while filtering is off.
    #[must_use]
    pub fn filter(&self) -> &TextField {
        &self.filter
    }

    /// Apply `edit` to the filter. Returns `false`, and changes nothing,
    /// while filtering is off.
    pub fn edit_filter(&mut self, edit: FieldEdit) -> bool {
        if self.filtering == Filtering::Off {
            return false;
        }
        self.filter.apply(edit);
        true
    }

    /// Paste `text` into the filter at its caret ([`TextField::paste`]).
    /// Returns `false`, and changes nothing, while filtering is off.
    pub fn paste_into_filter(&mut self, text: &str) -> bool {
        if self.filtering == Filtering::Off {
            return false;
        }
        self.filter.paste(text);
        true
    }

    /// The rows the filter keeps, in order. With [`Filtering::Words`] the
    /// filter's text is trimmed and lower-cased, and a row is kept when
    /// that is empty or one of its words, lower-cased, holds it; otherwise
    /// every row.
    #[must_use]
    pub fn shown(&self) -> Vec<&R> {
        if self.filtering != Filtering::Words {
            return self.rows.iter().collect();
        }
        let query = self.filter.trim().to_lowercase();
        self.rows
            .iter()
            .filter(|row| {
                row.filter_words()
                    .iter()
                    .any(|word| word.to_lowercase().contains(&query))
            })
            .collect()
    }

    /// The id of the row the focus was last put on, shown or not.
    #[must_use]
    pub fn focus_name(&self) -> Option<&str> {
        self.focus.as_deref()
    }

    /// Put the focus on the row `id` as given, shown or not; `None` names
    /// none, so the focus falls to the first row it can rest on.
    pub fn name_focus(&mut self, id: Option<&str>) {
        self.focus = id.map(str::to_owned);
    }

    /// The row with the focus: the named row while it is shown and
    /// [holds the focus](ListRow::holds_focus); else the first shown row
    /// that [takes the cursor](ListRow::takes_cursor); else the first shown
    /// row that holds the focus.
    #[must_use]
    pub fn focused(&self) -> Option<&R> {
        let shown = self.shown();
        shown
            .iter()
            .find(|row| Some(row.id()) == self.focus_name() && row.holds_focus())
            .or_else(|| shown.iter().find(|row| row.takes_cursor()))
            .or_else(|| shown.iter().find(|row| row.holds_focus()))
            .copied()
    }

    /// Name the row the focus resolves to ([`Self::focused`]). With none,
    /// the name stays, so clearing the filter brings the focus back.
    pub fn pin_focus(&mut self) {
        if let Some(id) = self.focused().map(|row| row.id().to_owned()) {
            self.focus = Some(id);
        }
    }

    /// The first row that is the option in use, shown or not.
    #[must_use]
    pub fn chosen(&self) -> Option<&R> {
        self.rows.iter().find(|row| row.is_chosen())
    }

    /// The shown rows that `↑` and `↓` stop on, in order.
    #[must_use]
    pub fn cursor_rows(&self) -> Vec<&R> {
        self.shown()
            .into_iter()
            .filter(|row| row.takes_cursor())
            .collect()
    }

    /// Move the focus `steps` rows down the [cursor rows](Self::cursor_rows)
    /// (up when negative), from the focused row's place, or the first when
    /// it is not among them, and stop at either end. Names the row it lands
    /// on only when that is not the focused row already, so a move that goes
    /// nowhere leaves the name as it was. Returns whether it named a row.
    pub fn move_focus(&mut self, steps: isize) -> bool {
        let cursor_rows = self.cursor_rows();
        let Some(last) = cursor_rows.len().checked_sub(1) else {
            return false;
        };
        let focused = self.focused().map(ListRow::id);
        let at = cursor_rows
            .iter()
            .position(|row| Some(row.id()) == focused)
            .unwrap_or(0);
        let to = if steps < 0 {
            at.saturating_sub(steps.unsigned_abs())
        } else {
            at.saturating_add(steps.unsigned_abs()).min(last)
        };
        let Some(landed) = cursor_rows.get(to).map(|row| row.id()) else {
            return false;
        };
        if Some(landed) == focused {
            return false;
        }
        self.focus = Some(landed.to_owned());
        true
    }
}

#[cfg(test)]
mod tests;
