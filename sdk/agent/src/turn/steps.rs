//! What a step is beyond its words (design spec §9.6): its kind, which steps
//! fold, the meta a settled one carries and the rows a failure adds. The
//! words come from the label the tool declares; the sizes and times from
//! [`crate::present`].

use capabilities_core::ToolIdentity;

use super::{Block, ToolStatus};
use crate::present;

/// The name of the user's own `!cmd` step: a `Run` that keeps its output,
/// because the user asked to see it.
pub const LOCAL_RUN: &str = "run";

/// A run of settled reads or searches folds from this many steps (§9.6).
pub const FOLD_AT: usize = 3;

/// What a step does beyond its words, for the rules that depend on it: which
/// steps fold, the size a result reports, a failure's rows, a diff, the
/// question card's title. Never what a row says: that is the tool's label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Read,
    Search,
    Edit,
    Create,
    Run,
}

impl Verb {
    /// The kind of the tool `name`, if it is one of these: only a canonical
    /// tool ([`ToolIdentity`]) or the user's own `!cmd` ([`LOCAL_RUN`]) has
    /// one.
    #[must_use]
    pub fn of(name: &str) -> Option<Self> {
        match ToolIdentity::parse(name) {
            Some(ToolIdentity::Read) => Some(Self::Read),
            Some(ToolIdentity::TextSearch | ToolIdentity::AstSearch | ToolIdentity::WebSearch) => {
                Some(Self::Search)
            }
            Some(ToolIdentity::Edit) => Some(Self::Edit),
            Some(ToolIdentity::Write) => Some(Self::Create),
            Some(ToolIdentity::Bash) => Some(Self::Run),
            Some(
                ToolIdentity::WebFetch
                | ToolIdentity::RepoMap
                | ToolIdentity::DetectLanguages
                | ToolIdentity::UseSkill
                | ToolIdentity::Wait
                | ToolIdentity::Stop,
            ) => None,
            None if name == LOCAL_RUN => Some(Self::Run),
            None => None,
        }
    }

    /// What a folded run of this verb counts: `3 files`, `4 searches`.
    /// `None` for a verb that never folds.
    #[must_use]
    pub const fn fold_noun(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Read => Some(("file", "files")),
            Self::Search => Some(("search", "searches")),
            _ => None,
        }
    }
}

/// What a step is to [`present`]: the user's own `!cmd`, or a call to the
/// tool `name` (by its identity, when it has one). Every frontend names a
/// step through it, so a `!cmd` reads the same in each.
#[must_use]
pub fn present_step(name: &str) -> present::StepSource {
    if name == LOCAL_RUN {
        present::StepSource::Shell
    } else {
        present::StepSource::Call(ToolIdentity::parse(name))
    }
}

/// A settled step's meta: its size, then its time (`112 lines · 12ms`).
#[must_use]
pub fn meta(
    name: &str,
    status: ToolStatus,
    result: Option<&str>,
    elapsed_ms: Option<u64>,
) -> String {
    // Nothing ran: no size, and the time it took lulu to say no is no fact.
    if matches!(status, ToolStatus::Held(_)) {
        return present::HELD_META.to_string();
    }
    present::meta(
        present_step(name),
        status == ToolStatus::Error,
        result.unwrap_or_default(),
        elapsed_ms,
    )
}

/// The rows under a step (§9.6): only for a failure, where they say why; the
/// user's own `!cmd` keeps its output. `(text, is_error)` per row.
#[must_use]
pub fn output(name: &str, status: ToolStatus, result: Option<&str>) -> Vec<(String, bool)> {
    // A call lulu held says what lulu did and why, once, in words for the
    // person: the guard's own text is for the model, and is no failure.
    if let ToolStatus::Held(held) = status {
        return vec![(held.notice().to_string(), false)];
    }
    let (Some(raw), false) = (result, status == ToolStatus::Running) else {
        return Vec::new();
    };
    present::output(present_step(name), status == ToolStatus::Error, raw)
        .into_iter()
        .map(|row| (row.text, row.error))
        .collect()
}

/// The verb a settled step folds under: a successful read or search.
#[must_use]
pub fn fold_verb(block: &Block) -> Option<Verb> {
    match block {
        Block::ToolCall {
            name,
            status: ToolStatus::Done,
            ..
        } => Verb::of(name).filter(|verb| verb.fold_noun().is_some()),
        _ => None,
    }
}

/// `steps` as they read once a run of them has ended: a run of
/// [`FOLD_AT`] or more is one [`Block::Steps`], fewer are as they were.
#[must_use]
pub fn fold(steps: Vec<Block>) -> Vec<Block> {
    if steps.len() >= FOLD_AT {
        vec![Block::Steps { steps }]
    } else {
        steps
    }
}

/// Where the runs of settled reads (or searches, never both in one run) that
/// fold lie in `blocks`: each span is [`FOLD_AT`] or more in a row. The rule
/// of [`fold_runs`], for a frontend that wants the places, not copies.
#[must_use]
pub fn fold_spans(blocks: &[&Block]) -> Vec<std::ops::Range<usize>> {
    let mut spans = Vec::new();
    let mut at = 0;
    while at < blocks.len() {
        let Some(verb) = fold_verb(blocks[at]) else {
            at += 1;
            continue;
        };
        let mut end = at + 1;
        while end < blocks.len() && fold_verb(blocks[end]) == Some(verb) {
            end += 1;
        }
        if end - at >= FOLD_AT {
            spans.push(at..end);
        }
        at = end;
    }
    spans
}

/// `blocks` with every run of settled reads (or searches, never both in one
/// run) folded as [`fold`] says: the whole-transcript form of the rule, for a
/// frontend that draws a finished turn rather than a stream.
#[must_use]
pub fn fold_runs(blocks: &[Block]) -> Vec<Block> {
    let refs: Vec<&Block> = blocks.iter().collect();
    let mut out = Vec::new();
    let mut at = 0;
    for span in fold_spans(&refs) {
        out.extend(blocks[at..span.start].iter().cloned());
        out.extend(fold(blocks[span.clone()].to_vec()));
        at = span.end;
    }
    out.extend(blocks[at..].iter().cloned());
    out
}
