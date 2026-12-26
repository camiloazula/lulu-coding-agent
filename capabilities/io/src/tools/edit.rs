//! The `edit` tool implementation. Replaces a unique string in a file,
//! capturing before/after for the unified-diff renderer. The schema and wiring
//! live with the `#[tool] edit` method in `capability.rs`.

use std::path::Path;
use std::sync::Arc;

use crate::changes::{ChangeRecord, Content, Seen};
use crate::response::{capture_for_diff, EditData, ToolResponse};
use crate::state::{err_summary, plan_edit, Inner, ReadOutput, SandboxError, MAX_FILE_BYTES};
use crate::tools::redaction_marks;

pub(crate) async fn run_edit(
    inner: &Arc<Inner>,
    record: &ChangeRecord,
    path: String,
    old_str: String,
    new_str: String,
) -> ToolResponse<EditData> {
    // The same text for both changes nothing, whatever the file holds.
    if old_str == new_str {
        return ToolResponse::error(
            "old_str equals new_str",
            "old_str and new_str are the same text, so nothing would change",
        );
    }
    // Capture BEFORE so the diff renderer can show a unified diff
    // with real line numbers and surrounding context.
    let before_bytes = match inner.read(Path::new(&path), MAX_FILE_BYTES).await {
        Ok(ReadOutput::File(bytes)) => bytes,
        Ok(ReadOutput::Dir(_)) => {
            return ToolResponse::error("path is a directory", path);
        }
        Ok(ReadOutput::TooLarge(size)) => {
            return ToolResponse::error(
                "file too large",
                format!("{path} is {size} bytes, over the {MAX_FILE_BYTES}-byte edit ceiling"),
            );
        }
        Err(error @ SandboxError::NotFound) => {
            let said = format!("{error}{}", crate::tools::tool_errors::drive_hint(&path));
            return ToolResponse::error(err_summary(&error), said);
        }
        Err(error) => return ToolResponse::error(err_summary(&error), error.to_string()),
    };
    let before_str = String::from_utf8_lossy(&before_bytes).into_owned();

    let new_text = match plan_edit(before_bytes.clone(), &old_str, &new_str) {
        Ok(text) => text,
        Err(error) => {
            let detail = match &error {
                SandboxError::Ambiguous(n) => {
                    format!("old_str matches {n} times in {path}; add more context to disambiguate")
                }
                SandboxError::PatternNotFound => {
                    let hint = nearest_lines_hint(&before_str, &old_str);
                    redaction_marks::unmatched(&old_str, &before_str, &path, &hint).unwrap_or_else(
                        || format!("old_str not found in {path}; no changes made{hint}"),
                    )
                }
                _ => error.to_string(),
            };
            return ToolResponse::error(err_summary(&error), detail);
        }
    };
    let target = redaction_marks::Target::Holding(&before_bytes);
    if let Some(refusal) = redaction_marks::refusal("new_str", &new_text, target, &path) {
        return refusal;
    }
    // Recorded before the file is touched: a turn cut short after the write
    // still leaves the file in the record.
    let key = inner.resolve(Path::new(&path));
    let began = record.begin(&key, Content::from_bytes(before_bytes)).await;
    if let Err(error) = inner.write(Path::new(&path), new_text.as_bytes()).await {
        record.undo(&key, began).await;
        return ToolResponse::error(err_summary(&error), error.to_string());
    }
    record
        .settle(&key, Seen::of_bytes(new_text.as_bytes()))
        .await;
    let bytes_after = match inner.read(Path::new(&path), MAX_FILE_BYTES).await {
        Ok(ReadOutput::File(bytes)) => bytes,
        Ok(ReadOutput::Dir(_)) => {
            return ToolResponse::error("path is a directory", path);
        }
        Ok(ReadOutput::TooLarge(size)) => {
            return ToolResponse::error("file too large", format!("{path} is {size} bytes"));
        }
        Err(error) => return ToolResponse::error(err_summary(&error), error.to_string()),
    };
    let after_str = String::from_utf8_lossy(&bytes_after).into_owned();

    let old_lines = old_str.lines().count().max(1);
    let new_lines = new_str.lines().count().max(1);

    let (before_capture, before_truncated) = capture_for_diff(&before_str);
    let (after_capture, after_truncated) = capture_for_diff(&after_str);

    let truncated = before_truncated || after_truncated;
    let summary =
        format!("EDITED {path}: replaced {old_lines}-line block with {new_lines}-line block");
    let elsewhere = if is_prose(&path) {
        lines_naming_the_block(&after_str, &old_str, &new_str)
    } else {
        Vec::new()
    };
    let data = EditData {
        path,
        bytes: bytes_after.len(),
        old_lines,
        new_lines,
        elsewhere,
        before: before_capture,
        after: after_capture,
        truncated,
    };
    // The edit is complete either way. `truncated` says only that the copies
    // kept for the frontend's diff were capped, and the model never sees them
    // (`display_only`), so the envelope is `ok`: a `truncated` would send it
    // to read a file whose edit is whole.
    ToolResponse::ok(summary, data)
}

/// The extensions of a file of prose, where an edit that changes a claim can
/// leave other lines saying the opposite.
const PROSE_EXTENSIONS: [&str; 4] = ["md", "markdown", "txt", "rst"];

/// How many other lines an edit of prose names.
const MAX_ELSEWHERE: usize = 6;

/// How much of a line [`lines_naming_the_block`] repeats.
const ELSEWHERE_LINE_CHARS: usize = 160;

/// Whether `path` is a file of prose ([`PROSE_EXTENSIONS`]).
pub(crate) fn is_prose(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| PROSE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

/// The spans between backticks in `text`, at least three characters long.
fn backticked(text: &str) -> Vec<&str> {
    text.split('`')
        .skip(1)
        .step_by(2)
        .map(str::trim)
        .filter(|span| span.chars().count() >= 3)
        .collect()
}

/// Whether the backticked `span` of another line names what the edited
/// block's `named` does: the same text, or (for a name with a path or a
/// module in it, `sdk/config` beside `sdk/config/src/schema/`) one inside
/// the other.
fn names_the_same(span: &str, named: &str) -> bool {
    if span == named {
        return true;
    }
    let (short, long) = if span.len() < named.len() {
        (span, named)
    } else {
        (named, span)
    };
    short.chars().count() >= 6 && short.contains(['/', ':', '.', '_']) && long.contains(short)
}

/// The lines of the edited file `after` outside the blocks the edit put in
/// it (every place `new_str` is, for a `replace_all` too) that name, in
/// backticks, what the old or the new block names: as `N: text`, those that
/// name the same thing first, at most [`MAX_ELSEWHERE`]. None when `new_str`
/// is not in `after` as written: where the edit landed is not known. Session
/// 1ead766d marked a finding of its report UNVERIFIED at line 128 and left
/// lines 11 and 149 saying the opposite, each with the same
/// `serde_yaml::from_str`.
fn lines_naming_the_block(after: &str, old_str: &str, new_str: &str) -> Vec<String> {
    let mut named: Vec<&str> = backticked(old_str);
    named.extend(backticked(new_str));
    named.sort_unstable();
    named.dedup();
    if named.is_empty() {
        return Vec::new();
    }
    let new_lines = new_str.lines().count().max(1);
    let blocks: Vec<std::ops::Range<usize>> = if new_str.is_empty() {
        Vec::new()
    } else {
        after
            .match_indices(new_str)
            .map(|(at, _)| {
                let first = after[..at].matches('\n').count() + 1;
                first..first + new_lines
            })
            .collect()
    };
    if blocks.is_empty() && !new_str.is_empty() {
        return Vec::new();
    }
    let mut exact = Vec::new();
    let mut near = Vec::new();
    for (index, line) in after.lines().enumerate() {
        let number = index + 1;
        if blocks.iter().any(|block| block.contains(&number)) {
            continue;
        }
        let spans = backticked(line);
        let shown = || {
            let text: String = line.trim().chars().take(ELSEWHERE_LINE_CHARS).collect();
            format!("{number}: {text}")
        };
        if spans.iter().any(|span| named.contains(span)) {
            exact.push(shown());
        } else if spans
            .iter()
            .any(|span| named.iter().any(|named| names_the_same(span, named)))
        {
            near.push(shown());
        }
    }
    exact.extend(near);
    exact.truncate(MAX_ELSEWHERE);
    exact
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
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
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
    use super::{is_prose, lines_naming_the_block, nearest_lines_hint};

    /// The edit of session 1ead766d: line 128 of its report marked a finding
    /// UNVERIFIED, and lines 11 and 149 kept saying it was mitigated, each
    /// with the same name in backticks. The result names them.
    #[test]
    fn an_edit_of_prose_names_the_other_lines_that_name_its_subject() {
        let after = [
            "# Security Audit",
            "The \"fishy\" signals (an `unsafe` block, `Command::new(\"sh\")`, `serde_yaml::from_str` on untrusted YAML) are all either test fixtures, correctly-guarded, or mitigated by surrounding logic.",
            "### LOW — `serde_yaml::from_str` on untrusted project config — **UNVERIFIED**",
            "`sdk/config/src/schema/` was grep-scanned (not read line-by-line).",
            "- **`serde_yaml::from_str`** — untrusted YAML, but handled by typed schemas (see finding #2).",
            "The two things worth action: add a depth limit to untrusted YAML parsing (`sdk/config`).",
            "Nothing here names it.",
        ]
        .join("\n");
        let old = "### LOW — `serde_yaml::from_str` on untrusted project config\n`sdk/config/src/schema/` parses untrusted YAML.";
        let new = "### LOW — `serde_yaml::from_str` on untrusted project config — **UNVERIFIED**\n`sdk/config/src/schema/` was grep-scanned (not read line-by-line).";
        let lines = lines_naming_the_block(&after, old, new);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(
            lines[0].starts_with("2: The \"fishy\" signals"),
            "{lines:?}"
        );
        assert!(
            lines[1].starts_with("5: - **`serde_yaml::from_str`**"),
            "{lines:?}"
        );
        assert!(lines[2].starts_with("6: The two things"), "{lines:?}");
        // A block that names nothing in backticks, or nothing named elsewhere.
        assert!(lines_naming_the_block(&after, "a", "b").is_empty());
        assert!(lines_naming_the_block(&after, "`zzz_none`", "Nothing here names it.").is_empty());
        // A `replace_all` put the block in two places: neither is elsewhere.
        let twice = "`a_b` is safe.\nIntro.\n`a_b` is safe.\nSee `a_b` below.";
        assert_eq!(
            lines_naming_the_block(twice, "`a_b` is fine.", "`a_b` is safe."),
            ["4: See `a_b` below."]
        );
        // The new block is not in the file as written (the edit matched
        // loosely): where it landed is not known, so nothing is named.
        assert!(lines_naming_the_block(twice, "`a_b` is fine.", "`a_b`  is  safe.").is_empty());
        assert!(is_prose("SECURITY_AUDIT.md") && is_prose("notes.TXT"));
        assert!(!is_prose("src/lib.rs") && !is_prose("README"));
    }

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

    /// The same text for both is an error that says so, and nothing is read
    /// or written: the file is not even looked at.
    #[tokio::test]
    async fn an_edit_that_replaces_a_text_with_itself_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
        std::fs::write(dir.path().join("a.txt"), "one\n").unwrap();
        for path in ["a.txt", "missing.txt"] {
            let out = run_edit(
                &inner,
                &ChangeRecord::default(),
                path.into(),
                "one".into(),
                "one".into(),
            )
            .await;
            assert_eq!(out.code, ToolCode::Error, "{path}");
            assert_eq!(
                out.error.as_deref(),
                Some("old_str and new_str are the same text, so nothing would change")
            );
        }
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "one\n"
        );
    }

    #[tokio::test]
    async fn an_edit_of_a_file_over_the_capture_cap_is_ok_for_the_model_and_lands() {
        let dir = tempfile::tempdir().unwrap();
        let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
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
        assert_eq!(out.code, ToolCode::Ok, "{}", out.summary);
        assert!(out.data.expect("data").truncated);
        let on_disk = std::fs::read_to_string(dir.path().join("big.txt")).unwrap();
        assert!(on_disk.ends_with("DONE\n"), "the edit still lands");
    }
}
