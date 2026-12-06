//! The guide guard: a session's first change is refused until the model has
//! `read` the project guide.
//!
//! The system prompt only names the guide file, and a weak model ignores a
//! prompt rule to read it, so the rule is backed here. The refusal names the
//! file and never carries its text: the guide reaches the model as the result
//! of its own `read`, once per session (a resumed session asks again).
//!
//! Only the `read` tool counts. Seeing the file through `bash` (`cat`) is not
//! reading it, the same as for an edit's read-before-edit gate in grounding.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use capabilities_core::{is_error_result, CapabilityContext, Held, ToolGate, ToolIdentity};
use model::Decision;
use serde_json::Value;

const OWNER: &str = "workspace-context";
const GUIDES_READ: &str = "guides_read";

/// The guide files this session has read. Kept in the session's state so a new
/// or cleared session starts unread; by file name, so switching to a profile
/// with another guide asks for that one.
#[derive(Default)]
struct GuidesRead(Mutex<HashSet<String>>);

impl GuidesRead {
    fn has(&self, file: &str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(file)
    }

    fn note(&self, file: &str) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(file.to_string());
    }
}

fn guides_read(ctx: &CapabilityContext) -> std::sync::Arc<GuidesRead> {
    ctx.session_state
        .get_or_insert_with(OWNER, GUIDES_READ, GuidesRead::default)
}

/// Refuse a file-changing call while the session has not read `guide_file`.
/// Abstains (`Proceed`) on everything else, and never answers `Allow`: the
/// permission capability authorizes the write.
///
/// It also abstains when the caller already approved this exact call (a
/// resumed run, which may have a fresh session state), and when the guide is
/// gone from the workspace since it was discovered: a file that cannot be read
/// cannot be asked for.
pub(crate) fn gate(
    ctx: &CapabilityContext,
    name: &str,
    guide_file: &str,
    workspace_dirs: &[PathBuf],
) -> ToolGate {
    if !ToolIdentity::parse(name).is_some_and(ToolIdentity::writes_file) {
        return ToolGate::Proceed;
    }
    if matches!(
        ctx.call_decision,
        Some(Decision::Approve | Decision::ApproveWith { .. })
    ) {
        return ToolGate::Proceed;
    }
    if guides_read(ctx).has(guide_file) {
        return ToolGate::Proceed;
    }
    let exists = workspace_dirs
        .first()
        .is_some_and(|dir| dir.join(guide_file).is_file());
    if !exists {
        return ToolGate::Proceed;
    }
    ToolGate::hold(
        Held::GuideFirst,
        format!(
            "read the project guide `{guide_file}` before your first change; it holds the \
         architecture and conventions. Call the `read` tool on it first, then retry."
        ),
    )
}

/// Note a successful `read` of `guide_file`.
pub(crate) fn note_tool(
    ctx: &CapabilityContext,
    name: &str,
    args: &Value,
    result: &str,
    workspace_dirs: &[PathBuf],
    guide_file: &str,
) {
    if ToolIdentity::parse(name) != Some(ToolIdentity::Read) || is_error_result(result) {
        return;
    }
    let names_guide = args
        .get("path")
        .and_then(Value::as_str)
        .is_some_and(|path| names_file(path, workspace_dirs, guide_file));
    if names_guide {
        guides_read(ctx).note(guide_file);
    }
}

/// Whether `path`, as the model wrote it, is `file` in the workspace: the bare
/// name, with a leading `./`, or the absolute path under a workspace folder.
fn names_file(path: &str, workspace_dirs: &[PathBuf], file: &str) -> bool {
    let mut relative = path;
    while let Some(rest) = relative.strip_prefix("./") {
        relative = rest;
    }
    if relative == file {
        return true;
    }
    Path::new(path).is_absolute()
        && workspace_dirs
            .iter()
            .any(|dir| dir.join(file) == Path::new(path))
}
