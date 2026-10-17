//! The `edit` tool implementation. Replaces a unique string in a file,
//! capturing before/after for the unified-diff renderer. The schema and wiring
//! live with the `#[tool] edit` method in `lib.rs`.

use std::path::Path;
use std::sync::Arc;

use crate::changes::{ChangeRecord, Content, Seen};
use crate::format::sha256_hex;
use crate::response::{capture_for_diff, EditData, ToolResponse};
use crate::state::{err_summary, plan_edit, Inner, ReadOutput, SandboxError, MAX_FILE_BYTES};

pub(crate) async fn run_edit(
    inner: &Arc<Inner>,
    record: &ChangeRecord,
    path: String,
    old_str: String,
    new_str: String,
) -> ToolResponse<EditData> {
    // Capture BEFORE so the diff renderer can show a unified diff
    // with real line numbers and surrounding context.
    let before_bytes = match inner.read(Path::new(&path), MAX_FILE_BYTES).await {
        Ok(ReadOutput::File(b)) => b,
        Ok(ReadOutput::Dir(_)) => {
            return ToolResponse::error("path is a directory", path);
        }
        Ok(ReadOutput::TooLarge(size)) => {
            return ToolResponse::error(
                "file too large",
                format!("{path} is {size} bytes, over the {MAX_FILE_BYTES}-byte edit ceiling"),
            );
        }
        Err(e) => return ToolResponse::error(err_summary(&e), e.to_string()),
    };
    let before_str = String::from_utf8_lossy(&before_bytes).into_owned();

    let new_text = match plan_edit(before_bytes.clone(), &old_str, &new_str) {
        Ok(text) => text,
        Err(e) => {
            let detail = match &e {
                SandboxError::Ambiguous(n) => {
                    format!("old_str matches {n} times in {path}; add more context to disambiguate")
                }
                SandboxError::PatternNotFound => {
                    let hint = nearest_lines_hint(&before_str, &old_str);
                    format!("old_str not found in {path}; no changes made{hint}")
                }
                _ => e.to_string(),
            };
            return ToolResponse::error(err_summary(&e), detail);
        }
    };
    // Recorded before the file is touched: a turn cut short after the write
    // still leaves the file in the record.
    let key = inner.resolve(Path::new(&path));
    let began = record.begin(&key, Content::from_bytes(before_bytes)).await;
    if let Err(e) = inner.write(Path::new(&path), new_text.as_bytes()).await {
        record.undo(&key, began).await;
        return ToolResponse::error(err_summary(&e), e.to_string());
    }
    record
        .settle(&key, Seen::of_bytes(new_text.as_bytes()))
        .await;
    let bytes_after = match inner.read(Path::new(&path), MAX_FILE_BYTES).await {
        Ok(ReadOutput::File(b)) => b,
        Ok(ReadOutput::Dir(_)) => {
            return ToolResponse::error("path is a directory", path);
        }
        Ok(ReadOutput::TooLarge(size)) => {
            return ToolResponse::error("file too large", format!("{path} is {size} bytes"));
        }
        Err(e) => return ToolResponse::error(err_summary(&e), e.to_string()),
    };
    let after_str = String::from_utf8_lossy(&bytes_after).into_owned();

    let old_lines = old_str.lines().count().max(1);
    let new_lines = new_str.lines().count().max(1);
    let sha256 = sha256_hex(&bytes_after);

    let (before_capture, before_truncated) = capture_for_diff(&before_str);
    let (after_capture, after_truncated) = capture_for_diff(&after_str);

    let truncated = before_truncated || after_truncated;
    let summary =
        format!("EDITED {path}: replaced {old_lines}-line block with {new_lines}-line block");
    let data = EditData {
        path,
        sha256,
        bytes: bytes_after.len(),
        old_lines,
        new_lines,
        before: before_capture,
        after: after_capture,
        truncated,
    };
    // The edit itself is complete either way; `truncated` means only the
    // captured copies of the file were capped for the diff.
    if truncated {
        ToolResponse::truncated(summary, data)
    } else {
        ToolResponse::ok(summary, data)
    }
}

/// Lines of the file that contain the first non-blank line of `old_str`,
/// so a model whose pattern was almost right sees where the real text is.
fn nearest_lines_hint(text: &str, old_str: &str) -> String {
    let Some(probe) = old_str.lines().map(str::trim).find(|line| line.len() >= 4) else {
        return String::new();
    };
    // The first identifier-like token of that line: `.min().unwrap_or(0)`
    // probes for `min`, which is on its own line in the file.
    let probe = probe
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .find(|token| token.len() >= 3)
        .unwrap_or(probe);
    let hits: Vec<String> = text
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains(probe))
        .take(3)
        .map(|(index, line)| format!("{}: {}", index + 1, line.trim()))
        .collect();
    if hits.is_empty() {
        String::new()
    } else {
        format!("; nearest lines containing `{probe}`: {}", hits.join(" | "))
    }
}

#[cfg(test)]
mod tests {
    use super::nearest_lines_hint;

    #[test]
    fn the_hint_points_at_the_lines_holding_the_pattern_start() {
        let text = "fn f() {\n    v.iter()\n        .min()\n        .unwrap_or(0)\n}\n";
        let hint = nearest_lines_hint(text, ".min().unwrap_or(0)");
        assert!(hint.contains("3: .min()"), "{hint}");
        assert_eq!(nearest_lines_hint(text, "zzz"), "");
        assert_eq!(nearest_lines_hint(text, "  "), "");
    }
}

#[cfg(test)]
mod capture_tests {
    use std::sync::Arc;

    use capabilities_core::ToolCode;

    use super::*;
    use crate::response::MAX_CAPTURE_CHARS;

    #[tokio::test]
    async fn an_edit_of_a_file_over_the_capture_cap_is_truncated_and_lands() {
        let dir = tempfile::tempdir().unwrap();
        let inner = Arc::new(Inner::new(vec![dir.path().to_path_buf()]));
        let big = format!("{}\nMARK\n", "y".repeat(MAX_CAPTURE_CHARS + 10));
        std::fs::write(dir.path().join("big.txt"), &big).unwrap();
        let out = run_edit(
            &inner,
            &ChangeRecord::default(),
            "big.txt".into(),
            "MARK".into(),
            "DONE".into(),
        )
        .await;
        assert_eq!(out.code, ToolCode::Truncated, "{}", out.summary);
        assert!(out.data.expect("data").truncated);
        let on_disk = std::fs::read_to_string(dir.path().join("big.txt")).unwrap();
        assert!(on_disk.ends_with("DONE\n"), "the edit still lands");
    }
}
