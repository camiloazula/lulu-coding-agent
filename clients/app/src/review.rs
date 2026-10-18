//! What the review pane's Changes tab does, apart from drawing it
//! (`docs/design/app.md` §14): the rows of the io capability's record, a
//! file's diff against its base, the shell command that commits the files
//! chosen, and the steps a revert and a commit add to the transcript.
//!
//! None of it holds a GPUI type, so its tests run without a window.

use agent::capabilities_core::{ChangeKind, ChangedFile, FileSides};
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
#[must_use]
pub fn commit_command(message: &str, paths: &[String]) -> String {
    let files = paths
        .iter()
        .map(|path| quote(path))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "git add -A -- {files} && git commit -m {} -- {files}",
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(kind: ChangeKind, added: usize, removed: usize) -> ChangedFile {
        ChangedFile {
            path: "src/keys.rs".to_string(),
            kind,
            added,
            removed,
            writes: 1,
        }
    }

    #[test]
    fn a_row_has_its_letter_its_path_and_its_counts() {
        let row = ChangeRow::of(&file(ChangeKind::Modified, 1, 1));
        assert_eq!((row.letter, row.counts().as_str()), ('M', "+1 −1"));
        let row = ChangeRow::of(&file(ChangeKind::Added, 12, 0));
        assert_eq!((row.letter, row.counts().as_str()), ('A', "+12"));
        let row = ChangeRow::of(&file(ChangeKind::Deleted, 0, 9));
        assert_eq!((row.letter, row.counts().as_str()), ('D', "+0 −9"));
    }

    #[test]
    fn a_created_file_has_no_before_and_a_deleted_one_nothing_after() {
        let sides = |base: Option<&str>, current: Option<&str>| FileSides {
            path: "a.rs".to_string(),
            base: base.map(|text| text.as_bytes().to_vec()),
            current: current.map(|text| text.as_bytes().to_vec()),
        };
        let created = change_of(&sides(None, Some("fn a() {}\n")));
        assert_eq!(
            (created.before, created.after.as_str()),
            (None, "fn a() {}\n")
        );
        let deleted = change_of(&sides(Some("fn a() {}\n"), None));
        assert_eq!(deleted.before.as_deref(), Some("fn a() {}\n"));
        assert_eq!(deleted.after, "");
        assert_eq!(deleted.line_changes(), (0, 1));
    }

    #[test]
    fn a_quote_in_a_word_cannot_end_it() {
        assert_eq!(quote("plain"), "'plain'");
        assert_eq!(quote("it's"), r"'it'\''s'");
        assert_eq!(quote("$(rm -rf ~)"), "'$(rm -rf ~)'");
    }

    #[test]
    fn the_commit_names_its_files_twice_so_nothing_else_goes_in() {
        let command = commit_command(
            " Say skip\n\nin the card's keys row ",
            &["a b.rs".to_string(), "src/x.rs".to_string()],
        );
        assert_eq!(
            command,
            "git add -A -- 'a b.rs' 'src/x.rs' && \
             git commit -m 'Say skip\n\nin the card'\\''s keys row' -- 'a b.rs' 'src/x.rs'"
        );
    }

    #[test]
    fn a_commit_step_names_the_first_line_of_its_message() {
        assert_eq!(
            commit_target("Say skip\nbecause one verb", 2),
            "git commit · 2 files · Say skip"
        );
        assert_eq!(commit_target("x", 1), "git commit · 1 file · x");
    }

    #[test]
    fn a_revert_is_a_step_that_ends_restored_removed_or_refused() {
        let ended = |kind, outcome: Result<(), RevertError>| {
            let AgentEvent::ToolEnd { result, .. } = revert_ended("revert-1", kind, &outcome)
            else {
                panic!("an end");
            };
            serde_json::from_str::<serde_json::Value>(&result).unwrap()
        };
        assert_eq!(ended(ChangeKind::Modified, Ok(()))["summary"], "restored");
        assert_eq!(ended(ChangeKind::Added, Ok(()))["summary"], "removed");
        let refused = ended(
            ChangeKind::Modified,
            Err(RevertError::Denied("cancelled".to_string())),
        );
        assert_eq!(refused["code"], "error");
        assert_eq!(refused["error"], "revert not allowed: cancelled");
    }

    #[test]
    fn a_run_that_was_not_allowed_ends_as_an_error_step() {
        let AgentEvent::ToolEnd { result, .. } =
            shell_ended("shell-1", Err(ShellError::Denied("no".to_string())))
        else {
            panic!("an end");
        };
        assert!(result.contains("\"error\""), "{result}");
        let AgentEvent::ToolEnd { result, .. } = shell_ended("shell-1", Ok("{}".to_string()))
        else {
            panic!("an end");
        };
        assert_eq!(result, "{}");
    }
}
