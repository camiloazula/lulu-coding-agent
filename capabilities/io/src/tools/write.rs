//! The `write` tool implementation. Atomically writes full file content,
//! capturing the prior content for the diff renderer. The schema and wiring
//! live with the `#[tool] write` method in `capability.rs`.

use std::path::Path;
use std::sync::Arc;

use crate::changes::{ChangeRecord, Content, Seen};
use crate::response::{capture_for_diff, ToolResponse, WriteData};
use crate::state::{err_summary, Inner, ReadOutput, MAX_FILE_BYTES};

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
    let key = inner.resolve(Path::new(&path));
    // Recorded before the file is touched: a turn cut short after the write
    // still leaves the file in the record.
    let began = record.begin(&key, Content::of_read(&before)).await;
    // An over-ceiling file existed even though its content is not captured.
    let existed = matches!(before, Ok(ReadOutput::File(_) | ReadOutput::TooLarge(_)));
    let before_str: Option<String> = match before {
        Ok(ReadOutput::File(b)) => Some(String::from_utf8_lossy(&b).into_owned()),
        // Any read failure (dir, missing, unreadable, …) → treat as "no prior
        // content" so the diff renderer shows a fresh-file (all-green) write.
        Ok(ReadOutput::Dir(_) | ReadOutput::TooLarge(_)) | Err(_) => None,
    };

    if let Err(e) = inner.write(Path::new(&path), content.as_bytes()).await {
        record.undo(&key, began).await;
        return ToolResponse::error(err_summary(&e), e.to_string());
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
        Some(s) => {
            let (cap, t) = capture_for_diff(&s);
            (Some(cap), t)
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
mod tests {
    use capabilities_core::ToolCode;

    use super::*;
    use crate::response::MAX_CAPTURE_CHARS;

    /// Content the file already holds is an `ok` that says so and changes
    /// nothing: the file is not touched (its time stands), there is no diff,
    /// and `created` is false. Different content, or a file that is not there,
    /// is written as before.
    #[tokio::test]
    async fn a_write_of_what_the_file_already_holds_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "one\ntwo\n").unwrap();
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        let out = run_write(
            &inner,
            &ChangeRecord::default(),
            "a.txt".into(),
            "one\ntwo\n".into(),
        )
        .await;
        assert_eq!(out.code, ToolCode::Ok);
        assert_eq!(
            out.summary,
            "UNCHANGED a.txt: it already has exactly this content"
        );
        assert!(capabilities_core::is_unchanged_result(&out.to_json()));
        let data = out.data.expect("the data");
        assert!(!data.created && data.before.is_none() && data.after.is_empty());
        assert!(data.unchanged, "the marker the frontends read");
        assert_eq!((data.bytes, data.line_count), (8, 2));
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            before
        );

        let changed = run_write(
            &inner,
            &ChangeRecord::default(),
            "a.txt".into(),
            "one\ntwo".into(),
        )
        .await;
        assert!(
            changed.summary.starts_with("UPDATED a.txt"),
            "{}",
            changed.summary
        );
        let created = run_write(
            &inner,
            &ChangeRecord::default(),
            "b.txt".into(),
            String::new(),
        )
        .await;
        assert!(
            created.summary.starts_with("CREATED b.txt"),
            "{}",
            created.summary
        );
    }

    #[tokio::test]
    async fn a_write_whose_capture_is_cut_is_ok_for_the_model_and_the_write_stands() {
        let dir = tempfile::tempdir().unwrap();
        let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
        let big = "y".repeat(MAX_CAPTURE_CHARS + 10);
        let out = run_write(
            &inner,
            &ChangeRecord::default(),
            "big.txt".into(),
            big.clone(),
        )
        .await;
        assert_eq!(out.code, ToolCode::Ok, "{}", out.summary);
        let data = out.data.expect("a capped write keeps its data");
        assert!(data.truncated);
        assert_eq!(data.bytes, big.len());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("big.txt")).unwrap(),
            big
        );

        let small = run_write(
            &inner,
            &ChangeRecord::default(),
            "small.txt".into(),
            "a\n".into(),
        )
        .await;
        assert_eq!(small.code, ToolCode::Ok);
    }
}
