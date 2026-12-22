//! Tests of the permission gate, one file per topic, and the fixtures they share.

use super::*;
use async_trait::async_trait;
use capabilities_core::{CapabilityContext, DeniedApproval, ToolGate, ToolGates};
use model::{ApprovalDecision, ApprovalProvider, ResumeDecision, RiskFinding};
use serde_json::Value;

mod addresses;
mod auto;
mod bash_lines;
mod fetches;
mod files;
mod gate;
mod modes;
mod secret_answers;
mod secrets;
mod session_rules;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A context whose approval channel records how many times it was asked and
/// always allows — lets us assert whether a call reached the prompt path.
struct CountingApproval {
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl ApprovalProvider for CountingApproval {
    async fn approve(
        &self,
        _tool: &str,
        _args: &Value,
        _call_id: &str,
        _risks: &[RiskFinding],
    ) -> ApprovalDecision {
        self.calls.fetch_add(1, Ordering::SeqCst);
        ApprovalDecision::Allow
    }
}

fn ctx_with(approval: Arc<dyn ApprovalProvider>) -> CapabilityContext {
    let mut ctx = CapabilityContext::detached();
    ctx.run.approval = approval;
    ctx
}

/// `ctx` for a call of `tool`, with what the tools lulu ships declare a
/// guard reads in their arguments (`model::ToolDef::guarded`), as the
/// run loop puts it on the context from the tool's definition. A test
/// gates a call by its name with no tool registered, so the declaration
/// is spelled here; each capability's own tests pin that it declares it.
pub(crate) fn for_call(ctx: &CapabilityContext, tool: &str) -> CapabilityContext {
    use model::GuardedArg;
    let mut ctx = ctx.clone();
    ctx.call.guarded = match tool {
        "web_fetch" | "mcp__pages__open" => vec![GuardedArg::address("url")],
        "describe_image" => vec![GuardedArg::path_read("path")],
        "type_text" => vec![GuardedArg::text("text")],
        _ => Vec::new(),
    };
    ctx
}

/// Put `ctx`'s session in `mode`, as `SetSessionSetting` does.
fn in_mode(ctx: &CapabilityContext, mode: Mode) {
    ctx.session
        .state
        .set_live_setting(MODE_SETTING, mode.as_str());
}

/// A model that always answers with a fixed reply — the classifier stub.
struct ScriptedModel {
    reply: &'static str,
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl model::Model for ScriptedModel {
    fn name(&self) -> &'static str {
        "scripted"
    }
    async fn complete(
        &self,
        _request: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(model::CompletionResponse {
            message: model::Message::assistant_text(self.reply.to_string()),
            usage: model::Usage::default(),
            stop_reason: model::StopReason::EndTurn,
        })
    }
    fn stream(&self, _request: model::CompletionRequest) -> model::BoxStream {
        unreachable!("the classifier uses complete()")
    }
}

/// A file of a temporary folder, as a file tool is given it: the guard's on
/// Windows is the user's, where `/tmp` is a folder of the drive.
pub(crate) fn scratch_file() -> String {
    if cfg!(windows) {
        std::env::temp_dir()
            .join("scratch.json")
            .display()
            .to_string()
    } else {
        "/tmp/scratch.json".to_string()
    }
}

/// Real folders the guard does not count as temporary (it judges a path
/// under the system's temporary folder harmless, workspace or not): `app`
/// and `lib`, made, and `other`, a path beside them that is not made.
/// They live under the build's `target`, which is ignored, for as long
/// as the returned guard.
fn folders_outside_temp() -> (
    tempfile::TempDir,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let target = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    std::fs::create_dir_all(&target).expect("the build's target folder");
    let root = tempfile::Builder::new()
        .prefix("permission-sources-")
        .tempdir_in(&target)
        .expect("a folder under target");
    let base = dunce::canonicalize(root.path()).expect("a real folder");
    let (app, lib) = (base.join("app"), base.join("lib"));
    for folder in [&app, &lib] {
        std::fs::create_dir(folder).expect("a source folder");
    }
    (root, app, lib, base.join("other"))
}
