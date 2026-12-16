#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use capabilities_core::budget::WindowPlan;
use capabilities_core::history::{self, HistoryEvent, HistoryKind};
use capabilities_core::spill::{self, SpillEntry};
use capabilities_core::{
    Capability, CapabilityContext, CapabilityKind, CapabilityResources, Lifecycle, Provided,
    RequestEdit, RequestHooks, SessionLayout, SessionMemory, SessionMeta,
};
use model::Message;

use crate::backend::FileMemory;
use crate::recall::spill_block;
use crate::{BackendKind, MemoryCapability, CAPABILITY_NAME};

mod backend;
mod lookup;
mod sessions;
mod spill_block;
mod sweep;
mod task_state;

const SESSION: &str = "test-session";

fn layout(session_id: &str) -> SessionLayout {
    SessionLayout::under(Path::new(".lulu/sessions"), session_id).unwrap()
}

fn spill_path(name: &str) -> String {
    format!(".lulu/sessions/{SESSION}/tool-cache/{name}.txt")
}

fn manifest_entry(id: &str, path: &str, first: &str) -> String {
    manifest_entry_for(id, path, first, "bash", SESSION)
}

fn manifest_entry_for(id: &str, path: &str, first: &str, tool: &str, session: &str) -> String {
    SpillEntry {
        version: 1,
        record_id: format!("record-{id}"),
        session_id: session.into(),
        run_id: "test-run".into(),
        call_id: id.into(),
        tool: tool.into(),
        path: path.into(),
        total_chars: 9000,
        head_chars: 2000,
        tail_chars: 1000,
        first_line: first.into(),
        provenance: None,
    }
    .to_line()
    .unwrap()
}

fn write_manifest(workspace: &Path, lines: &[String]) {
    let layout = layout(SESSION);
    std::fs::create_dir_all(workspace.join(&layout.tool_cache)).unwrap();
    std::fs::write(workspace.join(&layout.manifest), lines.join("\n")).unwrap();
}

async fn run_before_request(
    capability: &MemoryCapability,
    ctx: &CapabilityContext,
) -> Vec<Message> {
    let mut messages = vec![Message::user("question")];
    let mut system_suffix = String::new();
    let mut tool_defs = Vec::new();
    let mut edit = RequestEdit {
        messages: &mut messages,
        system_suffix: &mut system_suffix,
        tool_defs: &mut tool_defs,
    };
    capability.before_request(ctx, &mut edit).await;
    messages
}

fn session_ctx(
    capability: &MemoryCapability,
    workspace: &Path,
    session_id: &str,
) -> CapabilityContext {
    let mut ctx = CapabilityContext::detached();
    ctx.session.id = Arc::from(session_id);
    ctx.session.workspace_dirs = Arc::from([workspace.to_path_buf()]);
    ctx.session.memory = Some(capability.session_memory());
    ctx.model.limits = model::ModelLimits::with_window(100_000, model::LimitSource::Engine);
    ctx
}
