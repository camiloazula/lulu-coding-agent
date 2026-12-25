//! The `write` tool implementation. Atomically writes full file content,
//! capturing the prior content for the diff renderer. The schema and wiring
//! live with the `#[tool] write` method in `capability.rs`.

use std::path::Path;
use std::sync::Arc;

use crate::changes::{ChangeRecord, Content, Seen};
use crate::response::{capture_for_diff, ToolResponse, WriteData};
use crate::state::{err_summary, Inner, ReadOutput, SandboxError, MAX_FILE_BYTES};
use crate::tools::redaction_marks::{self, Target};

pub(crate) async fn run_write(
    inner: &Arc<Inner>,
    record: &ChangeRecord,
    path: String,
    content: String,
) -> ToolResponse<WriteData> {
    // Capture the file's prior content (if it exists) BEFORE writing so
    // the diff renderer can show a real before/after. Directories or
    // unreadable paths produce `None`, which the renderer treats as
    // "new file" (all green).
    let before = inner.read(Path::new(&path), MAX_FILE_BYTES).await;
    // Content the file already holds changes nothing: no write, no record of
    // a change, no diff. The run loop reads the summary back and does not
    // count the call as a change of the workspace, so a model that writes
    // the same file again is told, like any repeat, that it already did.
    if matches!(&before, Ok(ReadOutput::File(held)) if held.as_slice() == content.as_bytes()) {
        return ToolResponse::ok(
            capabilities_core::unchanged_summary(&path),
            WriteData {
                bytes: content.len(),
                line_count: content.lines().count(),
                path,
                created: false,
                before: None,
                after: String::new(),
                truncated: false,
                unchanged: true,
            },
        );
    }
    // A file over the read ceiling is not read, so the marks it holds are not
    // known: it is judged as holding none, and `content` may bring none.
    let target = match &before {
        Ok(ReadOutput::File(bytes)) => Target::Holding(bytes),
        Err(SandboxError::NotFound) => Target::NewFile,
        Ok(ReadOutput::Dir(_) | ReadOutput::TooLarge(_)) | Err(_) => Target::Holding(&[]),
    };
    if let Some(refusal) = redaction_marks::refusal("content", &content, target, &path) {
        return refusal;
    }
    let key = inner.resolve(Path::new(&path));
    // Recorded before the file is touched: a turn cut short after the write
    // still leaves the file in the record.
    let began = record.begin(&key, Content::of_read(&before)).await;
    // An over-ceiling file existed even though its content is not captured.
    let existed = matches!(before, Ok(ReadOutput::File(_) | ReadOutput::TooLarge(_)));
    let before_str: Option<String> = match before {
        Ok(ReadOutput::File(bytes)) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        // Any read failure (dir, missing, unreadable, …) → treat as "no prior
        // content" so the diff renderer shows a fresh-file (all-green) write.
        Ok(ReadOutput::Dir(_) | ReadOutput::TooLarge(_)) | Err(_) => None,
    };

    if let Err(error) = inner.write(Path::new(&path), content.as_bytes()).await {
        record.undo(&key, began).await;
        return ToolResponse::error(err_summary(&error), error.to_string());
    }
    record
        .settle(&key, Seen::of_bytes(content.as_bytes()))
        .await;
    let line_count = content.lines().count();
    let bytes = content.len();
    let verb = if existed { "UPDATED" } else { "CREATED" };
    // A rewrite that keeps well under half of a file's lines is usually a
    // model that meant `edit` and passed a fragment. Say so in the summary,
    // where the model reads it, without refusing a deliberate rewrite.
    let shrink_note = before_str
        .as_deref()
        .map(|before| before.lines().count())
        .filter(|&before_lines| before_lines >= 8 && line_count * 2 < before_lines)
        .map(|before_lines| {
            format!(
                "; was {before_lines} lines, the file now holds only what you passed (use `edit` to change part of a file)"
            )
        })
        .unwrap_or_default();

    let (before_capture, before_truncated) = match before_str {
        Some(text) => {
            let (capture, truncated) = capture_for_diff(&text);
            (Some(capture), truncated)
        }
        None => (None, false),
    };
    let (after_capture, after_truncated) = capture_for_diff(&content);

    let truncated = before_truncated || after_truncated;
    let summary = format!("{verb} {path} ({line_count} lines, {bytes} bytes{shrink_note})");
    let data = WriteData {
        path,
        bytes,
        line_count,
        created: !existed,
        before: before_capture,
        after: after_capture,
        truncated,
        unchanged: false,
    };
    // The write is complete either way. `truncated` says only that the copies
    // kept for the frontend's diff were capped, and the model never sees them
    // (`display_only`), so the envelope is `ok`: a `truncated` would send it
    // to read a file whose write is whole.
    ToolResponse::ok(summary, data)
}

#[cfg(test)]
mod tests;
