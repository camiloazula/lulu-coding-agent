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
use crossterm::event::{KeyCode, KeyEvent};

use crate::keymap::{Action, Binding, Key, Keymap, Typing};
use crate::panels::PanelAction;
use agent::config_writer::ConfigWriter;
use agent::field::{FieldEdit, TextField};
use agent::sheet::{Filtering, List, ListRow};

mod sheet_rows;
pub(crate) use sheet_rows::MAX_LABEL;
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

/// Where a sheet's changes go, stated on its title row (§8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// The user-global config file.
    Saved,
    /// The user-global config file, with the secrets it points at kept in the
    /// OS keyring (the sheets that list or edit providers).
    SavedWithKeys,
    /// The saved sessions (`StorageDirs::sessions` under `lulu_home`).
    Sessions,
    /// Nothing: the sheet shows what is, or runs a command (§10's
    /// read-only sheets).
    ReadOnly,
    /// What a picker lists from: the file picker's workspace (§9.14).
    Folder(String),
    /// No words beside the title: the `/` palette (§9.13), titled after
    /// the group it lists first.
    Unnamed,
}

impl Scope {
    /// The words on a title row. `home` is the Lulu home as the UI names it
    /// (`~/.lulu` by default, else wherever it was put).
    pub(crate) fn words(&self, home: &str) -> String {
        match self {
            Scope::Saved => agent::present::saved_scope(home, false),
            Scope::SavedWithKeys => agent::present::saved_scope(home, true),
            Scope::Sessions => format!("saved in {home}/sessions"),
            Scope::ReadOnly => "read-only".to_string(),
            Scope::Folder(folder) => format!("in {folder}"),
            Scope::Unnamed => String::new(),
        }
    }
}

/// The six row kinds (§9.12), each with one rendering and one key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RowKind {
    /// One of a choose-one list: `●` chosen, `○` the others; enter chooses.
    Choice { chosen: bool },
    /// `on` / `off`; enter turns it on or off.
    Toggle { on: bool },
    /// A value, or its §8 empty word (`unset`); enter edits it inline,
    /// except in a [read-only](Sheet::read_only) sheet.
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

/// What the sheet asks before a row is deleted or run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Asked {
    /// What the question asks before the row is deleted or run; its label
    /// when empty.
    pub(crate) words: String,
    /// What is still true after the action the question asks about, said beside
    /// it in `muted` (instead of the row's label); empty for nothing.
    pub(crate) consequence: String,
}

/// How a row's label is drawn beyond its words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LabelMarks {
    /// The label's characters (by index) a query matched: drawn bold, as
    /// the palette and the file picker show what was typed (§9.13).
    pub(crate) hits: Vec<usize>,
    /// How many of the label's first characters are drawn in `muted`: the
    /// folder a path sits in (§9.14).
    pub(crate) lead: usize,
}

/// The keys a row offers or withholds beyond its kind's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RowKeys {
    /// An action row `tab` completes into the input (a command).
    pub(crate) completes: bool,
    /// An action row whose `enter` loads (a session) rather than runs.
    pub(crate) loads: bool,
    /// `ctrl+e` edits this row's details ([`SheetEvent::Details`]).
    pub(crate) edits_details: bool,
    /// A [deleting](Sheet::deleting) sheet does not offer `ctrl+d` on it.
    pub(crate) undeletable: bool,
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
    /// A secret value: its field is masked, and never shown in `Debug`.
    pub(crate) secret: bool,
    /// What the row stands for failed: its value is in `err`.
    pub(crate) failed: bool,
    /// The unit after a value row's value (`seconds`), in `hint`; never
    /// part of the field's text.
    pub(crate) unit: String,
    /// What the sheet asks before the row is deleted or run.
    pub(crate) question: Asked,
    /// How the label is drawn beyond its words.
    pub(crate) marks: LabelMarks,
    /// The keys the row offers or withholds beyond its kind's.
    pub(crate) keys: RowKeys,
    /// What a choice row's value column says about its option (a web
    /// search provider's key state), in `hint`.
    pub(crate) aside: String,
    /// Its value is a fact of lesser weight, drawn in `hint` (`no API key`).
    pub(crate) quiet: bool,
    /// Set apart from the rows before it by a blank row, as a destructive
    /// action is (the Providers list's `Add provider`).
    pub(crate) apart: bool,
    /// Words the filter also finds the row by (the plugin a hook line is
    /// under), though they are not drawn.
    pub(crate) keywords: String,
    /// A note the page states under a heading: drawn like a value row, and
    /// the cursor skips it as it skips a locked one.
    pub(crate) inert: bool,
    /// A fact among rows that act: the cursor stops on it (so the list
    /// scrolls to it and its description shows), and `enter` edits nothing.
    pub(crate) fixed: bool,
    /// The row's value is saved and has no effect now (a sandbox switch
    /// while the sandbox is off): drawn dimmed, and `enter` changes nothing
    /// but answers [`SheetEvent::Dormant`].
    pub(crate) dormant: bool,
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
            secret: false,
            failed: false,
            unit: String::new(),
            question: Asked::default(),
            marks: LabelMarks::default(),
            keys: RowKeys::default(),
            aside: String::new(),
            quiet: false,
            apart: false,
            keywords: String::new(),
            inert: false,
            fixed: false,
            dormant: false,
        }
    }

    /// A fact whose value column holds `tag` in `hint` (a picker's
    /// `folder`); nothing edits it.
    pub(crate) fn tagged(id: &str, label: &str, tag: &str) -> Self {
        Self::new(
            id,
            label,
            RowKind::Value {
                value: None,
                unset: tag.to_string(),
            },
        )
    }

    /// Draw the label's characters at `hits` bold.
    pub(crate) fn matched(mut self, hits: Vec<usize>) -> Self {
        self.marks.hits = hits;
        self
    }

    /// Draw the label's first `chars` characters in `muted`.
    pub(crate) fn muted_lead(mut self, chars: usize) -> Self {
        self.marks.lead = chars;
        self
    }

    /// `tab` completes this action row into the input.
    pub(crate) fn completing(mut self) -> Self {
        self.keys.completes = true;
        self
    }

    /// `enter` on this action row says `load`.
    pub(crate) fn loading(mut self) -> Self {
        self.keys.loads = true;
        self
    }

    /// What this choice row's value column says about its option.
    pub(crate) fn aside(mut self, words: &str) -> Self {
        self.aside = words.to_string();
        self
    }

    /// `ctrl+e` on this row edits its details (a provider's settings).
    pub(crate) fn editing_details(mut self) -> Self {
        self.keys.edits_details = true;
        self
    }

    /// The row's value as words, as the palette lists a setting with it: a
    /// toggle's `on`/`off`, a value or its empty word, a link's value, the
    /// chosen option's `in use` and a choice's [aside](Self::aside),
    /// `locked`; nothing for an action.
    pub(crate) fn value_words(&self) -> String {
        match &self.kind {
            RowKind::Choice { chosen: true } if self.aside.is_empty() => "in use".to_string(),
            RowKind::Choice { chosen: true } => {
                format!("in use{}{}", crate::format::FACT_SEPARATOR, self.aside)
            }
            RowKind::Choice { chosen: false } => self.aside.clone(),
            RowKind::Action { .. } => String::new(),
            RowKind::Toggle { on } => if *on { "on" } else { "off" }.to_string(),
            RowKind::Value { value, unset } => value.clone().unwrap_or_else(|| unset.clone()),
            RowKind::Link { value } => value.clone(),
            RowKind::Locked => "locked".to_string(),
        }
    }

    pub(crate) fn choice(id: &str, label: &str, chosen: bool) -> Self {
        Self::new(id, label, RowKind::Choice { chosen })
    }

    pub(crate) fn toggle(id: &str, label: &str, on: bool) -> Self {
        Self::new(id, label, RowKind::Toggle { on })
    }

    /// A value row; `unset` is what it shows without a value of its own.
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

    /// A fact in a [read-only](Sheet::read_only) sheet: a value row with
    /// `value` on the right, or nothing there.
    pub(crate) fn fact(id: &str, label: &str, value: Option<&str>) -> Self {
        Self::new(
            id,
            label,
            RowKind::Value {
                value: value.map(str::to_string),
                unset: String::new(),
            },
        )
    }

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
    pub(crate) fn action(id: &str, label: &str, destructive: bool) -> Self {
        Self::new(id, label, RowKind::Action { destructive })
    }

    pub(crate) fn locked(id: &str, label: &str) -> Self {
        Self::new(id, label, RowKind::Locked)
    }

    /// Mask the field while this row's value is edited.
    pub(crate) fn secret(mut self) -> Self {
        self.secret = true;
        self
    }

    /// Its value is a fact of lesser weight: drawn in `hint`.
    pub(crate) fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// No `ctrl+d` on this row, in a sheet that deletes its others.
    pub(crate) fn undeletable(mut self) -> Self {
        self.keys.undeletable = true;
        self
    }

    /// Set this row apart from the ones before it by a blank row.
    pub(crate) fn set_apart(mut self) -> Self {
        self.apart = true;
        self
    }

    /// Its value is a failure (an MCP server's error): drawn in `err`.
    pub(crate) fn failing(mut self) -> Self {
        self.failed = true;
        self
    }

    /// The unit its value is in, shown after the value and after the field.
    pub(crate) fn unit(mut self, unit: &str) -> Self {
        self.unit = unit.to_string();
        self
    }

    /// What the question asks before this row is deleted or run.
    pub(crate) fn asking(mut self, question: &str) -> Self {
        self.question.words = question.to_string();
        self
    }

    /// What stays true after the action is confirmed: shown beside the question.
    pub(crate) fn noting(mut self, consequence: &str) -> Self {
        self.question.consequence = consequence.to_string();
        self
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

    /// Let the filter find the row by `words` too.
    pub(crate) fn keyed(mut self, words: &str) -> Self {
        self.keywords = words.to_string();
        self
    }

    /// Skipped by the cursor: nothing is done with the row.
    pub(crate) const fn inert(mut self) -> Self {
        self.inert = true;
        self
    }

    /// A fact the cursor stops on and `enter` does nothing with, in a sheet
    /// whose other value rows edit.
    pub(crate) const fn fixed(mut self) -> Self {
        self.fixed = true;
        self
    }

    /// Its value has no effect now: dimmed, and not changed by `enter`.
    pub(crate) const fn dormant(mut self, dormant: bool) -> Self {
        self.dormant = dormant;
        self
    }

    const fn focusable(&self) -> bool {
        !self.inert && !matches!(self.kind, RowKind::Locked)
    }

    /// The question asked before the row is deleted or run.
    fn question(&self) -> &str {
        if self.question.words.is_empty() {
            &self.label
        } else {
            &self.question.words
        }
    }
}

/// The filter finds a row by its label, description, keywords and group;
/// `↑` `↓` stop on a focusable row; a chosen choice is the option in use.
impl ListRow for Row {
    fn id(&self) -> &str {
        &self.id
    }

    fn filter_words(&self) -> Vec<&str> {
        vec![
            self.label.as_str(),
            self.description.as_str(),
            self.keywords.as_str(),
            self.group.as_deref().unwrap_or_default(),
        ]
    }

    fn takes_cursor(&self) -> bool {
        self.focusable()
    }

    fn is_chosen(&self) -> bool {
        self.kind == RowKind::Choice { chosen: true }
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

/// What the sheet is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
enum SheetActivity {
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
    title: String,
    scope: Scope,
    /// The Lulu home as scope words name it (`~/.lulu` by default).
    home: String,
    /// The tab named in the trail instead of the one the sheet sits on (a
    /// provider's form opened from the Model tab is still `Providers`).
    trail_tab: Option<String>,
    /// Further sheets this one sits under, below the settings sheet's own
    /// `Settings › <tab>` (a provider's name above its engine picker).
    beneath: Vec<String>,
    /// The titles of the sheets this one sits under (`Settings`, a tab),
    /// drawn before its own title as a trail.
    trail: Vec<String>,
    tabs: Vec<String>,
    tab: usize,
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
    /// No title row (nor the gap under it): the palette (§9.13).
    untitled: bool,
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
            .field("title", &self.title)
            .field("scope", &self.scope)
            .field("home", &self.home)
            .field("trail_tab", &self.trail_tab)
            .field("beneath", &self.beneath)
            .field("trail", &self.trail)
            .field("tabs", &self.tabs)
            .field("tab", &self.tab)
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
            .field("untitled", &self.untitled)
            .field(
                "owner_filters",
                &(self.list.filtering() == Filtering::Owner),
            )
            .field("step", &step)
            .finish()
    }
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
const RUN: Binding = Binding::new(&[Key::ENTER], Action::Run);
const LOAD: Binding = Binding::new(&[Key::ENTER], Action::Load);
const ASK: Binding = Binding::new(&[Key::ENTER], Action::Delete);
const DELETE: Binding = Binding::new(const { &[Key::ctrl('d')] }, Action::Delete);
const CLOSE: Binding = Binding::new(&[Key::ESC], Action::Close);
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
    /// A sheet with a filter, focused on its chosen option if it has one.
    pub(crate) fn new(title: &str, scope: Scope, rows: Vec<Row>) -> Self {
        let mut list = List::new(rows, Filtering::Words);
        let focus = list
            .chosen()
            .or_else(|| list.cursor_rows().first().copied())
            .map(|row| row.id.clone());
        list.name_focus(focus.as_deref());
        Self {
            title: title.to_string(),
            scope,
            home: crate::format::lulu_home_label(),
            trail_tab: None,
            beneath: Vec::new(),
            trail: Vec::new(),
            tabs: Vec::new(),
            tab: 0,
            list,
            note: String::new(),
            empty: ("nothing to show".to_string(), false),
            details: false,
            read_only: false,
            busy: false,
            deletes: false,
            runs: RUN,
            back: false,
            untitled: false,
            step: SheetActivity::List,
        }
    }

    /// Without the title row and its gap (the palette, §9.13).
    pub(crate) fn untitled(mut self) -> Self {
        self.untitled = true;
        self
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

    /// Tabs across the top, `active` selected; `←` `→` switch them.
    #[cfg(test)]
    pub(crate) fn with_tabs(mut self, tabs: &[&str], active: usize) -> Self {
        self.set_tabs(tabs, active);
        self
    }

    /// New tabs across the top, `active` selected.
    pub(crate) fn set_tabs(&mut self, tabs: &[&str], active: usize) {
        self.tabs = tabs.iter().map(|tab| (*tab).to_string()).collect();
        self.tab = active.min(self.tabs.len().saturating_sub(1));
    }

    /// A new title (a page of a sheet with tabs takes the sheet's).
    pub(crate) fn set_title(&mut self, title: &str) {
        self.title = title.to_string();
    }

    /// Name the sheets this sub-screen sits under after the settings sheet's
    /// own (`Settings › Providers › Groq › Engine`: `["Groq"]`).
    pub(crate) fn beneath(mut self, titles: &[&str]) -> Self {
        self.beneath = titles.iter().map(|title| (*title).to_string()).collect();
        self
    }

    /// Name the Lulu home in the scope words (an injected value: a test shows
    /// the words for a home that is not `~/.lulu` without moving the process's).
    #[cfg(test)]
    pub(crate) fn with_home_label(mut self, home: &str) -> Self {
        self.home = home.to_string();
        self
    }

    /// Name `tab` in the trail instead of the tab the sheet is on.
    pub(crate) fn under_tab(mut self, tab: super::SettingsTab) -> Self {
        self.trail_tab = Some(tab.name().to_string());
        self
    }

    /// The tab the trail names, when it is not the one the sheet is on.
    pub(crate) fn trail_tab(&self) -> Option<&str> {
        self.trail_tab.as_deref()
    }

    /// The sheets this one sits under below the settings sheet's own.
    pub(crate) fn beneath_titles(&self) -> &[String] {
        &self.beneath
    }

    /// The sheets this one sits under, drawn before its title:
    /// `Settings  ›  Integrations  ›  MCP server github`.
    pub(crate) fn set_trail(&mut self, trail: &[&str]) {
        self.trail = trail.iter().map(|title| (*title).to_string()).collect();
    }

    #[cfg(test)]
    pub(crate) fn trail(&self) -> &[String] {
        &self.trail
    }

    #[cfg(test)]
    pub(crate) fn tabs(&self) -> (&[String], usize) {
        (&self.tabs, self.tab)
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

    #[cfg(test)]
    pub(crate) fn title(&self) -> &str {
        &self.title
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
        let title = if self.untitled { 0 } else { 2 };
        let optional = usize::from(!self.tabs.is_empty())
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
    /// ([`parts`](Self::parts), blank rows and the rule included), the list
    /// (its blank rows between groups counted, at least one row) in its
    /// place.
    fn height_with_list(&self, list_rows: usize) -> u16 {
        let list = Self::items(self.list.rows(), true)
            .len()
            .clamp(1, list_rows);
        let others = self.parts().len() - 1;
        u16::try_from(2 + others + list).unwrap_or(u16::MAX)
    }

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
                if self.tabs.len() > 1 {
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
