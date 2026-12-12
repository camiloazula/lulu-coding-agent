//! The tray's popovers as plain data (`app.md` §9.12): a title row with its
//! scope, a filter, rows in groups, a detail
//! line for the focused row, and a keys row. This holds what a popover shows
//! and how its focus and filter move; `views::popover` draws it and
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

/// What the popover's title row says about where a choice applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Read only, nothing to choose.
    ReadOnly,
    /// Each choice is written to the config as it is made.
    Saved,
    /// A question before something is done; `esc` keeps things as they are.
    Asks,
}

impl Scope {
    /// The words after the title.
    pub const fn words(self) -> &'static str {
        match self {
            Scope::ReadOnly => "read only",
            Scope::Saved => "saved in your config",
            Scope::Asks => "asks first",
        }
    }
}

/// What a row is and does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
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
pub struct Row {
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
    pub kind: Kind,
    /// Its words are an error and drawn in `err`.
    pub failing: bool,
}

impl Row {
    fn new(id: &str, label: &str, kind: Kind) -> Self {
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
        let row = Self::new(id, label, Kind::Choice { chosen });
        if chosen {
            row.value("in use")
        } else {
            row
        }
    }

    /// A row that opens elsewhere.
    pub fn link(id: &str, label: &str) -> Self {
        Self::new(id, label, Kind::Link)
    }

    /// A fact to read: its words are the value, after the label.
    pub fn fact(id: &str, label: &str, value: &str) -> Self {
        Self::new(id, label, Kind::Fact).describe(value)
    }

    /// A switch, `on` or off.
    pub fn toggle(id: &str, label: &str, on: bool) -> Self {
        Self::new(id, label, Kind::Toggle { on }).value(if on { "on" } else { "off" })
    }

    /// A row that cannot be chosen.
    pub fn locked(id: &str, label: &str) -> Self {
        Self::new(id, label, Kind::Locked)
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
        !matches!(self.kind, Kind::Locked)
    }

    /// Whether the filter keeps it: the words match its label, its
    /// description or its group, in any case.
    fn matches(&self, filter: &str) -> bool {
        if filter.is_empty() {
            return true;
        }
        let filter = filter.to_lowercase();
        [
            Some(self.label.as_str()),
            Some(self.describe.as_str()),
            self.group.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|field| field.to_lowercase().contains(&filter))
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

/// Whether a sheet has a filter. A builder chooses, since it is not a thing to
/// derive from a row count: only a list whose length is the user's data and can
/// grow without limit is `Open`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    /// Letters filter the list and the filter row is drawn.
    Open,
    /// No filter row; a letter jumps to the next row it starts.
    None,
}

/// A popover: its words, its rows, its filter and its focus.
#[derive(Clone, Debug)]
pub struct Sheet {
    pub title: String,
    pub scope: Scope,
    /// The link in the title row's corner (`Providers…`), if the popover has
    /// one: its label and the id it follows.
    pub corner: Option<(String, String)>,
    /// A line of guidance under the list, above the keys.
    pub note: Option<String>,
    /// What the list says when it has no rows.
    pub empty: String,
    /// Whether the sheet has a filter. Set by the builder, never derived from
    /// the rows: only a list whose length is the user's data has one.
    filterable: bool,
    rows: Vec<Row>,
    filter: String,
    /// The focused row's id, kept across a refresh of the rows.
    focus: Option<String>,
    /// The person moved the focus or typed: the rows no longer pull it back
    /// to the one in use.
    moved: bool,
    /// No row shows the focus until a key or the pointer picks one, as in a
    /// menu opened by a press (the Add menu): `↓` then lands on the first
    /// row, `↑` on the last, and `enter` does nothing.
    quiet: bool,
}

impl Sheet {
    pub fn new(title: &str, scope: Scope, filter: Filter, rows: Vec<Row>) -> Self {
        let mut sheet = Self {
            title: title.to_string(),
            scope,
            corner: None,
            note: None,
            empty: "nothing to choose".to_string(),
            filterable: matches!(filter, Filter::Open),
            rows,
            filter: String::new(),
            focus: None,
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
    pub fn shown_focus(&self) -> Option<&Row> {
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
    pub const fn filterable(&self) -> bool {
        self.filterable
    }

    /// Every row, filtered or not.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The rows the filter keeps, in order. The filter is matched trimmed,
    /// as the TUI's is: a space narrows only once a word follows it.
    pub fn visible(&self) -> Vec<&Row> {
        let filter = self.filter.trim();
        self.rows.iter().filter(|row| row.matches(filter)).collect()
    }

    /// The filter as typed.
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// The focused row, if the filter leaves any.
    pub fn focused(&self) -> Option<&Row> {
        let visible = self.visible();
        self.focus
            .as_deref()
            .and_then(|id| visible.iter().find(|row| row.id == id).copied())
            .or_else(|| visible.iter().find(|row| row.actionable()).copied())
            .or_else(|| visible.first().copied())
    }

    /// Put the focus on the row `id`, if the filter shows it.
    pub fn focus_on(&mut self, id: &str) {
        if self.visible().iter().any(|row| row.id == id) {
            self.focus = Some(id.to_string());
            self.moved = true;
        }
    }

    /// The focus starts on the row in use.
    fn focus_chosen(&mut self) {
        let chosen = self
            .rows
            .iter()
            .find(|row| matches!(row.kind, Kind::Choice { chosen: true }))
            .map(|row| row.id.clone());
        self.focus = chosen;
    }

    /// Replace the rows (a model list that arrived, a setting that moved):
    /// the focus and the filter stay where they were.
    pub fn set_rows(&mut self, rows: Vec<Row>) {
        self.rows = rows;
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
        if !self.filterable {
            self.jump_to(ch);
            return;
        }
        self.filter.push(ch);
        self.focus = None;
        self.moved = true;
    }

    /// A letter on a sheet without a filter: the focus goes to the next row
    /// that can be chosen whose label starts with it, in any case, wrapping
    /// past the end (and back to the focused row when it is the only one). A
    /// locked row is skipped; a letter nothing starts with leaves the focus
    /// where it is.
    fn jump_to(&mut self, ch: char) {
        let letter: String = ch.to_lowercase().collect();
        let visible = self.visible();
        let order: Vec<&Row> = visible
            .iter()
            .copied()
            .filter(|row| row.actionable())
            .collect();
        let after = self
            .focused()
            .and_then(|focused| order.iter().position(|row| row.id == focused.id))
            .map_or(0, |at| at + 1);
        let target = (0..order.len())
            .map(|step| order[(after + step) % order.len()])
            .find(|row| row.label.to_lowercase().starts_with(&letter))
            .map(|row| row.id.clone());
        if let Some(id) = target {
            self.focus = Some(id);
            self.moved = true;
        }
    }

    /// `backspace`: one character off the filter, if the sheet has one.
    pub fn backspace(&mut self) {
        if !self.filterable {
            return;
        }
        self.filter.pop();
        self.focus = None;
        self.moved = true;
    }

    /// `↑` (negative) or `↓` (positive): over the rows that can be chosen,
    /// stopping at the ends.
    pub fn move_focus(&mut self, by: isize) {
        let visible = self.visible();
        let order: Vec<&Row> = visible
            .iter()
            .copied()
            .filter(|row| row.actionable())
            .collect();
        if order.is_empty() {
            return;
        }
        // A quiet sheet's first key picks an end.
        if self.quiet && !self.moved {
            let end = if by < 0 { order.last() } else { order.first() };
            self.focus = end.map(|row| row.id.clone());
            self.moved = true;
            return;
        }
        let at = self
            .focused()
            .and_then(|focused| order.iter().position(|row| row.id == focused.id))
            .unwrap_or(0);
        let to = at
            .saturating_add_signed(by)
            .min(order.len().saturating_sub(1));
        self.focus = Some(order[to].id.clone());
        self.moved = true;
    }

    /// `enter`.
    pub fn enter(&self) -> Answer {
        let Some(row) = self.shown_focus() else {
            return Answer::None;
        };
        match &row.kind {
            Kind::Choice { .. } | Kind::Toggle { .. } => Answer::Choose { id: row.id.clone() },
            Kind::Link => Answer::Follow(row.id.clone()),
            Kind::Locked | Kind::Fact => Answer::None,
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
mod tests {
    use super::*;

    fn sheet() -> Sheet {
        Sheet::new(
            "Model",
            Scope::Saved,
            Filter::Open,
            vec![
                Row::choice("a", "qwen3-coder", false).in_group("OLLAMA"),
                Row::choice("b", "nemotron", true)
                    .describe("mlx_lm · 32k window")
                    .in_group("OPENAI"),
                Row::locked("c", "thinking").describe("no switch"),
                Row::link("d", "Provider")
                    .describe("No API key used")
                    .in_group("GROQ"),
                Row::choice("e", "gpt-oss", false).in_group("OPENAI"),
            ],
        )
    }

    /// The same rows on a sheet with no filter.
    fn plain() -> Sheet {
        Sheet::new("Mode", Scope::Saved, Filter::None, sheet().rows().to_vec())
    }

    #[test]
    fn the_focus_starts_on_the_row_in_use() {
        assert_eq!(sheet().focused().unwrap().id, "b");
        let none = Sheet::new(
            "X",
            Scope::Saved,
            Filter::None,
            vec![Row::choice("a", "a", false)],
        );
        assert_eq!(none.focused().unwrap().id, "a", "else the first row");
    }

    #[test]
    fn the_arrows_skip_a_locked_row_and_stop_at_the_ends() {
        let mut sheet = sheet();
        sheet.move_focus(1);
        assert_eq!(sheet.focused().unwrap().id, "d", "locked c is skipped");
        sheet.move_focus(1);
        sheet.move_focus(1);
        assert_eq!(sheet.focused().unwrap().id, "e", "stops at the last");
        sheet.move_focus(-10);
        assert_eq!(sheet.focused().unwrap().id, "a", "stops at the first");
    }

    #[test]
    fn letters_filter_by_label_description_or_group_in_any_case() {
        let mut sheet = sheet();
        for ch in "OPENAI".chars() {
            sheet.type_char(ch);
        }
        let ids: Vec<_> = sheet.visible().iter().map(|row| row.id.clone()).collect();
        assert_eq!(ids, ["b", "e"], "the group matches");
        assert_eq!(sheet.focused().unwrap().id, "b");
        sheet.backspace();
        sheet.type_char('x');
        assert!(sheet.visible().is_empty(), "OPENA + x matches nothing");
        assert!(sheet.focused().is_none());
        assert_eq!(sheet.enter(), Answer::None);
        let mut spaced = self::sheet();
        spaced.type_char('3');
        spaced.type_char(' ');
        spaced.type_char('c');
        assert!(spaced.visible().is_empty(), "a space is filter text");
        spaced.type_char('\u{7}');
        assert_eq!(spaced.filter(), "3 c", "a control char is not text");
    }

    #[test]
    fn a_space_at_the_end_of_the_filter_keeps_the_rows() {
        let mut sheet = sheet();
        for ch in "gpt ".chars() {
            sheet.type_char(ch);
        }
        let ids: Vec<_> = sheet.visible().iter().map(|row| row.id.clone()).collect();
        assert_eq!(ids, ["e"], "the filter is matched trimmed");
        assert_eq!(sheet.filter(), "gpt ", "and shown as typed");
    }

    #[test]
    fn a_sheet_without_a_filter_never_filters() {
        let mut sheet = plain();
        assert!(
            !sheet.filterable(),
            "a sheet is not filterable unless built so"
        );
        assert!(self::sheet().filterable());
        for ch in "gpt".chars() {
            sheet.type_char(ch);
        }
        assert_eq!(sheet.filter(), "", "letters never reach the filter");
        assert_eq!(sheet.visible().len(), 5, "and the list is whole");
        sheet.backspace();
        assert_eq!(sheet.filter(), "");
        assert_eq!(sheet.visible().len(), 5);
    }

    #[test]
    fn a_letter_jumps_to_the_next_row_it_starts_wrapping_and_skipping_locked() {
        let mut sheet = plain();
        assert_eq!(sheet.focused().unwrap().id, "b", "starts on the one in use");
        sheet.type_char('G');
        assert_eq!(sheet.focused().unwrap().id, "e", "gpt-oss, in any case");
        sheet.type_char('q');
        assert_eq!(sheet.focused().unwrap().id, "a", "wraps past the end");
        sheet.type_char('t');
        assert_eq!(
            sheet.focused().unwrap().id,
            "a",
            "thinking is locked and skipped; nothing else starts with t"
        );
        sheet.type_char('z');
        assert_eq!(sheet.focused().unwrap().id, "a", "no row: the focus stays");
        sheet.type_char('p');
        assert_eq!(sheet.focused().unwrap().id, "d");
        sheet.type_char('p');
        assert_eq!(
            sheet.focused().unwrap().id,
            "d",
            "alone, it stays on itself"
        );
        sheet.type_char(' ');
        sheet.type_char('\u{7}');
        assert_eq!(
            sheet.focused().unwrap().id,
            "d",
            "space and controls do not jump"
        );
        assert_eq!(sheet.enter(), Answer::Follow("d".into()));
    }

    #[test]
    fn a_letter_on_a_sheet_with_nothing_to_choose_moves_nothing() {
        let mut locked = Sheet::new(
            "Effort",
            Scope::Saved,
            Filter::None,
            vec![
                Row::locked("a", "thinking").describe("no switch"),
                Row::locked("b", "effort").describe("no levels"),
            ],
        );
        let before = locked.focused().map(|row| row.id.clone());
        for ch in "teq".chars() {
            locked.type_char(ch);
        }
        assert_eq!(locked.focused().map(|row| row.id.clone()), before);
        assert_eq!(locked.visible().len(), 2, "and the list is whole");
        assert_eq!(locked.enter(), Answer::None);

        let mut empty = Sheet::new("Status", Scope::ReadOnly, Filter::None, Vec::new());
        empty.type_char('s');
        empty.backspace();
        assert!(empty.focused().is_none());
        assert_eq!(empty.enter(), Answer::None);
    }

    #[test]
    fn repeating_a_letter_walks_the_rows_that_share_it() {
        let mut sheet = Sheet::new(
            "Profile",
            Scope::Saved,
            Filter::None,
            vec![
                Row::choice("a", "auto", true),
                Row::choice("b", "claude", false),
                Row::choice("c", "agents", false),
            ],
        );
        sheet.type_char('a');
        assert_eq!(sheet.focused().unwrap().id, "c");
        sheet.type_char('a');
        assert_eq!(sheet.focused().unwrap().id, "a");
        sheet.move_focus(1);
        assert_eq!(sheet.focused().unwrap().id, "b", "the arrows still move");
    }

    #[test]
    fn enter_chooses_a_choice_and_follows_a_link() {
        let mut sheet = sheet();
        assert_eq!(sheet.enter(), Answer::Choose { id: "b".into() });
        sheet.move_focus(1);
        assert_eq!(sheet.enter(), Answer::Follow("d".into()));
    }

    #[test]
    fn a_refresh_of_the_rows_keeps_the_focus_and_the_filter() {
        let mut sheet = sheet();
        sheet.type_char('p');
        sheet.move_focus(1);
        let rows = sheet.rows().to_vec();
        sheet.set_rows(rows);
        assert_eq!(sheet.filter(), "p");
        assert_eq!(sheet.focused().unwrap().id, "d");
    }

    #[test]
    fn the_detail_line_is_the_focused_rows() {
        let mut sheet = Sheet::new(
            "Mode",
            Scope::Saved,
            Filter::None,
            vec![
                Row::choice("a", "a", true).detail("about a"),
                Row::choice("b", "b", false),
            ],
        );
        assert_eq!(sheet.detail(), Some("about a"));
        sheet.move_focus(1);
        assert_eq!(sheet.detail(), None);
        let sheet = sheet.with_note("about all of them");
        assert_eq!(
            sheet.detail(),
            Some("about all of them"),
            "a row with no detail leaves the note"
        );
    }

    #[test]
    fn a_fact_is_read_and_a_toggle_is_flipped_with_enter() {
        let mut sheet = Sheet::new(
            "Status",
            Scope::ReadOnly,
            Filter::None,
            vec![
                Row::fact("a", "Git", "main"),
                Row::toggle("b", "skill", false),
            ],
        );
        assert_eq!(sheet.focused().unwrap().id, "a", "a fact has the cursor");
        assert_eq!(sheet.enter(), Answer::None, "nothing to do on it");
        sheet.move_focus(1);
        assert_eq!(sheet.enter(), Answer::Choose { id: "b".into() });
    }

    #[test]
    fn the_scope_says_where_a_choice_applies() {
        assert_eq!(Scope::Saved.words(), "saved in your config");
    }

    /// A quiet sheet shows no focus and `enter` does nothing until a key
    /// picks a row: `↓` the first, `↑` the last; the pointer's row too.
    #[test]
    fn a_quiet_sheet_shows_no_focus_until_one_is_picked() {
        let rows = || {
            vec![
                Row::choice("a", "Add files", false),
                Row::choice("b", "Add folder", false),
                Row::choice("c", "Plugins", false),
            ]
        };
        let quiet = || Sheet::new("Add", Scope::Saved, Filter::None, rows()).quiet();
        let mut sheet = quiet();
        assert!(sheet.shown_focus().is_none());
        assert_eq!(sheet.enter(), Answer::None);
        sheet.move_focus(1);
        assert_eq!(sheet.shown_focus().map(|row| row.id.as_str()), Some("a"));
        let mut sheet = quiet();
        sheet.move_focus(-1);
        assert_eq!(sheet.shown_focus().map(|row| row.id.as_str()), Some("c"));
        let mut sheet = quiet();
        sheet.focus_on("b");
        assert_eq!(sheet.enter(), Answer::Choose { id: "b".into() });
        // A sheet that is not quiet shows its first row at once, as before.
        let loud = Sheet::new("Add", Scope::Saved, Filter::None, rows());
        assert_eq!(loud.shown_focus().map(|row| row.id.as_str()), Some("a"));
    }
}
