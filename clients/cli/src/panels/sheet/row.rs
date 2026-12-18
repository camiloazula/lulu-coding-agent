//! A sheet's row: its kind, what it asks, how its label is drawn and the
//! keys it offers, and how the list finds it.

use agent::sheet::ListRow;

/// The six row kinds (§9.12), each with one rendering and one key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RowKind {
    /// One of a choose-one list: `●` chosen, `○` the others; enter chooses.
    Choice { chosen: bool },
    /// `on` / `off`; enter turns it on or off.
    Toggle { on: bool },
    /// A value, or its §8 empty word (`unset`); enter edits it inline,
    /// except in a [read-only](super::Sheet::read_only) sheet.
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
    /// `ctrl+e` edits this row's details ([`SheetEvent::Details`](super::SheetEvent::Details)).
    pub(crate) edits_details: bool,
    /// A [deleting](super::Sheet::deleting) sheet does not offer `ctrl+d` on it.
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
    /// but answers [`SheetEvent::Dormant`](super::SheetEvent::Dormant).
    pub(crate) dormant: bool,
}

impl Row {
    pub(super) fn new(id: &str, label: &str, kind: RowKind) -> Self {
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

    /// A fact in a [read-only](super::Sheet::read_only) sheet: a value row with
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

    pub(super) const fn focusable(&self) -> bool {
        !self.inert && !matches!(self.kind, RowKind::Locked)
    }

    /// The question asked before the row is deleted or run.
    pub(super) fn question(&self) -> &str {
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
