//! A settled step as the editor sees it: the
//! `tool_call_update` that ends a tool call, live or replayed. Its title is
//! the step's words and meta (`Read src/main.rs · 112 lines · 12ms`), an
//! edit or a new file carries its diff, and a failure the rows the TUI's
//! `└` lines show. The words come from `agent::present`.

use std::path::{Path, PathBuf};

use agent::capabilities_core::ToolIdentity;
use agent::present::{self, StepSource};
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
    // A write that replaced a file reads `Edit`, as its card asked.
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
fn text_content(step: StepSource, failed: bool, result: &str) -> ToolCallContent {
    let rows = if failed || step == StepSource::Shell {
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
/// relative and a working directory is known. A tool spells a path with `/`;
/// on Windows the editor is given `\` throughout.
fn absolute(path: &str, cwd: Option<&Path>) -> PathBuf {
    let path = Path::new(path);
    let whole = match cwd {
        Some(cwd) if path.is_relative() => cwd.join(path),
        _ => path.to_path_buf(),
    };
    if cfg!(windows) {
        whole.components().collect()
    } else {
        whole
    }
}

#[cfg(test)]
mod tests;
