#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use crate::feedback::render_reads;
use async_trait::async_trait;
use capabilities_core::{
    FinishHooks, RequestEdit, RequestHooks, ToolGates, ToolResultHooks, TurnHooks,
};
use serde_json::json;
use std::time::Duration;

mod edits;
mod install;

/// A temporary workspace holding the (existing) `files`, and a context rooted
/// in it: the test-file refusal only concerns a file that is there.
fn workspace_with(files: &[&str]) -> (tempfile::TempDir, CapabilityContext) {
    let dir = tempfile::tempdir().expect("workspace");
    for file in files {
        let path = dir.path().join(file);
        std::fs::create_dir_all(path.parent().expect("a folder")).unwrap();
        std::fs::write(path, "x\n").unwrap();
    }
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
    (dir, ctx)
}

/// The package names `command` asks the registries about.
fn named(command: &str) -> Vec<String> {
    parse_install_packages(command)
        .into_iter()
        .map(|(_, name)| name)
        .collect()
}

/// A registry that says which packages exist and remembers what it was asked.
struct Registry {
    missing: Vec<String>,
    asked: Mutex<Vec<String>>,
}

impl Registry {
    fn new(missing: &[&str]) -> Arc<Self> {
        Arc::new(Self {
            missing: missing.iter().map(ToString::to_string).collect(),
            asked: Mutex::new(Vec::new()),
        })
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

#[async_trait]
impl PackageRegistry for Registry {
    async fn exists(&self, _ecosystem: Ecosystem, name: &str) -> Option<bool> {
        self.asked.lock().unwrap().push(name.to_string());
        Some(!self.missing.iter().any(|missing| missing == name))
    }
}

async fn install_gate(registry: &Arc<Registry>, command: &str) -> ToolGate {
    let capability = GroundingCapability::with_registry(registry.clone());
    let ctx = CapabilityContext::detached();
    let mut args = json!({ "command": command });
    capability
        .before_tool_egress(&ctx, "bash", false, &mut args)
        .await
}
