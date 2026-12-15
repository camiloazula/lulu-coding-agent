//! What the detail view shows of a step (design spec §9.15), with no colour,
//! glyph, width or key in it: which steps exist, what a step opens on, where
//! it is among the steps (`step 3 of 7`), how `←` `→` move between them, how
//! the search finds and steps through occurrences, and what `y` copies.
//!
//! A step is a tool call, a settled thought or a rejected draft; a folded run
//! of reads ([`Block::Steps`]) is each of its reads. A step's [`Content`] is
//! what a person reads under its row: a diff unfolded, what a command printed,
//! what a read returned, the reasoning, a rejected draft. A frontend draws it
//! in its own cells or pixels, colouring each [`Piece`] by its [`PieceTone`].

use capabilities_core::ToolIdentity;
use serde_json::Value;

use super::diff::{self, Extent, Item, Sign};
use super::job::JobLink;
use super::steps::{Verb, LOCAL_RUN};
use super::{Block, Progress, ToolStatus};
use crate::input::field::TextField;
use crate::present::{self, FileChange};

/// The steps among `blocks`, in order, a folded run as each of its steps.
pub fn steps<'a>(blocks: impl IntoIterator<Item = &'a Block>) -> Vec<&'a Block> {
    let mut out = Vec::new();
    for block in blocks {
        match block {
            Block::Steps { steps: folded } => out.extend(folded.iter()),
            block if is_step(block) => out.push(block),
            _ => {}
        }
    }
    out
}

/// Whether `block` is a step or holds one: what the detail view opens on.
#[must_use]
pub fn has_step(block: &Block) -> bool {
    match block {
        Block::Steps { steps: folded } => !folded.is_empty(),
        block => is_step(block),
    }
}

/// A step of its own: a tool call, a rejected draft, a thought with words.
#[must_use]
pub fn is_step(block: &Block) -> bool {
    match block {
        Block::ToolCall { .. } | Block::RejectedDraft { .. } => true,
        Block::Thinking { text, .. } => !text.trim().is_empty(),
        _ => false,
    }
}

/// Where a step is among the steps: `step 3 of 7` for the zero-based `step`
/// 2 of 7.
#[must_use]
pub fn counter(step: usize, count: usize) -> String {
    format!("step {} of {count}", step + 1)
}

/// The step `←` (`next` false) or `→` goes to from `step`, among `count`:
/// stopping at both ends.
#[must_use]
pub fn neighbour(step: usize, count: usize, next: bool) -> usize {
    if next {
        (step + 1).min(count.saturating_sub(1))
    } else {
        step.saturating_sub(1)
    }
}

// ── Content ────────────────────────────────────────────────────────────

/// How a [`Piece`] reads, for a frontend to colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PieceTone {
    Text,
    /// A step's summary beside its output.
    Muted,
    /// "No output", "No output yet".
    Hint,
    /// A failure's words.
    Err,
    /// Bold text: the command line.
    Strong,
}

/// One paragraph of a step's content: it may hold several lines, which a
/// frontend wraps its own way. Empty text is a blank row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub text: String,
    pub tone: PieceTone,
}

impl Piece {
    fn new(text: impl Into<String>, tone: PieceTone) -> Self {
        Self {
            text: text.into(),
            tone,
        }
    }

    fn blank() -> Self {
        Self::new("", PieceTone::Text)
    }
}

/// What a step opens on.
#[derive(Clone, Debug)]
pub enum Content {
    /// A settled edit or write: the whole diff, drawn from the file before
    /// and after.
    Diff(FileChange),
    /// A thought: the reasoning, as Markdown.
    Markdown(String),
    /// A rejected draft: why it was sent back (muted), a blank row, then the
    /// draft as Markdown.
    Draft { reason: String, text: String },
    /// Everything else. A run starts with its `$ command` (in full), then a
    /// blank, and so does a `wait` or a `stop` with the command of its job;
    /// then what the step returned. While it runs, the lines it has
    /// printed so far, or `No output yet` (a hint) before the first.
    Pieces(Vec<Piece>),
}

/// What a step's page adds under its content for a turn read back from its
/// record, where the record did not keep all of it
/// ([`super::Transcript::not_kept`]): each thing not kept, in a hint, and
/// where a call's whole output was saved. Nothing for a step kept whole.
#[must_use]
pub fn not_kept(kept: &super::trace::NotKept) -> Vec<Piece> {
    let mut out = Vec::new();
    if kept.text {
        out.push(Piece::new(present::TEXT_NOT_KEPT, PieceTone::Hint));
    }
    if kept.args {
        out.push(Piece::new(present::ARGS_NOT_KEPT, PieceTone::Hint));
    }
    if kept.output {
        out.push(Piece::new(present::OUTPUT_NOT_KEPT, PieceTone::Hint));
    }
    if let Some(path) = &kept.spill {
        out.push(Piece::new(present::output_saved_at(path), PieceTone::Hint));
    }
    out
}

/// The content of the step `block`; nothing for a block that is not one.
/// [`content_in`] with no job known.
#[must_use]
pub fn content(block: &Block) -> Content {
    content_in(block, None)
}

/// The content of the step `block`, which `job` ties to a background job when
/// it is about one ([`super::job::links`]): a `wait` or a `stop` opens on the
/// command of its job, as a `bash` step does, then the lines the job prints
/// while it waits, then its result.
#[must_use]
pub fn content_in(block: &Block, job: Option<&JobLink>) -> Content {
    match block {
        Block::Thinking { text, .. } => Content::Markdown(text.clone()),
        Block::RejectedDraft { text, reason, .. } => Content::Draft {
            reason: reason.trim().to_string(),
            text: text.clone(),
        },
        Block::ToolCall {
            name,
            args,
            status,
            result,
            progress,
            ..
        } => tool(name, args, *status, result.as_deref(), progress, job),
        _ => Content::Pieces(Vec::new()),
    }
}

/// A tool call's content: an edit's or a write's whole diff, else the command
/// it ran (in full) and what it returned.
fn tool(
    name: &str,
    args: &Value,
    status: ToolStatus,
    result: Option<&str>,
    progress: &Progress,
    job: Option<&JobLink>,
) -> Content {
    if let Some(change) = settled_change(name, status, result) {
        return Content::Diff(change);
    }
    let mut out = Vec::new();
    let command = args
        .get("command")
        .or_else(|| args.get("value"))
        .and_then(Value::as_str)
        .filter(|_| Verb::of(name) == Some(Verb::Run))
        .or(jobs_command(name, job));
    if let Some(command) = command {
        out.push(Piece::new(format!("$ {command}"), PieceTone::Strong));
        out.push(Piece::blank());
    }
    // A running command shows the lines it has printed so far; the result
    // replaces them when it ends. One that settled without its output (stopped,
    // denied, timed out) says why and keeps them, as a partial output.
    let lines = progress.text.trim_end_matches('\n');
    if status == ToolStatus::Running {
        if lines.trim().is_empty() {
            out.extend(returned(name, status, result));
        } else {
            out.push(Piece::new(lines, PieceTone::Text));
        }
        // Past the budget nothing more shows until it ends: say so, or a long
        // run looks frozen.
        if progress.spent {
            out.push(Piece::new(present::OUTPUT_AT_END, PieceTone::Hint));
        }
    } else {
        out.extend(returned(name, status, result));
        if !lines.trim().is_empty() {
            out.push(Piece::blank());
            out.push(Piece::new(present::PARTIAL_OUTPUT, PieceTone::Hint));
            out.push(Piece::new(lines, PieceTone::Text));
        }
    }
    Content::Pieces(out)
}

/// The command of the job a `wait` or a `stop` is about, in full, when the
/// step's link says it.
fn jobs_command<'a>(name: &str, job: Option<&'a JobLink>) -> Option<&'a str> {
    match (ToolIdentity::parse(name), job) {
        (
            Some(ToolIdentity::Wait | ToolIdentity::Stop),
            Some(JobLink::About {
                command: Some(command),
                ..
            }),
        ) => Some(command.as_str()),
        _ => None,
    }
}

/// The file change of a settled edit or write that carries its text.
fn settled_change(name: &str, status: ToolStatus, result: Option<&str>) -> Option<FileChange> {
    if status != ToolStatus::Done {
        return None;
    }
    present::file_change(ToolIdentity::parse(name)?, result?)
}

/// The `data` fields a tool fills with text to read as it is: `bash`'s
/// output, `read`'s excerpt, a search's hit lines, `repo_map`'s rows.
const TEXT_FIELDS: [&str; 5] = ["output", "excerpt", "hits", "map", "directories"];

/// What a step returned, each piece in its tone: its summary, then its output
/// (a command's, a read's excerpt, a search's hits, a map, or the result's
/// data), or its error.
fn returned(name: &str, status: ToolStatus, result: Option<&str>) -> Vec<Piece> {
    // What lulu did and why, for the person; the result is the guard's text
    // for the model.
    if let ToolStatus::Held(held) = status {
        return vec![Piece::new(held.notice(), PieceTone::Muted)];
    }
    let Some(raw) = result.filter(|_| status != ToolStatus::Running) else {
        return vec![Piece::new("No output yet", PieceTone::Hint)];
    };
    let Ok(parsed) = serde_json::from_str::<Value>(raw) else {
        return vec![Piece::new(raw, PieceTone::Text)];
    };
    let field = |key: &str| {
        parsed
            .get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string)
    };
    let data = parsed.get("data").filter(|data| !data.is_null());
    // An edit's or a write's data is the file before and after: its diff, or
    // (cut short, failed) nothing to show.
    let writes = matches!(
        ToolIdentity::parse(name),
        Some(ToolIdentity::Edit | ToolIdentity::Write)
    );
    // A result whose data is text (a command's output, a read's excerpt, a
    // search's hit lines, a map's rows) shows that text, the first of them
    // that is not empty; any other data shows as JSON.
    let output = data.and_then(|data| {
        let texts: Vec<&str> = TEXT_FIELDS
            .into_iter()
            .filter_map(|key| data.get(key).and_then(Value::as_str))
            .collect();
        if texts.is_empty() {
            (!writes).then(|| serde_json::to_string_pretty(data).unwrap_or_default())
        } else {
            texts
                .into_iter()
                .find(|text| !text.trim().is_empty())
                .map(str::to_string)
        }
    });
    let mut out = Vec::new();
    // The user's own `!cmd` keeps what it printed as its summary.
    let summary_tone = if output.is_some() || name != LOCAL_RUN {
        PieceTone::Muted
    } else {
        PieceTone::Text
    };
    if status == ToolStatus::Error {
        let error = field("error").or_else(|| field("summary"));
        out.extend(error.map(|error| Piece::new(error, PieceTone::Err)));
    } else {
        out.extend(field("summary").map(|summary| Piece::new(summary, summary_tone)));
    }
    if let Some(output) = output.filter(|output| !output.trim().is_empty()) {
        if !out.is_empty() {
            out.push(Piece::blank());
        }
        out.push(Piece::new(output, PieceTone::Text));
    }
    if out.is_empty() {
        out.push(Piece::new("No output", PieceTone::Hint));
    }
    out
}

/// One logical line of a step's content, with the tone it reads in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailRow {
    pub text: String,
    pub tone: PieceTone,
}

impl DetailRow {
    fn new(text: impl Into<String>, tone: PieceTone) -> Self {
        Self {
            text: text.into(),
            tone,
        }
    }
}

/// `text` as rows of `tone`, one per line; empty text is one blank row.
fn split(text: &str, tone: PieceTone) -> impl Iterator<Item = DetailRow> + '_ {
    text.split('\n').map(move |line| DetailRow::new(line, tone))
}

impl Content {
    /// The content as logical text lines, one [`DetailRow`] per line, for a
    /// frontend that does not wrap by cells (and to search over). A diff is
    /// its hunk headers (`⋯ words`, a hint) and a line per row, `<sign>
    /// <text>` with a space, `+` or `−` for the sign; a thought is muted; a
    /// draft is its reason (muted), a blank row and the text; each piece is
    /// its lines in its tone.
    #[must_use]
    pub fn lines(&self) -> Vec<DetailRow> {
        match self {
            Self::Diff(change) => {
                let plan = diff::plan(change.before.as_deref(), &change.after, Extent::Whole);
                plan.items
                    .iter()
                    .map(|item| match item {
                        Item::Header(words) => {
                            DetailRow::new(format!("⋯ {words}"), PieceTone::Hint)
                        }
                        Item::Line(line) => {
                            let sign = match line.sign {
                                Sign::Context => ' ',
                                Sign::Added => '+',
                                Sign::Removed => '−',
                            };
                            DetailRow::new(format!("{sign} {}", line.text), PieceTone::Text)
                        }
                    })
                    .collect()
            }
            Self::Markdown(text) => split(text, PieceTone::Muted).collect(),
            Self::Draft { reason, text } => split(reason, PieceTone::Muted)
                .chain(std::iter::once(DetailRow::new("", PieceTone::Text)))
                .chain(split(text, PieceTone::Text))
                .collect(),
            Self::Pieces(pieces) => pieces
                .iter()
                .flat_map(|piece| split(&piece.text, piece.tone))
                .collect(),
        }
    }

    /// The content as `y` copies it: the source text, not wrapped to any
    /// width, [`Self::lines`] joined by newlines. A run copies its command
    /// in full, a blank line, then what it returned.
    #[must_use]
    pub fn plain(&self) -> String {
        self.lines()
            .into_iter()
            .map(|row| row.text)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

// ── Search ─────────────────────────────────────────────────────────────

/// Where `query` occurs in `rows`, ignoring case: `(row, first char)` of each
/// occurrence, in reading order, never overlapping. An empty query occurs
/// nowhere.
pub fn occurrences<S: AsRef<str>>(
    rows: impl IntoIterator<Item = S>,
    query: &str,
) -> Vec<(usize, usize)> {
    let needle: Vec<char> = query.chars().map(fold_case).collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (at, row) in rows.into_iter().enumerate() {
        let hay: Vec<char> = row.as_ref().chars().map(fold_case).collect();
        let mut start = 0;
        while start + needle.len() <= hay.len() {
            if hay[start..start + needle.len()] == needle[..] {
                out.push((at, start));
                start += needle.len();
            } else {
                start += 1;
            }
        }
    }
    out
}

/// `ch` as the search compares it: its first lowercase form.
fn fold_case(ch: char) -> char {
    ch.to_lowercase().next().unwrap_or(ch)
}

/// The search field (§9.15 `/ search`): what was typed, with its caret, and
/// the occurrence the view is on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Search {
    /// The query, edited around its caret like every one-line field
    /// ([`crate::input::field`]).
    pub query: TextField,
    /// The occurrence the view is on, counted in reading order.
    pub current: usize,
}

impl Search {
    /// `ctrl+u`: an empty query, on the first occurrence.
    pub fn clear(&mut self) {
        self.query.clear();
        self.current = 0;
    }

    /// `enter`: the next of `found` occurrences, the last round to the first.
    /// Nothing to move among when there are none.
    pub fn advance(&mut self, found: usize) {
        if found > 0 {
            self.current = (self.current + 1) % found;
        }
    }

    /// After typing: the first of `found` at or below row `top` (else the
    /// first). The row to show it on; `None` when nothing was found.
    pub fn seek(&mut self, found: &[(usize, usize)], top: usize) -> Option<usize> {
        if found.is_empty() {
            self.current = 0;
            return None;
        }
        self.current = found.iter().position(|(row, _)| *row >= top).unwrap_or(0);
        Some(found[self.current].0)
    }

    /// Where the view is among `found` occurrences: nothing for an empty
    /// query, `no matches`, else `2 of 5`.
    #[must_use]
    pub fn place(&self, found: usize) -> String {
        match (self.query.is_empty(), found) {
            (true, _) => String::new(),
            (false, 0) => "no matches".to_string(),
            (false, found) => format!("{} of {found}", self.current + 1),
        }
    }
}

#[cfg(test)]
mod tests;
