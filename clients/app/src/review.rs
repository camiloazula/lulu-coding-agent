//! What the review pane's Changes tab does, apart from drawing it
//! (`docs/design/app.md` §14): the rows of the io capability's record, a
//! file's diff against its base, the shell command that commits the files
//! chosen, and the steps a revert and a commit add to the transcript.
//!
//! None of it holds a GPUI type, so its tests run without a window.

use std::path::Path;

use agent::capabilities_core::{ChangeKind, ChangedFile, FileSides, Outside};
use agent::model::LabelTarget;
use agent::present::FileChange;
use agent::{AgentEvent, RevertError, ShellError, ToolLabel};

/// The name the transcript knows a revert's step by. A revert is not a tool
/// the model has; it is a write of the session's, so its step is its own.
pub const REVERT_STEP: &str = "revert";

/// Seconds a commit may run before the shell backend kills it (hooks run
/// inside it).
pub const COMMIT_SECONDS: u32 = 120;

/// One row of the Changes tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRow {
    /// `M`, `A` or `D`.
    pub letter: char,
    pub kind: ChangeKind,
    pub path: String,
    pub added: usize,
    pub removed: usize,
    /// How many times the session's tools wrote it: what tells a file the
    /// session changed again from the one that was reviewed.
    pub writes: u32,
}

impl ChangeRow {
    /// The row the record's `file` is.
    #[must_use]
    pub fn of(file: &ChangedFile) -> Self {
        Self {
            letter: file.kind.letter(),
            kind: file.kind,
            path: file.path.clone(),
            added: file.added,
            removed: file.removed,
            writes: file.writes,
        }
    }

    /// `+1 −1`, or `+12` for a file the session created, which has nothing
    /// removed (the step rows say the same).
    #[must_use]
    pub fn counts(&self) -> String {
        if self.kind == ChangeKind::Added {
            format!("+{}", self.added)
        } else {
            format!("+{} −{}", self.added, self.removed)
        }
    }
}

/// `file`'s base and what it is now as a change to draw: a file the session
/// created has no `before`, a file it deleted has nothing `after`. Bytes
/// that are not UTF-8 are shown lossy, as the revert writes them back.
#[must_use]
pub fn change_of(sides: &FileSides) -> FileChange {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    FileChange {
        path: sides.path.clone(),
        before: sides.base.as_deref().map(text),
        after: sides.current.as_deref().map(text).unwrap_or_default(),
    }
}

/// What a revert would discard that the session did not write, in words for
/// the question, or `None` when it discards only the session's own changes
/// (`app.md` §14). The base is the file as the session first saw it, so the
/// revert also drops an editor's change made between the session's read and
/// its first write, or after its last write.
#[must_use]
pub fn discards(outside: Outside) -> Option<String> {
    match (outside.before_first_write, outside.since_last_write) {
        (false, false) => None,
        (true, false) => Some(
            "This also discards a change made outside the session, between its read of the file and its first write."
                .to_string(),
        ),
        (false, true) => Some(
            "This also discards a change made outside the session since its last write."
                .to_string(),
        ),
        (true, true) => Some(
            "This also discards changes made outside the session, between its read and its first write and since its last write."
                .to_string(),
        ),
    }
}

/// `text` as one shell word: in single quotes, a quote in it closed,
/// escaped and opened again.
#[must_use]
pub fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// The command that commits `paths` with `message` and nothing else: the
/// files are staged by name (a file the session created is new to git, one it
/// deleted is staged as gone), then committed by name, so whatever else is
/// staged stays out of it.
///
/// `root` is the workspace folder the record's paths are relative to. The
/// shell a command runs in keeps the directory a model's own `cd` left it in,
/// so git is told where to work (`-C`), never left to the current directory.
/// The paths are literal (`--literal-pathspecs`): a file named `[id].tsx` is
/// that file, not a pattern that takes `i.tsx` and `d.tsx` with it.
#[must_use]
pub fn commit_command(root: &Path, message: &str, paths: &[String]) -> String {
    let files = paths
        .iter()
        .map(|path| quote(path))
        .collect::<Vec<_>>()
        .join(" ");
    let git = format!(
        "git -C {} --literal-pathspecs",
        quote(&root.to_string_lossy())
    );
    format!(
        "{git} add -A -- {files} && {git} commit -m {} -- {files}",
        quote(message.trim())
    )
}

/// The words a step shows for the command: the first line of the message.
#[must_use]
pub fn commit_target(message: &str, count: usize) -> String {
    format!(
        "git commit · {count} file{} · {}",
        if count == 1 { "" } else { "s" },
        agent::first_line(message.trim())
    )
}

/// The step the transcript shows while a revert of `path` runs, and the one
/// that settles it. `call_id` is unique among the window's own steps.
#[must_use]
pub fn revert_started(call_id: &str, path: &str) -> AgentEvent {
    AgentEvent::ToolStart {
        name: REVERT_STEP.to_string(),
        label: ToolLabel {
            verb: "Revert".to_string(),
            target: LabelTarget::Path(path.to_string()),
        },
        args: serde_json::json!({ "path": path }),
        call_id: call_id.to_string(),
    }
}

/// How a revert ended, for its step: what the file became, or why not.
#[must_use]
pub fn revert_ended(
    call_id: &str,
    kind: ChangeKind,
    outcome: &Result<(), RevertError>,
) -> AgentEvent {
    let result = match outcome {
        Ok(()) => serde_json::json!({
            "code": "ok",
            "summary": if kind == ChangeKind::Added { "removed" } else { "restored" },
        }),
        Err(why) => serde_json::json!({ "code": "error", "error": why.to_string() }),
    };
    AgentEvent::ToolEnd {
        call_id: call_id.to_string(),
        result: result.to_string(),
        held: None,
    }
}

/// The `Run` step of a command the window runs through the shell backend.
#[must_use]
pub fn shell_started(call_id: &str, command: &str, shown: &str) -> AgentEvent {
    AgentEvent::ToolStart {
        name: "bash".to_string(),
        label: ToolLabel {
            verb: "Run".to_string(),
            target: LabelTarget::Text(shown.to_string()),
        },
        args: serde_json::json!({ "command": command }),
        call_id: call_id.to_string(),
    }
}

/// How the run ended: the backend's own result, as the `bash` tool gives it,
/// or the reason the gate did not let it run.
#[must_use]
pub fn shell_ended(call_id: &str, outcome: Result<String, ShellError>) -> AgentEvent {
    let result = outcome.unwrap_or_else(|why| {
        serde_json::json!({ "code": "error", "error": why.to_string() }).to_string()
    });
    AgentEvent::ToolEnd {
        call_id: call_id.to_string(),
        result,
        held: None,
    }
}

#[cfg(test)]
mod tests;
