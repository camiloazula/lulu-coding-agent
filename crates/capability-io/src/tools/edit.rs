//! The `edit` tool implementation. Replaces a unique string in a file,
//! capturing before/after for the unified-diff renderer. The schema and wiring
//! live with the `#[tool] edit` method in `lib.rs`.

use std::path::Path;
use std::sync::Arc;

use crate::format::sha256_hex;
use crate::response::{capture_for_diff, EditData, ToolResponse};
use crate::state::{err_summary, Inner, ReadOutput, SandboxError};

pub(crate) async fn run_edit(
    inner: &Arc<Inner>,
    path: String,
    old_str: String,
    new_str: String,
) -> ToolResponse<EditData> {
    // Capture BEFORE so the diff renderer can show a unified diff
    // with real line numbers and surrounding context.
    let before_bytes = match inner.read(Path::new(&path)).await {
        Ok(ReadOutput::File(b)) => b,
        Ok(ReadOutput::Dir(_)) => {
            return ToolResponse::error("path is a directory", path);
        }
        Err(e) => return ToolResponse::error(err_summary(&e), e.to_string()),
    };
    let before_str = String::from_utf8_lossy(&before_bytes).into_owned();

    if let Err(e) = inner.edit(Path::new(&path), &old_str, &new_str).await {
        let detail = match &e {
            SandboxError::Ambiguous(n) => {
                format!("old_str matches {n} times in {path}; add more context to disambiguate")
            }
            SandboxError::PatternNotFound => {
                format!("old_str not found in {path}; no changes made")
            }
            _ => e.to_string(),
        };
        return ToolResponse::error(err_summary(&e), detail);
    }
    let bytes_after = match inner.read(Path::new(&path)).await {
        Ok(ReadOutput::File(b)) => b,
        Ok(ReadOutput::Dir(_)) => {
            return ToolResponse::error("path is a directory", path);
        }
        Err(e) => return ToolResponse::error(err_summary(&e), e.to_string()),
    };
    let after_str = String::from_utf8_lossy(&bytes_after).into_owned();

    let old_lines = old_str.lines().count().max(1);
    let new_lines = new_str.lines().count().max(1);
    let sha256 = sha256_hex(&bytes_after);

    let (before_capture, before_truncated) = capture_for_diff(&before_str);
    let (after_capture, after_truncated) = capture_for_diff(&after_str);

    ToolResponse::ok(
        format!("EDITED {path}: replaced {old_lines}-line block with {new_lines}-line block"),
        EditData {
            path,
            sha256,
            bytes: bytes_after.len(),
            old_lines,
            new_lines,
            before: before_capture,
            after: after_capture,
            truncated: before_truncated || after_truncated,
        },
    )
}
