//! A settled step for the editor: writes and their diffs, reads, held and failed steps.

use super::*;
use serde_json::json;

fn label(tool: &str, path: &str) -> ToolLabel {
    agent::capabilities_core::tool_label(tool, &json!({ "path": path }))
}

fn diff_of(fields: &ToolCallUpdateFields) -> Option<(PathBuf, Option<String>, String)> {
    fields
        .content
        .iter()
        .flatten()
        .find_map(|content| match content {
            ToolCallContent::Diff(diff) => Some((
                diff.path.clone(),
                diff.old_text.clone(),
                diff.new_text.clone(),
            )),
            _ => None,
        })
}

/// A new file's diff has no old text and reads `Create`; a write that
/// replaced a file has its old text and reads `Edit`, as its card asked.
#[test]
fn a_write_creates_or_edits_by_what_it_replaced() {
    let created = json!({
        "code": "ok",
        "data": { "path": "b.rs", "created": true, "after": "new\n" },
    });
    let fields = settled(
        "write",
        &label("write", "b.rs"),
        &created.to_string(),
        None,
        Some(5),
        Some(Path::new("/work")),
    );
    assert_eq!(fields.title.as_deref(), Some("Create b.rs · 5ms"));
    assert_eq!(
        diff_of(&fields),
        Some((PathBuf::from("/work/b.rs"), None, "new\n".to_string()))
    );
    let replaced = json!({
        "code": "ok",
        "data": { "path": "b.rs", "created": false, "before": "old\n", "after": "new\n" },
    });
    let fields = settled(
        "write",
        &label("write", "b.rs"),
        &replaced.to_string(),
        None,
        Some(5),
        Some(Path::new("/work")),
    );
    assert_eq!(fields.title.as_deref(), Some("Edit b.rs · 5ms"));
    assert_eq!(
        diff_of(&fields),
        Some((
            PathBuf::from("/work/b.rs"),
            Some("old\n".to_string()),
            "new\n".to_string()
        ))
    );
}

/// A write of what the file already held sends no diff (not one from
/// nothing to empty) and its title says it changed nothing.
#[test]
fn a_write_that_changed_nothing_sends_no_diff_and_says_unchanged() {
    let unchanged = json!({
        "code": "ok",
        "summary": "UNCHANGED b.rs: it already has exactly this content",
        "data": { "path": "b.rs", "created": false, "unchanged": true },
    });
    let fields = settled(
        "write",
        &label("write", "b.rs"),
        &unchanged.to_string(),
        None,
        Some(5),
        Some(Path::new("/work")),
    );
    assert_eq!(
        fields.title.as_deref(),
        Some("Write b.rs · unchanged · 5ms")
    );
    assert_eq!(diff_of(&fields), None);
    assert_eq!(
        text_of(&fields),
        ["UNCHANGED b.rs: it already has exactly this content"]
    );
}

fn text_of(fields: &ToolCallUpdateFields) -> Vec<String> {
    fields
        .content
        .iter()
        .flatten()
        .filter_map(|content| match content {
            ToolCallContent::Content(content) => match &content.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn a_settled_read_is_titled_with_its_size_and_time() {
    let result = json!({ "code": "ok", "summary": "FILE a.rs", "data": { "lines": 3 } });
    let fields = settled(
        "read",
        &label("read", "a.rs"),
        &result.to_string(),
        None,
        Some(12),
        None,
    );
    assert_eq!(fields.title.as_deref(), Some("Read a.rs · 3 lines · 12ms"));
    assert_eq!(text_of(&fields), ["FILE a.rs"]);
}

#[test]
fn a_relative_diff_path_is_made_absolute_against_the_threads_folder() {
    assert_eq!(
        absolute("src/a.rs", Some(Path::new("/work"))),
        PathBuf::from("/work/src/a.rs")
    );
    assert_eq!(
        absolute("/elsewhere/a.rs", Some(Path::new("/work"))),
        PathBuf::from("/elsewhere/a.rs")
    );
    assert_eq!(absolute("a.rs", None), PathBuf::from("a.rs"));
}

/// A call the run held back is neither failed nor shown with the guard's
/// text for the model: ACP has no status for it, so it is `completed`
/// (the call is over; `failed` reads red in an editor), the title says
/// `held by lulu` where the size and time would be, and the content is
/// the notice for a person.
#[test]
fn a_held_step_is_completed_with_lulus_notice() {
    let refusal = agent::capabilities_core::error_envelope(
        "repeated call: you already made this exact `read` call and nothing has changed \
         since, so it was not run again. Use its result, or make a different call.",
    );
    let held = Some(Held::Repeated);
    let fields = settled(
        "read",
        &label("read", "a.rs"),
        &refusal,
        held,
        Some(2),
        None,
    );
    assert_eq!(fields.status, Some(ToolCallStatus::Completed));
    assert_eq!(fields.title.as_deref(), Some("Read a.rs · held by lulu"));
    assert_eq!(text_of(&fields), [Held::Repeated.notice()]);
    // The same words from a call that failed stay a failure with the
    // model's own text: the marker decides, not the text.
    let failed = settled(
        "read",
        &label("read", "a.rs"),
        &refusal,
        None,
        Some(2),
        None,
    );
    assert_eq!(failed.status, Some(ToolCallStatus::Failed));
    assert_ne!(text_of(&failed), text_of(&fields));
    // A call ACP never saw start is the same.
    let unstarted = unstarted(&refusal, held);
    assert_eq!(unstarted.status, Some(ToolCallStatus::Completed));
    assert_eq!(text_of(&unstarted), [Held::Repeated.notice()]);
}

#[test]
fn a_failed_step_shows_its_error_and_a_replay_has_no_time() {
    let result = json!({ "code": "error", "error": "no such file\nat a.rs" });
    let fields = settled(
        "read",
        &label("read", "a.rs"),
        &result.to_string(),
        None,
        None,
        None,
    );
    assert_eq!(fields.title.as_deref(), Some("Read a.rs"));
    assert_eq!(text_of(&fields), ["no such file\nat a.rs"]);
    assert_eq!(fields.status, Some(ToolCallStatus::Failed));
}
