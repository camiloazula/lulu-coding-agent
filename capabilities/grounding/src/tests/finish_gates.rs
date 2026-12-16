#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use capabilities_core::{FinishHooks, ToolResultHooks, TurnHooks};
use serde_json::json;

mod changes;
mod counts;
mod failures;
mod ledger;
mod order;
mod partial_reads;
mod shell_counts;

/// One tool call the capability hears about, as the run loop reports it.
async fn heard(capability: &GroundingCapability, tool: &str, args: Value, result: &str) {
    capability
        .after_tool(
            &CapabilityContext::detached(),
            tool,
            &args,
            &mut result.to_string(),
        )
        .await;
}

const OK: &str = r#"{"code":"ok"}"#;

/// A `bash` call that ran `command` and exited `exit`.
async fn ran(capability: &GroundingCapability, command: &str, exit: i32) {
    let result = json!({"code": "ok", "data": {"exit": exit, "output": "out"}}).to_string();
    heard(capability, "bash", json!({ "command": command }), &result).await;
}

async fn verdict(capability: &GroundingCapability, answer: &str) -> OutputVerdict {
    capability
        .before_finish(&CapabilityContext::detached(), answer)
        .await
}

const UNVERIFIED_CHANGE: &str =
    "You said it works, but nothing was run after your last change. Run it (the \
                   test, the build or the program) and say what the result was, or say in your \
                   answer that you did not verify it.";

/// The bounce for a failed check whose code changed after it (the
/// changed-after-failure check).
fn failed_check_changed_since(command: &str) -> String {
    format!(
        "You said it works, but `{command}` failed and has not been run since your last change. Run \
         it again and say what the result was, or say in your answer that you did not verify it."
    )
}

/// Grounding after one `tool` search for `pattern` that found `count` hits,
/// `truncated` when it stopped at its limit.
async fn searched(tool: &str, pattern: &str, count: usize, truncated: bool) -> GroundingCapability {
    let capability = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    let mut r = json!({
        "code": "ok",
        "data": {"count": count, "truncated": truncated, "hits": [], "files_scanned": 4}
    })
    .to_string();
    capability
        .after_tool(&ctx, tool, &json!({"pattern": pattern}), &mut r)
        .await;
    capability
}

/// A `bash` call that ran `command` and printed `output`, `clamped` when the
/// run loop cut the middle out of it.
async fn printed(capability: &GroundingCapability, command: &str, output: &str, clamped: bool) {
    let result = json!({
        "code": if clamped { "truncated" } else { "ok" },
        "data": {"exit": 0, "output": output, "truncated": clamped}
    })
    .to_string();
    heard(capability, "bash", json!({ "command": command }), &result).await;
}

fn is_retry(verdict: &OutputVerdict) -> bool {
    matches!(verdict, OutputVerdict::Retry(_))
}
