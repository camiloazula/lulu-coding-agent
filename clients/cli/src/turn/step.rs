//! What a tool call is as a step (design spec §9.6): its label's target, the
//! size its result reports and the rows a failure adds. The words come from
//! the label the tool declares (`agent::ToolLabel`, carried on `ToolStart`);
//! the renderer in `render/tool.rs` lays them out; the scrollback joiner
//! folds runs of reads or searches by [`Verb`].

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use agent::capabilities_core::ToolIdentity;
use agent::model::tool_display::WORKSPACE;
use agent::{LabelTarget, ToolLabel};
use serde_json::Value;

use crate::format;
use crate::tui::WidthTier;
use crate::turn::{ToolStatus, TurnBlock};

/// The name of the user's own `!cmd` row (`events::submit`): a `Run` step
/// that keeps its output, because the user asked to see it.
pub(crate) const LOCAL_RUN: &str = "run";

/// Folded rows start at this many steps in a row (§9.6).
pub(crate) const FOLD_AT: usize = 3;

/// What a step does beyond its words, for the rules that depend on it: which
/// steps fold, the size a result reports, a failure's rows, a diff, the
/// question card's title. Never what a row says: that is the tool's label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verb {
    Read,
    Search,
    Edit,
    Create,
    Run,
}

impl Verb {
    /// The kind of the tool `name`, if it is one of these: only a canonical
    /// tool (`ToolIdentity`) or the user's own `!cmd` ([`LOCAL_RUN`]) has one.
    pub(crate) fn of(name: &str) -> Option<Self> {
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
    pub(crate) const fn fold_noun(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Read => Some(("file", "files")),
            Self::Search => Some(("search", "searches")),
            _ => None,
        }
    }
}

/// What the step acted on, cut to `width` cells: its label's target (§9.6),
/// a path shortened from the left (§8; below the full tier, to its folder
/// and name at most, §7).
pub(crate) fn target(label: &ToolLabel, width: usize, tier: WidthTier) -> String {
    match &label.target {
        LabelTarget::None => String::new(),
        LabelTarget::Path(path) => step_path(path, width, tier),
        LabelTarget::Text(text) => crate::ui_text::truncate_to_width(text, width),
    }
}

/// The root every step row and the question card shorten paths against: the
/// workspace the TUI scans (`app.composer.fp_root`), installed once at start
/// by [`set_workspace_root`]; else the working directory, read once.
static WORKSPACE_ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Install the workspace root, once, before the first frame. A later call
/// changes nothing.
pub(crate) fn set_workspace_root(root: &Path) {
    if WORKSPACE_ROOT.set(root.to_path_buf()).is_err() {
        tracing::warn!(root = %root.display(), "the workspace root was already set; keeping the first");
    }
}

/// See [`WORKSPACE_ROOT`]: read once, never per render.
pub(crate) fn workspace_root() -> &'static Path {
    WORKSPACE_ROOT.get_or_init(|| std::env::current_dir().unwrap_or_default())
}

/// A step's path in `width` cells, relative to the workspace: whole on a
/// full-width row, at most its folder and name on a narrower one (§7). The
/// workspace itself reads `workspace`.
pub(crate) fn step_path(path: &str, width: usize, tier: WidthTier) -> String {
    let root = workspace_root();
    if Path::new(path) == root {
        return crate::ui_text::truncate_to_width(WORKSPACE, width);
    }
    if tier == WidthTier::Full {
        format::path(path, Some(root), width)
    } else {
        format::short_path(path, Some(root), width)
    }
}

/// The label of the user's own `!command` row: `Run` and the command.
pub(crate) fn local_run_label(command: &str) -> ToolLabel {
    ToolLabel {
        verb: ToolIdentity::Bash.display().verb.into_owned(),
        target: command
            .lines()
            .next()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map_or(LabelTarget::None, |line| {
                LabelTarget::Text(line.to_string())
            }),
    }
}

/// The size a settled step reports, the first half of its meta: `112
/// lines`, `4 matches`, a failed run's `exit 1`.
pub(crate) fn size(name: &str, status: &ToolStatus, result: Option<&str>) -> Option<String> {
    let parsed: Value = serde_json::from_str(result?).ok()?;
    let data = parsed.get("data")?;
    let count = |key: &str| data.get(key).and_then(Value::as_u64);
    match (Verb::of(name), status) {
        (Some(Verb::Read), ToolStatus::Done) => count("lines").map(|n| plural(n, "line", "lines")),
        (Some(Verb::Search), ToolStatus::Done) => count("count").map(|n| {
            let more = data.get("truncated").and_then(Value::as_bool) == Some(true);
            let noun = if n == 1 && !more { "match" } else { "matches" };
            format!("{n}{} {noun}", if more { "+" } else { "" })
        }),
        (Some(Verb::Run), ToolStatus::Error) => data
            .get("exit")
            .and_then(Value::as_i64)
            .map(|code| format!("exit {code}")),
        _ => None,
    }
}

fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The rows under a step (§9.6): only for a failure, where they say why. A
/// failed `Run` shows the last 3 lines of its output (else its error), any
/// other failed step its error. The user's own `!cmd` keeps its output.
/// `(text, is_error)` per row.
pub(crate) fn output(name: &str, status: &ToolStatus, result: Option<&str>) -> Vec<(String, bool)> {
    let Some(raw) = result else {
        return Vec::new();
    };
    let parsed: Option<Value> = serde_json::from_str(raw).ok();
    let field = |key: &str| {
        parsed
            .as_ref()
            .and_then(|value| value.get(key))
            .and_then(Value::as_str)
            .map(ToString::to_string)
    };
    let local = name == LOCAL_RUN;
    match status {
        ToolStatus::Running => Vec::new(),
        ToolStatus::Done if !local => Vec::new(),
        // Every line, blank ones too: it is what the command printed.
        ToolStatus::Done => field("summary")
            .unwrap_or_default()
            .lines()
            .map(|line| (line.to_string(), false))
            .collect(),
        ToolStatus::Error => {
            let run = Verb::of(name) == Some(Verb::Run);
            let run_output = parsed
                .as_ref()
                .and_then(|value| value.pointer("/data/output"))
                .and_then(Value::as_str)
                .filter(|output| run && !output.trim().is_empty());
            if let Some(output) = run_output {
                return lines_of(output, 3, false);
            }
            let error = field("error")
                .or_else(|| field("summary"))
                .unwrap_or_else(|| raw.to_string());
            lines_of(&error, if run && !local { 3 } else { usize::MAX }, true)
        }
    }
}

/// The last `keep` non-blank lines of `text`.
fn lines_of(text: &str, keep: usize, error: bool) -> Vec<(String, bool)> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty())
        .collect();
    let skip = lines.len().saturating_sub(keep);
    lines
        .into_iter()
        .skip(skip)
        .map(|line| (line.to_string(), error))
        .collect()
}

/// The verb a settled step folds under: a successful read or search.
pub(crate) fn fold_verb(block: &TurnBlock) -> Option<Verb> {
    match block {
        TurnBlock::ToolCall {
            name,
            status: ToolStatus::Done,
            ..
        } => Verb::of(name).filter(|verb| verb.fold_noun().is_some()),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
