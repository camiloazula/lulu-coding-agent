//! The guide guard: a session's first change is refused until the model has
//! `read` the project guide.
//!
//! The system prompt only names the guide file, and a weak model ignores a
//! prompt rule to read it, so the rule is backed here. The refusal names the
//! file and never carries its text: the guide reaches the model as the result
//! of its own `read`, once per session.
//!
//! Only the `read` tool counts. Seeing the file through `bash` (`cat`) is not
//! reading it, the same as for an edit's read-before-edit gate in grounding.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use capabilities_core::{is_error_result, CapabilityContext, ToolGate, ToolIdentity};
use serde_json::Value;

const OWNER: &str = "workspace-context";
const GUIDE_READ: &str = "guide_read";

/// Whether this session has read its guide, kept in the session's state so a
/// new session (or a cleared one) starts unread.
fn guide_read(ctx: &CapabilityContext) -> Arc<AtomicBool> {
    ctx.session_state
        .get_or_insert_with(OWNER, GUIDE_READ, || AtomicBool::new(false))
}

/// Refuse a file-changing call while the session has not read `guide_file`.
/// Abstains (`Proceed`) on everything else, and never answers `Allow`: the
/// permission capability authorizes the write.
pub(crate) fn gate(ctx: &CapabilityContext, name: &str, guide_file: &str) -> ToolGate {
    if !ToolIdentity::parse(name).is_some_and(ToolIdentity::writes_file) {
        return ToolGate::Proceed;
    }
    if guide_read(ctx).load(Ordering::Relaxed) {
        return ToolGate::Proceed;
    }
    ToolGate::Deny(format!(
        "read the project guide `{guide_file}` before your first change; it holds the \
         architecture and conventions. Call the `read` tool on it first, then retry."
    ))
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
        guide_read(ctx).store(true, Ordering::Relaxed);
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
