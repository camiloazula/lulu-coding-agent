//! The `write` tool implementation. Atomically writes full file content,
//! capturing the prior content for the diff renderer. The schema and wiring
//! live with the `#[tool] write` method in `lib.rs`.

use std::path::Path;
use std::sync::Arc;

use crate::format::sha256_hex;
use crate::response::{capture_for_diff, ToolResponse, WriteData};
use crate::state::{err_summary, Inner, ReadOutput};

pub(crate) async fn run_write(
    inner: &Arc<Inner>,
    path: String,
    content: String,
) -> ToolResponse<WriteData> {
    // Capture the file's prior content (if it exists) BEFORE writing so
    // the diff renderer can show a real before/after. Directories or
    // unreadable paths produce `None`, which the renderer treats as
    // "new file" (all green).
    let before_str: Option<String> = match inner.read(Path::new(&path)).await {
        Ok(ReadOutput::File(b)) => Some(String::from_utf8_lossy(&b).into_owned()),
        // Any read failure (dir, missing, unreadable, …) → treat as "no prior
        // content" so the diff renderer shows a fresh-file (all-green) write.
        Ok(ReadOutput::Dir(_)) | Err(_) => None,
    };
    let existed = before_str.is_some();

    if let Err(e) = inner.write(Path::new(&path), content.as_bytes()).await {
        return ToolResponse::error(err_summary(&e), e.to_string());
    }
    let line_count = content.lines().count();
    let bytes = content.len();
    let sha256 = sha256_hex(content.as_bytes());
    let verb = if existed { "UPDATED" } else { "CREATED" };

    let (before_capture, before_truncated) = match before_str {
        Some(s) => {
            let (cap, t) = capture_for_diff(&s);
            (Some(cap), t)
        }
        None => (None, false),
    };
    let (after_capture, after_truncated) = capture_for_diff(&content);

    ToolResponse::ok(
        format!("{verb} {path} ({line_count} lines, {bytes} bytes)"),
        WriteData {
            path,
            sha256,
            bytes,
            line_count,
            created: !existed,
            before: before_capture,
            after: after_capture,
            truncated: before_truncated || after_truncated,
        },
    )
}
