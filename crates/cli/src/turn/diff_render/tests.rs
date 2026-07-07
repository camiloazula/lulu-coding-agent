use super::*;

fn lines_to_strings(lines: &[Line<'static>]) -> Vec<String> {
    lines
        .iter()
        .map(|l| {
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect()
}

/// End-to-end smoke test: build a JSON envelope of the exact shape
/// `capability-io` emits today for a successful `write`, then
/// feed it to `render_diff_block`. If the renderer falls through
/// (returns None), the wiring is broken — either the field names
/// here drifted from the actual sandbox or the `code` matching
/// changed. Catches the failure mode where a running lulu shows
/// the envelope render despite our changes.
#[test]
fn renders_write_envelope_matching_actual_sandbox_shape() {
    // This mirrors `capability_io::response::ToolResponse::ok`
    // serialising a `WriteData` with all the new diff-capture fields.
    let result_json = serde_json::json!({
        "code": "ok",
        "summary": "CREATED tmp/diff_test.rs (3 lines, 36 bytes)",
        "data": {
            "path": "tmp/diff_test.rs",
            "sha256": "0123abc",
            "bytes": 36,
            "line_count": 3,
            "created": true,
            "after": "fn main() {\n    println!(\"hello\");\n}\n",
            // `before` is None for a new file — serde skips it.
            // `truncated` is false — serde skips it.
        }
    })
    .to_string();
    let out = render_diff_block(
        "write",
        &serde_json::json!({}),
        &ToolStatus::Done,
        &result_json,
        80,
    );
    assert!(
        out.is_some(),
        "renderer must produce a diff frame for the actual sandbox shape; \
             returning None means the live binary falls back to envelope render"
    );
    let lines = out.unwrap();
    let joined = lines_to_strings(&lines).join("\n");
    assert!(joined.contains("Create(tmp/diff_test.rs)"));
    assert!(joined.contains("fn main()"));
    assert!(joined.contains("println!(\"hello\")"));
}

#[test]
fn renders_edit_envelope_matching_actual_sandbox_shape() {
    let result_json = serde_json::json!({
        "code": "ok",
        "summary": "EDITED tmp/diff_test.rs: replaced 1-line block with 1-line block",
        "data": {
            "path": "tmp/diff_test.rs",
            "sha256": "9876def",
            "bytes": 43,
            "old_lines": 1,
            "new_lines": 1,
            "before": "fn main() {\n    println!(\"hello\");\n}\n",
            "after": "fn main() {\n    println!(\"hello, world\");\n}\n",
        }
    })
    .to_string();
    let out = render_diff_block(
        "edit",
        &serde_json::json!({}),
        &ToolStatus::Done,
        &result_json,
        80,
    );
    assert!(out.is_some(), "renderer must produce a diff frame for edit");
    let joined = lines_to_strings(&out.unwrap()).join("\n");
    assert!(joined.contains("Update(tmp/diff_test.rs)"));
    assert!(joined.contains("hello, world"));
}

#[test]
fn returns_none_for_non_edit_write_tools() {
    let out = render_diff_block(
        "bash",
        &serde_json::json!({}),
        &ToolStatus::Done,
        r#"{"code":"ok","data":{}}"#,
        80,
    );
    assert!(out.is_none());
}

#[test]
fn returns_none_for_error_status() {
    let out = render_diff_block(
        "edit",
        &serde_json::json!({}),
        &ToolStatus::Error,
        r#"{"code":"ok","data":{"path":"x","before":"a","after":"b"}}"#,
        80,
    );
    assert!(out.is_none());
}

#[test]
fn returns_none_for_truncated_capture() {
    let out = render_diff_block(
        "edit",
        &serde_json::json!({}),
        &ToolStatus::Done,
        r#"{"code":"ok","data":{"path":"x","before":"a","after":"b","truncated":true}}"#,
        80,
    );
    assert!(out.is_none());
}

#[test]
fn renders_simple_edit_with_header_and_summary() {
    let result_json = serde_json::to_string(&serde_json::json!({
        "code": "ok",
        "data": {
            "path": "src/foo.rs",
            "before": "fn main() {\n    println!(\"hi\");\n}\n",
            "after": "fn main() {\n    println!(\"hello\");\n}\n",
        }
    }))
    .unwrap();
    let out = render_diff_block(
        "edit",
        &serde_json::json!({}),
        &ToolStatus::Done,
        &result_json,
        80,
    )
    .expect("should render");
    let text = lines_to_strings(&out).join("\n");
    assert!(text.contains("Update(src/foo.rs)"));
    assert!(text.contains("Added 1 lines, removed 1 lines"));
    assert!(text.contains("println!(\"hi\")"), "deletion text shows");
    assert!(text.contains("println!(\"hello\")"), "addition text shows");
}

#[test]
fn renders_create_with_full_body_for_small_file() {
    let content = "line 1\nline 2\nline 3\n";
    let result_json = serde_json::to_string(&serde_json::json!({
        "code": "ok",
        "data": {
            "path": "new.rs",
            "after": content,
            "created": true,
        }
    }))
    .unwrap();
    let out = render_diff_block(
        "write",
        &serde_json::json!({}),
        &ToolStatus::Done,
        &result_json,
        80,
    )
    .expect("should render");
    let text = lines_to_strings(&out).join("\n");
    assert!(text.contains("Create(new.rs)"));
    assert!(text.contains("Added 3 lines"));
    assert!(text.contains("line 1"));
    assert!(text.contains("line 2"));
    assert!(text.contains("line 3"));
}

#[test]
#[allow(clippy::format_collect)] // test fixture data, perf irrelevant
fn renders_create_summary_for_large_file() {
    let content: String = (0..500).map(|i| format!("line {i}\n")).collect();
    let result_json = serde_json::to_string(&serde_json::json!({
        "code": "ok",
        "data": {
            "path": "big.rs",
            "after": content,
            "created": true,
        }
    }))
    .unwrap();
    let out = render_diff_block(
        "write",
        &serde_json::json!({}),
        &ToolStatus::Done,
        &result_json,
        80,
    )
    .expect("should render");
    let text = lines_to_strings(&out).join("\n");
    assert!(text.contains("Create(big.rs)"));
    assert!(text.contains("Added 500 lines"));
    assert!(text.contains("line 0"));
    // Preview + summary marker
    assert!(text.contains(&format!("({} more lines)", 500 - CREATE_PREVIEW_LINES)));
    // Late lines absent from preview
    assert!(!text.contains("line 499"));
}

#[test]
fn long_lines_get_truncated_with_ellipsis() {
    let huge_line: String = "x".repeat(500);
    let before = format!("a\n{huge_line}\nc\n");
    let after = format!("a\n{huge_line}-EDITED\nc\n");
    let result_json = serde_json::to_string(&serde_json::json!({
        "code": "ok",
        "data": {
            "path": "wide.rs",
            "before": before,
            "after": after,
        }
    }))
    .unwrap();
    let out = render_diff_block(
        "edit",
        &serde_json::json!({}),
        &ToolStatus::Done,
        &result_json,
        80,
    )
    .expect("should render");
    // Some rendered line ends with the ellipsis (truncation marker).
    let any_truncated = out.iter().any(|l| {
        let s: String = l.spans.iter().map(|s| s.content.as_ref()).collect();
        s.ends_with('…')
    });
    assert!(any_truncated, "long line should be truncated with …");
}

#[test]
#[allow(clippy::format_push_string)] // test fixture data, perf irrelevant
fn context_collapse_between_distant_hunks() {
    let mut before = String::new();
    let mut after = String::new();
    for i in 0..40 {
        before.push_str(&format!("line {i}\n"));
        after.push_str(&format!("line {i}\n"));
    }
    // Edit at top.
    before = before.replace("line 2", "line TWO_OLD");
    after = after.replace("line 2", "line TWO_NEW");
    // Edit at bottom.
    before = before.replace("line 38", "line THIRTY_EIGHT_OLD");
    after = after.replace("line 38", "line THIRTY_EIGHT_NEW");

    let result_json = serde_json::to_string(&serde_json::json!({
        "code": "ok",
        "data": {
            "path": "two-hunks.rs",
            "before": before,
            "after": after,
        }
    }))
    .unwrap();
    let out = render_diff_block(
        "edit",
        &serde_json::json!({}),
        &ToolStatus::Done,
        &result_json,
        80,
    )
    .expect("should render");
    let text = lines_to_strings(&out).join("\n");
    assert!(text.contains("unchanged lines"), "should emit gap marker");
    assert!(text.contains("TWO_NEW"));
    assert!(text.contains("THIRTY_EIGHT_NEW"));
    // The vast majority of context (lines 5..36) collapses; we
    // shouldn't see "line 20" in the rendered output.
    assert!(!text.contains("line 20"), "middle context should collapse");
}
