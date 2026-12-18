//! The sheet (design spec §9.12): the one component for every setting,
//! picker and list. A title row that states the scope, optional tabs, an
//! optional filter, rows of six kinds (optionally grouped), a detail line
//! for the focused row and a hint row drawn from its keymap. It keeps the
//! focused row on screen, edits a value in its one field editor, and asks
//! before a destructive action runs.
//!
//! The sheet holds only what the user is doing (focus, filter, the field
//! being edited, the question being asked). Its owner builds the rows and
//! answers the [`SheetEvent`] each key produces ([`SheetOwner`]); a
//! sub-screen is a sheet of its own, whose `esc` goes back
//! ([`Sheet::going_back`]).

use std::sync::Arc;

use agent::Config;
use crossterm::event::KeyEvent;

use ratatui::layout::Rect;

use crate::keymap::{Binding, Keymap};
use crate::panels::PanelAction;
use crate::runtime::terminal::Frame;
use agent::config_writer::ConfigWriter;
use agent::field::TextField;
use agent::sheet::{Filtering, List};

mod activity;
mod heading;
mod list_page;
mod row;
mod row_cells;
mod sheet_rows;
pub(crate) use activity::KEYS;
#[cfg(test)]
pub(crate) use activity::{field_keymap, secret_field_keymap};
use activity::{SheetActivity, LOAD, RUN};
use heading::Heading;
pub(crate) use heading::Scope;
pub(crate) use row::{Row, RowKind};
pub(crate) use row_cells::MAX_LABEL;
#[cfg(test)]
mod tests;

/// The most list rows a sheet asks for; longer lists scroll.
const MAX_LIST_ROWS: usize = 12;

/// The share of the screen's rows a sheet takes at most, in percent
/// (§9.12's layout rule; not a context-budget threshold).
const SCREEN_SHARE_PERCENT: u32 = 60;

/// The list rows a sheet keeps on a short screen: when its share of the
/// screen cannot hold them beside its other parts, it takes the whole live
/// area instead (§9.12); and while its list cannot show them, it gives up
/// its blank rows and its rule first (§7).
const SHORT_LIST_ROWS: usize = 5;

/// A sheet's share of a screen of `screen` rows: [`SCREEN_SHARE_PERCENT`].
fn share_of(screen: u16) -> u16 {
    u16::try_from(u32::from(screen) * SCREEN_SHARE_PERCENT / 100).unwrap_or(u16::MAX)
}

/// What a key did that the sheet's owner must answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SheetEvent {
    /// Nothing for the owner: the sheet moved, filtered or changed step.
    None,
    Close,
    /// Enter on a choice.
    Choose(String),
    /// Enter on a toggle.
    Toggle(String),
    /// Enter on a [dormant](Row::dormant) toggle or value: nothing was
    /// changed, and the owner says why.
    Dormant(String),
    /// Enter on a link.
    Open(String),
    /// Enter on an action; a destructive one after its question.
    Run(String),
    /// `ctrl+d` on a row, after its question.
    Delete(String),
    /// `esc` in a sub-screen: back to its list.
    Back,
    /// Enter in the field editor: the row's new text.
    Save {
        row: String,
        value: String,
    },
    /// `←` `→` moved to the tab at this index.
    Tab(usize),
    /// `ctrl+e`: edit the details of what the sheet lists (the model
    /// sheet's provider), or of the focused row (a web search provider).
    Details,
    /// `tab` on a [completing](Row::completing) row.
    Complete(String),
}

/// A group heading, a row, or the blank row between groups, as the list
/// draws them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item<'a> {
    Group(&'a str),
    Row(&'a Row),
    /// One blank row: between groups, and above a destructive action that
    /// follows other rows (§9.12's rhythm).
    Gap,
}

pub(crate) struct Sheet {
    /// The title row and the tab row: what the sheet is and where it sits.
    heading: Heading,
    /// The rows, the filter (off for a sheet without one, the owner's for
    /// one it filters) and the focused row's id; the first focusable row
    /// shown when it is gone.
    list: List<Row>,
    /// The detail line when the focused row has none.
    note: String,
    /// What the list says when it has no rows at all, and whether that is a
    /// failure (drawn in `err`).
    empty: (String, bool),
    /// Offers `ctrl+e` ([`SheetEvent::Details`]) whatever row is focused;
    /// without it, only on a row [editing its details](Row::editing_details).
    details: bool,
    /// Value rows show their value and never edit it.
    read_only: bool,
    /// A write the owner started is running: no row answers `enter` (and no
    /// row is offered for deletion or saving) until it ends, so the hint row
    /// offers only moving and leaving.
    busy: bool,
    /// Offers `ctrl+d` on rows other than destructive actions.
    deletes: bool,
    /// What `enter` on an action row that is not destructive says it does.
    runs: Binding,
    /// A sub-screen: `esc` goes back to its list instead of closing.
    back: bool,
    step: SheetActivity,
}

/// A secret field's text never reaches a log or a test's snapshot.
impl std::fmt::Debug for Sheet {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let step = match &self.step {
            SheetActivity::Editing {
                row,
                field,
                revealed,
            } if self.is_secret(row) && !field.is_empty() => SheetActivity::Editing {
                row: row.clone(),
                field: TextField::new("<redacted>"),
                revealed: *revealed,
            },
            step => step.clone(),
        };
        formatter
            .debug_struct("Sheet")
            .field("title", &self.heading.title)
            .field("scope", &self.heading.scope)
            .field("home", &self.heading.home)
            .field("trail_tab", &self.heading.trail_tab)
            .field("beneath", &self.heading.beneath)
            .field("trail", &self.heading.trail)
            .field("tabs", &self.heading.tabs)
            .field("tab", &self.heading.tab)
            .field("filter", &self.filter_field())
            .field("rows", &self.list.rows())
            .field("focus", &self.list.focus_name())
            .field("note", &self.note)
            .field("empty", &self.empty)
            .field("details", &self.details)
            .field("read_only", &self.read_only)
            .field("busy", &self.busy)
            .field("deletes", &self.deletes)
            .field("runs", &self.runs.action)
            .field("back", &self.back)
            .field("untitled", &self.heading.untitled)
            .field(
                "owner_filters",
                &(self.list.filtering() == Filtering::Owner),
            )
            .field("step", &step)
            .finish()
    }
}

impl Sheet {
    /// A sheet with a filter, focused on its chosen option if it has one.
    pub(crate) fn new(title: &str, scope: Scope, rows: Vec<Row>) -> Self {
        let mut list = List::new(rows, Filtering::Words);
        let focus = list
            .chosen()
            .or_else(|| list.cursor_rows().first().copied())
            .map(|row| row.id.clone());
        list.name_focus(focus.as_deref());
        Self {
            heading: Heading {
                title: title.to_string(),
                scope,
                home: crate::format::lulu_home_label(),
                trail_tab: None,
                beneath: Vec::new(),
                trail: Vec::new(),
                tabs: Vec::new(),
                tab: 0,
                untitled: false,
            },
            list,
            note: String::new(),
            empty: ("nothing to show".to_string(), false),
            details: false,
            read_only: false,
            busy: false,
            deletes: false,
            runs: RUN,
            back: false,
            step: SheetActivity::List,
        }
    }

    /// The owner filters the rows by [`Self::filter_text`] and hands the
    /// sheet those it keeps, in its order; the sheet filters none out.
    pub(crate) fn filtered_by_owner(mut self) -> Self {
        self.list.set_filtering(Filtering::Owner);
        self
    }

    /// What is typed in the filter; empty for a sheet without one.
    pub(crate) fn filter_text(&self) -> &str {
        self.list.filter().text()
    }

    /// The filter, `None` for a sheet without one.
    fn filter_field(&self) -> Option<&TextField> {
        self.has_filter().then_some(self.list.filter())
    }

    /// What is typed in the filter, `None` for a sheet without one.
    #[cfg(test)]
    fn filter(&self) -> Option<&str> {
        self.filter_field().map(TextField::text)
    }

    /// Whether the sheet has a filter: letters type into it.
    fn has_filter(&self) -> bool {
        self.list.filtering() != Filtering::Off
    }

    /// Without a filter: letters do nothing.
    pub(crate) fn without_filter(mut self) -> Self {
        self.list.set_filtering(Filtering::Off);
        self
    }

    /// Offer `ctrl+e edit provider` on the list, whatever row is focused.
    pub(crate) fn editing_provider(mut self) -> Self {
        self.details = true;
        self
    }

    /// The detail line for rows without their own.
    pub(crate) fn with_note(mut self, note: &str) -> Self {
        self.note = note.to_string();
        self
    }

    /// What the list says while it has no rows (`nothing to show` until
    /// set): that it is loading, or, `failed`, why it failed.
    pub(crate) fn set_empty(&mut self, words: &str, failed: bool) {
        self.empty = (words.to_string(), failed);
    }

    #[cfg(test)]
    pub(crate) fn empty(&self) -> (&str, bool) {
        (&self.empty.0, self.empty.1)
    }

    /// Value rows are facts: `enter` edits none of them.
    pub(crate) fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    /// A write the owner started is running (`true`) or has ended: while it runs
    /// the keymap offers no row action.
    pub(crate) fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
    }

    /// Offer `ctrl+d delete` on every row but a destructive action, behind
    /// a question.
    pub(crate) fn deleting(mut self) -> Self {
        self.deletes = true;
        self
    }

    /// `enter` on an action row that is not destructive says `load` (a
    /// session), not `run`. It still answers [`SheetEvent::Run`].
    pub(crate) fn loading(mut self) -> Self {
        self.runs = LOAD;
        self
    }

    /// A sub-screen: `esc` goes back to the list it opened from.
    pub(crate) fn going_back(mut self) -> Self {
        self.set_going_back();
        self
    }

    /// Make this sheet a sub-screen: a list opened from another sheet's row.
    pub(crate) fn set_going_back(&mut self) {
        self.back = true;
    }

    /// Whether this sheet is a sub-screen, whose `esc` goes back.
    pub(crate) const fn goes_back(&self) -> bool {
        self.back
    }

    /// Whether row `id` holds a secret.
    fn is_secret(&self, id: &str) -> bool {
        self.list
            .rows()
            .iter()
            .any(|row| row.id == id && row.secret)
    }

    /// New rows, as the owner sees them now. The focus stays on its row
    /// while that row is there.
    pub(crate) fn set_rows(&mut self, rows: Vec<Row>) {
        self.list.set_rows(rows);
        self.list.pin_focus();
    }

    /// Every row the owner handed over, filtered or not.
    pub(crate) fn rows(&self) -> &[Row] {
        self.list.rows()
    }

    /// The row the open question is about, if one is being asked.
    pub(crate) fn asked(&self) -> Option<&str> {
        match &self.step {
            SheetActivity::Confirming { row, .. } => Some(row),
            _ => None,
        }
    }

    /// Drop the open question without answering it (the owner refuses instead).
    pub(crate) fn drop_question(&mut self) {
        if matches!(self.step, SheetActivity::Confirming { .. }) {
            self.step = SheetActivity::List;
        }
    }

    /// Focus the row `id`, if the filter shows it.
    pub(crate) fn set_focus(&mut self, id: &str) {
        self.list.name_focus(Some(id));
        self.list.pin_focus();
    }

    /// The focused row: the one focus names while the filter shows it, else
    /// the first focusable row shown.
    pub(crate) fn focused(&self) -> Option<&Row> {
        self.list.focused()
    }

    /// The rows the filter keeps, in order.
    fn shown(&self) -> Vec<&Row> {
        self.list.shown()
    }

    /// `rows` with a heading before each change of group and, with `gaps`,
    /// one blank row before each change of group and before a destructive
    /// action that follows other rows (the form mockup sets `Delete this
    /// server` apart). A short sheet draws them without `gaps` (§7).
    fn items<'a>(rows: impl IntoIterator<Item = &'a Row>, gaps: bool) -> Vec<Item<'a>> {
        let destructive = |row: &Row| row.kind == RowKind::Action { destructive: true };
        let mut items = Vec::new();
        let mut group: Option<&str> = None;
        let mut previous: Option<&Row> = None;
        for row in rows {
            let regroups = row.group.as_deref() != group;
            let set_apart = (destructive(row) || row.apart)
                && previous.is_some_and(|before| !destructive(before));
            if gaps && previous.is_some() && (regroups || set_apart) {
                items.push(Item::Gap);
            }
            if regroups {
                group = row.group.as_deref();
                if let Some(name) = group {
                    items.push(Item::Group(name));
                }
            }
            items.push(Item::Row(row));
            previous = Some(row);
        }
        items
    }

    /// Whether the sheet has a detail line: a note, a row with a detail, or
    /// a question it may ask there. Without one (the file picker) the list
    /// is followed by the hint row alone.
    fn has_detail(&self) -> bool {
        !self.note.is_empty()
            || self.deletes
            || matches!(self.step, SheetActivity::Confirming { .. })
            || self.list.rows().iter().any(|row| {
                !row.detail.is_empty() || row.kind == RowKind::Action { destructive: true }
            })
    }

    /// All the rows this sheet asks for below the input, whatever the
    /// screen: its list at most [`MAX_LIST_ROWS`] long.
    pub(crate) fn height(&self) -> u16 {
        self.height_with_list(MAX_LIST_ROWS)
    }

    /// The rows this sheet asks for on a screen of `screen_rows` (§9.12): at
    /// most [`SCREEN_SHARE_PERCENT`] of it. On a short screen, where that
    /// share cannot hold every part of the sheet and [`SHORT_LIST_ROWS`] of
    /// its list, it asks for all of its rows instead, and the live area gives
    /// it what it has (`tui::chrome::ChromeLayout::heights_within`). `None`: no
    /// screen is known, so no share applies.
    pub(crate) fn height_on(&self, screen_rows: Option<u16>) -> u16 {
        let whole = self.height();
        match screen_rows {
            Some(screen) if !self.is_short_on(screen_rows) => whole.min(share_of(screen)),
            _ => whole,
        }
    }

    /// Whether a screen of `screen_rows` is short for this sheet (§7): its
    /// share cannot hold [`short_height`](Self::short_height). `None`: no
    /// screen is known, so it is not.
    fn is_short_on(&self, screen_rows: Option<u16>) -> bool {
        screen_rows.is_some_and(|screen| share_of(screen) < self.short_height())
    }

    /// The rows a sheet needs beside its share before the screen is short
    /// for it: its borders, its title and the blank row under it (unless
    /// [untitled](Self::untitled)), tabs, filter, [`SHORT_LIST_ROWS`] of its
    /// list, the detail line and the hint row. Its other blank rows and the
    /// rule are the first things it gives up (§7), so they count for none.
    fn short_height(&self) -> u16 {
        let list = Self::items(self.list.rows(), false)
            .len()
            .clamp(1, SHORT_LIST_ROWS);
        let title = if self.heading.untitled { 0 } else { 2 };
        let optional = usize::from(!self.heading.tabs.is_empty())
            + usize::from(self.has_filter())
            + usize::from(self.has_detail());
        u16::try_from(2 + title + optional + list + 1).unwrap_or(u16::MAX)
    }

    /// The rows this sheet keeps on a screen of `screen_rows` before the
    /// live area's other parts give up theirs (§7): on a short screen all it
    /// asks for, so it takes the whole live area; otherwise, capped at its
    /// share, what it needs to be used ([`least_height`](Self::least_height)).
    pub(crate) fn least_height_on(&self, screen_rows: Option<u16>) -> u16 {
        if self.is_short_on(screen_rows) {
            self.height()
        } else {
            self.least_height()
        }
    }

    /// The rows this sheet needs to be used: its borders, the filter (which
    /// holds the cursor), one row of its list, its question while it asks,
    /// and the hint row.
    pub(crate) fn least_height(&self) -> u16 {
        let asking = matches!(self.step, SheetActivity::Confirming { .. });
        let rows = 2 + usize::from(self.has_filter()) + 1 + usize::from(asking) + 1;
        u16::try_from(rows).unwrap_or(u16::MAX)
    }

    /// The sheet's rows with its list at most `list_rows` long, in §9.12's
    /// rhythm: its borders and every part of it
    /// ([`parts`](sheet_rows::Part::of), blank rows and the rule included), the list
    /// (its blank rows between groups counted, at least one row) in its
    /// place.
    fn height_with_list(&self, list_rows: usize) -> u16 {
        let list = Self::items(self.list.rows(), true)
            .len()
            .clamp(1, list_rows);
        let others = sheet_rows::Part::of(self).len() - 1;
        u16::try_from(2 + others + list).unwrap_or(u16::MAX)
    }

    /// Draw into `area`; the border is `hint` while the sheet
    /// `has_keyboard`, else `line`.
    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, has_keyboard: bool) {
        self.render_with(frame, area, &self.keymap(), has_keyboard);
    }

    /// Draw with the hint row of `keymap`: the keys of the context that has
    /// the keyboard, for a sheet that shows a list the input still types
    /// into (the `/` palette, the file picker).
    pub(crate) fn render_with(
        &self,
        frame: &mut Frame,
        area: Rect,
        keymap: &Keymap,
        has_keyboard: bool,
    ) {
        sheet_rows::Drawing {
            sheet: self,
            has_keyboard,
        }
        .draw(frame, area, keymap);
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

    /// Read again what the rows show and the sheet does not change itself:
    /// the config the App changed (a model swapped in), a model list that
    /// came in, a server that connected. The run loop calls it (through
    /// `ActivePanel::refresh`) before sizing, drawing and every key, so none
    /// of them acts on stale rows.
    fn refresh(&mut self, _cfg: &Config, _global_cfg: &Config) {}

    /// A key write the sheet's form started (`PanelAction::WriteKey`) ended as
    /// `settled` says; `cfg` is the config after it. The form stops saying
    /// `saving…`, and a creation that went through closes it.
    fn key_write_settled(&mut self, _settled: &crate::panels::providers::KeyJobEnd, _cfg: &Config) {
    }

    /// Hand `key` to the sheet and answer what it did.
    fn take_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let event = self.sheet_mut().apply_key(key);
        if event == SheetEvent::None {
            if let Some(refusal) = self.refuse_question(global_cfg) {
                return refusal;
            }
        }
        self.answer(event, cfg, global_cfg, writer)
    }

    /// A key just opened a question the owner would rather refuse than ask:
    /// drop the question and say why. Nothing by default.
    fn refuse_question(&mut self, _global_cfg: &Config) -> Option<PanelAction> {
        None
    }
}
