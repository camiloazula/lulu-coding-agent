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
                | ToolIdentity::UseSkill,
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
/// tool `name` (by its identity, when it has one).
fn present_step(name: &str) -> present::Step {
    if name == LOCAL_RUN {
        present::Step::Shell
    } else {
        present::Step::Call(ToolIdentity::parse(name))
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

/// `blocks` with every run of settled reads (or searches, never both in one
/// run) folded as [`fold`] says: the whole-transcript form of the rule, for a
/// frontend that draws a finished turn rather than a stream.
#[must_use]
pub fn fold_runs(blocks: &[Block]) -> Vec<Block> {
    let mut out = Vec::new();
    let mut run: Vec<Block> = Vec::new();
    let mut run_verb = None;
    for block in blocks {
        match fold_verb(block) {
            Some(verb) if run_verb.is_none_or(|held| held == verb) => {
                run_verb = Some(verb);
                run.push(block.clone());
            }
            Some(verb) => {
                out.extend(fold(std::mem::take(&mut run)));
                run_verb = Some(verb);
                run.push(block.clone());
            }
            None => {
                out.extend(fold(std::mem::take(&mut run)));
                run_verb = None;
                out.push(block.clone());
            }
        }
    }
    out.extend(fold(run));
    out
}
