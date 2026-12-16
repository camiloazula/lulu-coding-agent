//! A request's page, as a frontend reads what it was sent: [`PageTab`],
//! [`PageRead`] and its rows, [`DiffSection`], [`SentWith`] and the row helpers
//! the pages are made with.

use super::sent_ledger::{BlockRef, ToolRef};
use super::sent_store::SentStore;
use super::{Fact, NodeId};
use crate::present::{self, FileChange};
use crate::turn::detail::{Content, DetailRow, PieceTone};

/// A row of a page's text.
pub(super) fn row(text: impl Into<String>, tone: PieceTone) -> DetailRow {
    DetailRow {
        text: text.into(),
        tone,
    }
}

/// An estimated count of tokens in `bytes`, in words: `1.2k`.
pub(super) fn tokens_in(bytes: usize) -> String {
    present::tokens(
        u64::try_from(bytes.div_ceil(model::estimate::BYTES_PER_TOKEN)).unwrap_or(u64::MAX),
    )
}

/// `text` a row a line, in `tone`.
/// A Prompt node's Tools view: each tool its name, then its description
/// and its schema laid out (and a blank row) folded under it; the tools of
/// one MCP server under a heading that names it and counts them, the
/// built-in ones first under `Built in` when any server's are offered.
pub(super) fn tools_read(store: &SentStore, tools: &[ToolRef]) -> PageRead {
    let names: Vec<String> = tools.iter().map(|tool| tool.name.to_string()).collect();
    let groups = super::list_groups(&names);
    let headed = groups.len() > 1 || groups.iter().any(|group| !group.prefix.is_empty());
    let mut read = PageRead::rows(Vec::new());
    for group in &groups {
        let first = read.folds.len();
        let heading = headed.then(|| {
            read.rows.push(row(
                format!(
                    "{}{}{}",
                    group.label().unwrap_or_else(|| BUILT_IN.to_string()),
                    present::FACT_SEPARATOR,
                    present::count_of(group.rests.len(), "tool", "tools")
                ),
                PieceTone::Muted,
            ));
            read.rows.len() - 1
        });
        for rest in &group.rests {
            let name = format!("{}{rest}", group.prefix);
            let Some(tool) = tools.iter().find(|tool| *tool.name == *name) else {
                continue;
            };
            let head = read.rows.len();
            read.rows.push(row(name, PieceTone::Strong));
            let summary = if let Some(kept) = store.tool(tool.version) {
                read.rows
                    .extend(text_rows(&kept.description, PieceTone::Text));
                let schema = serde_json::to_string_pretty(&kept.parameters).unwrap_or_default();
                read.rows.extend(text_rows(&schema, PieceTone::Muted));
                crate::first_line(&kept.description).to_string()
            } else {
                read.rows.push(row(present::SENT_NOT_KEPT, PieceTone::Hint));
                present::SENT_NOT_KEPT.to_string()
            };
            read.rows.push(row("", PieceTone::Text));
            read.folds.push(RowFold {
                head,
                body: head + 1..read.rows.len(),
                summary,
            });
        }
        if let Some(row) = heading {
            read.groups.push(RowGroup {
                row,
                folds: first..read.folds.len(),
            });
        }
    }
    read
}

/// The heading of the tools no MCP server offers.
const BUILT_IN: &str = "Built in";

pub(super) fn text_rows(text: &str, tone: PieceTone) -> Vec<DetailRow> {
    text.split('\n').map(|line| row(line, tone)).collect()
}

/// `blocks` each under who added it and its size, whole; `none` when there
/// are none.
pub(super) fn blocks_rows(store: &SentStore, blocks: &[BlockRef], none: &str) -> Vec<DetailRow> {
    if blocks.is_empty() {
        return vec![row(none, PieceTone::Hint)];
    }
    let mut rows = Vec::new();
    for block in blocks {
        if !rows.is_empty() {
            rows.push(row("", PieceTone::Text));
        }
        rows.push(row(
            format!(
                "{}{}{} tokens",
                block.source.words(),
                present::FACT_SEPARATOR,
                tokens_in(block.bytes)
            ),
            PieceTone::Strong,
        ));
        match store.text(block.version) {
            Some(text) => rows.extend(text_rows(text, PieceTone::Text)),
            None => rows.push(row(present::SENT_NOT_KEPT, PieceTone::Hint)),
        }
    }
    rows
}

/// The views of a page that has more than one: a Prompt node's four, a
/// request's two. Search and copy act on the one shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PageTab {
    /// A Prompt node: what changed since the request before.
    Diff,
    /// A Prompt node: the system prompt, whole.
    SystemPrompt,
    /// A Prompt node: each tool, its description and its schema.
    Tools,
    /// A Prompt node: the blocks added to the system prompt, by who added
    /// them.
    Context,
    /// A request: its reply (its text, or the calls it made).
    Reply,
    /// A request: what it thought, whole.
    Thinking,
    /// A request: the blocks added at its end, by who added them.
    Sent,
}

impl PageTab {
    /// A Prompt node's views, in order.
    pub const PROMPT: [Self; 4] = [Self::Diff, Self::SystemPrompt, Self::Tools, Self::Context];
    /// A request's views, in order, when it thought and says what it was
    /// sent.
    pub const REQUEST: [Self; 3] = [Self::Reply, Self::Thinking, Self::Sent];

    /// A request's views: Reply, then Thinking when it `thought` (with
    /// words), then Context for this request when it says what it was
    /// `sent`; none when Reply would be alone.
    #[must_use]
    pub const fn request(thought: bool, sent: bool) -> &'static [Self] {
        match (thought, sent) {
            (true, true) => &Self::REQUEST,
            (true, false) => &[Self::Reply, Self::Thinking],
            (false, true) => &[Self::Reply, Self::Sent],
            (false, false) => &[],
        }
    }

    /// The view's name on its tab.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Diff => "Diff",
            Self::SystemPrompt => "System prompt",
            Self::Tools => "Tools",
            Self::Context => "Context",
            Self::Reply => "Reply",
            Self::Thinking => "Thinking",
            Self::Sent => "Context for this request",
        }
    }
}

/// One part of a Prompt node's Diff: what it is of, and the change, or why
/// there is none to show (a version not kept).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffSection {
    pub title: String,
    /// The text before and after; `before` is `None` for a block added.
    pub change: Option<FileChange>,
    /// Why there is no change to show.
    pub note: Option<&'static str>,
}

impl DiffSection {
    pub(super) fn of(title: String, before: Option<String>, after: Option<String>) -> Self {
        match (before, after) {
            (Some(before), Some(after)) => Self::changed(title, Some(before), after),
            _ => Self::gone(title),
        }
    }

    pub(super) fn added(title: String, after: Option<String>) -> Self {
        match after {
            Some(after) => Self::changed(title, None, after),
            None => Self::gone(title),
        }
    }

    fn changed(title: String, before: Option<String>, after: String) -> Self {
        Self {
            change: Some(FileChange {
                path: title.clone(),
                before,
                after,
            }),
            title,
            note: None,
        }
    }

    fn gone(title: String) -> Self {
        Self {
            title,
            change: None,
            note: Some(present::SENT_NOT_KEPT),
        }
    }

    /// Its rows as search and copy read them: its title, then the change's
    /// lines (as a step's diff gives them) or the note.
    #[must_use]
    pub fn rows(&self) -> Vec<DetailRow> {
        let mut rows = vec![row(self.title.clone(), PieceTone::Strong)];
        match (&self.change, self.note) {
            (Some(change), _) => rows.extend(Content::Diff(change.clone()).lines()),
            (None, Some(note)) => rows.push(row(note, PieceTone::Hint)),
            (None, None) => {}
        }
        rows
    }
}

/// A view of a page, read: its rows as search and copy read them, and its
/// diff when it is one (its rows are then the diff's, section by section).
/// A Tools view also says how its rows fold: a tool a fold, under the
/// heading of its server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRead {
    pub rows: Vec<DetailRow>,
    pub diff: Vec<DiffSection>,
    pub folds: Vec<RowFold>,
    pub groups: Vec<RowGroup>,
}

/// Rows that fold under the row that heads them (a tool under its name):
/// folded, the head alone is drawn, with `summary` beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowFold {
    pub head: usize,
    /// The rows it hides, right after its head.
    pub body: std::ops::Range<usize>,
    /// What the head says while folded: the first line of its description.
    pub summary: String,
}

/// A row that heads a group of folds (the tools of one server): `folds`
/// are their indices in [`PageRead::folds`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowGroup {
    pub row: usize,
    pub folds: std::ops::Range<usize>,
}

impl PageRead {
    pub(super) fn rows(rows: Vec<DetailRow>) -> Self {
        Self {
            rows,
            diff: Vec::new(),
            folds: Vec::new(),
            groups: Vec::new(),
        }
    }

    pub(super) fn diff(sections: Vec<DiffSection>) -> Self {
        Self {
            rows: sections.iter().flat_map(DiffSection::rows).collect(),
            diff: sections,
            folds: Vec::new(),
            groups: Vec::new(),
        }
    }

    /// The fold whose head or body holds `row`, by its index.
    #[must_use]
    pub fn fold_of(&self, row: usize) -> Option<usize> {
        self.folds
            .iter()
            .position(|fold| fold.head == row || fold.body.contains(&row))
    }
}

/// A piece of what a request was sent, for its page: its name, whether it
/// changed with this request or since when it is unchanged, and the Prompt
/// node that says it changed (its turn, from 0, and id).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentPiece {
    pub name: &'static str,
    pub words: String,
    pub prompt: Option<(NodeId, usize)>,
}

/// What a request was sent, for its page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentWith {
    /// Its system prompt, its tools, its blocks.
    pub pieces: Vec<SentPiece>,
    /// Its reasoning, its max tokens, its tool choice, what was added at its
    /// end.
    pub facts: Vec<Fact>,
}
