//! A settled step as the editor sees it (design spec §9.6, §9.7): the
//! `tool_call_update` that ends a tool call, live or replayed. Its title is
//! the step's words and meta (`Read src/main.rs · 112 lines · 12ms`), an
//! edit or a new file carries its diff, and a failure the rows the TUI's
//! `└` lines show. The words come from `agent::present`.

use std::path::{Path, PathBuf};

use agent::capabilities_core::ToolIdentity;
use agent::present::{self, Step};
use agent::turn::steps;
use agent::{Held, ToolLabel};
use agent_client_protocol::schema::v1::Diff;

use super::{
    translate, Content, ContentBlock, TextContent, ToolCallContent, ToolCallStatus,
    ToolCallUpdateFields,
};

/// The update that ends the call to `name`, labelled `label` when it
/// started, whose `result` is the tool's envelope. `held` says the run itself
/// refused to run the call: ACP has no status for that, and the closest
/// neutral one is `completed` (the call is over and nothing failed; `failed`
/// reads red in an editor), with `held by lulu` in the title and the notice
/// for a person as the content, in place of the guard's text for the model.
/// `elapsed_ms` is the call's time (a replay has none); `cwd` is the thread's working
/// directory, against which a diff's relative path is made absolute, as ACP
/// asks.
pub(super) fn settled(
    name: &str,
    label: &ToolLabel,
    result: &str,
    held: Option<Held>,
    elapsed_ms: Option<u64>,
    cwd: Option<&Path>,
) -> ToolCallUpdateFields {
    // What the run says of the call wins over what its text looks like.
    let failed = held.is_none() && agent::capabilities_core::is_error_result(result);
    let identity = ToolIdentity::parse(name);
    let step = steps::present_step(name);
    let change = identity.and_then(|tool| present::file_change(tool, result));
    // A write that replaced a file reads `Edit`, as its card asked (§9.7).
    let words = match &change {
        Some(change) if identity == Some(ToolIdentity::Write) && change.before.is_some() => {
            ToolLabel {
                verb: ToolIdentity::Edit.display().verb.into_owned(),
                target: label.target.clone(),
            }
            .text()
        }
        // A write that changed nothing creates nothing (`present::settled_verb`).
        _ => ToolLabel {
            verb: present::settled_verb(name, &label.verb, Some(result)),
            target: label.target.clone(),
        }
        .text(),
    };
    let meta = match held {
        Some(_) => present::HELD_META.to_string(),
        None => present::meta(step, failed, result, elapsed_ms),
    };
    let title = present::with_meta(&words, &meta);
    let content = match change {
        Some(change) => ToolCallContent::Diff(
            Diff::new(absolute(&change.path, cwd), change.after).old_text(change.before),
        ),
        None => match held {
            Some(held) => ToolCallContent::Content(Content::new(ContentBlock::Text(
                TextContent::new(held.notice()),
            ))),
            None => text_content(step, failed, result),
        },
    };
    ToolCallUpdateFields::new()
        .status(if failed {
            ToolCallStatus::Failed
        } else {
            ToolCallStatus::Completed
        })
        .title(title)
        .content(vec![content])
}

/// The update that ends a call ACP never saw start: its status and its
/// result's summary, with no title to add the meta to.
pub(super) fn unstarted(result: &str, held: Option<Held>) -> ToolCallUpdateFields {
    let failed = held.is_none() && agent::capabilities_core::is_error_result(result);
    ToolCallUpdateFields::new()
        .status(if failed {
            ToolCallStatus::Failed
        } else {
            ToolCallStatus::Completed
        })
        .content(vec![ToolCallContent::Content(Content::new(
            ContentBlock::Text(TextContent::new(match held {
                Some(held) => held.notice().to_string(),
                None => translate::tool_result_summary(result),
            })),
        ))])
}

/// What a step with no diff shows: a failure's rows, else the result's
/// summary; the user's own `!cmd` shows the rows of what it printed, as the
/// TUI does.
fn text_content(step: Step, failed: bool, result: &str) -> ToolCallContent {
    let rows = if failed || step == Step::Shell {
        present::output(step, failed, result)
    } else {
        Vec::new()
    };
    let text = if rows.is_empty() {
        translate::tool_result_summary(result)
    } else {
        rows.into_iter()
            .map(|row| row.text)
            .collect::<Vec<_>>()
            .join("\n")
    };
    ToolCallContent::Content(Content::new(ContentBlock::Text(TextContent::new(text))))
}

/// `path` as ACP's diff names a file: absolute, against `cwd` when it is
/// relative and a working directory is known.
fn absolute(path: &str, cwd: Option<&Path>) -> PathBuf {
    let path = Path::new(path);
    match cwd {
        Some(cwd) if path.is_relative() => cwd.join(path),
        _ => path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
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
}
