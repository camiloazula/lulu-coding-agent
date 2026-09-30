//! What a tool call is as a step (design spec §9.6): its verb, its target and
//! the size its result reports. The renderer in `render/tool.rs` lays these
//! out; the scrollback joiner folds runs of reads or searches by [`Verb`].

use agent::capabilities_core::ToolIdentity;
use serde_json::Value;

use crate::format;
use crate::tui::WidthTier;
use crate::turn::{ToolStatus, TurnBlock};

/// The name of the user's own `!cmd` row (`events::submit`): a `Run` step
/// that keeps its output, because the user asked to see it.
pub(crate) const LOCAL_RUN: &str = "run";

/// Folded rows start at this many steps in a row (§9.6).
pub(crate) const FOLD_AT: usize = 3;

/// A step's verb (§9.6). A tool with none (an MCP tool, `repo_map`) shows
/// its own name instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verb {
    Read,
    Search,
    Edit,
    Create,
    Run,
    Fetch,
    Browse,
}

impl Verb {
    /// The verb as the row shows it.
    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::Read => "Read",
            Self::Search => "Search",
            Self::Edit => "Edit",
            Self::Create => "Create",
            Self::Run => "Run",
            Self::Fetch => "Fetch",
            Self::Browse => "Browse",
        }
    }

    /// The verb of the tool `name`, if it has one.
    pub(crate) fn of(name: &str) -> Option<Self> {
        match ToolIdentity::parse(name) {
            Some(ToolIdentity::Read) => Some(Self::Read),
            Some(ToolIdentity::TextSearch | ToolIdentity::AstSearch | ToolIdentity::WebSearch) => {
                Some(Self::Search)
            }
            Some(ToolIdentity::Edit) => Some(Self::Edit),
            Some(ToolIdentity::Write) => Some(Self::Create),
            Some(ToolIdentity::Bash) => Some(Self::Run),
            Some(ToolIdentity::WebFetch) => Some(Self::Fetch),
            Some(ToolIdentity::RepoMap | ToolIdentity::DetectLanguages) => None,
            None if name == LOCAL_RUN => Some(Self::Run),
            None if name.starts_with("browser_") => Some(Self::Browse),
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

/// The word a step row starts with: its verb, or the tool's own name (an MCP
/// call names the tool it called).
pub(crate) fn label(name: &str, args: &Value) -> String {
    if let Some(verb) = Verb::of(name) {
        return verb.word().to_string();
    }
    if name == "mcp_call_tool" {
        if let Some(tool) = args.get("tool").and_then(Value::as_str) {
            return tool.to_string();
        }
    }
    name.to_string()
}

/// What the step acted on, cut to `width` cells: a path shortened from the
/// left (§8; below the full tier, to its folder and name at most, §7), a
/// quoted pattern, a command's first line, a URL.
pub(crate) fn target(name: &str, args: &Value, width: usize, tier: WidthTier) -> String {
    let text = |key: &str| args.get(key).and_then(Value::as_str);
    let target = match Verb::of(name) {
        Some(Verb::Read | Verb::Edit | Verb::Create) => {
            return step_path(text("path").unwrap_or(""), width, tier);
        }
        Some(Verb::Search) => {
            let pattern = text("pattern").or_else(|| text("query")).unwrap_or("");
            match text("path").filter(|path| !path.is_empty()) {
                Some(path) => format!("\"{pattern}\" in {path}"),
                None => format!("\"{pattern}\""),
            }
        }
        Some(Verb::Run) => text("command")
            .or_else(|| text("value"))
            .and_then(|command| command.lines().next())
            .unwrap_or("")
            .to_string(),
        Some(Verb::Fetch | Verb::Browse) => {
            text("url").map_or_else(|| first_value(args), ToString::to_string)
        }
        None if name == "mcp_call_tool" => text("server").unwrap_or("").to_string(),
        None => first_value(args),
    };
    crate::ui_text::truncate_to_width(&target, width)
}

/// A step's path in `width` cells, relative to the workspace: whole on a
/// full-width row, at most its folder and name on a narrower one (§7).
pub(crate) fn step_path(path: &str, width: usize, tier: WidthTier) -> String {
    let workspace = std::env::current_dir().ok();
    if tier == WidthTier::Full {
        format::path(path, workspace.as_deref(), width)
    } else {
        format::short_path(path, workspace.as_deref(), width)
    }
}

/// A value to name an unknown tool's target by: `value`, `path`, then the
/// first string argument.
fn first_value(args: &Value) -> String {
    for key in ["value", "path"] {
        if let Some(value) = args.get(key).and_then(Value::as_str) {
            return value.to_string();
        }
    }
    args.as_object()
        .and_then(|map| map.values().find_map(Value::as_str))
        .unwrap_or("")
        .to_string()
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
