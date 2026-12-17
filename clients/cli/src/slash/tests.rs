use super::*;
use crate::app::{App, PendingMsg};
use crate::panels;
use crate::turn::TurnBlock;
use agent::capabilities_core::{SlashCommandSpec, SlashOutcome};
use agent::AgentOp;
use capability_permission::PermissionConfigExt;
use capability_skills::SkillsConfigExt;
use std::sync::Arc;
use tokio::sync::mpsc;

use super::dispatch::apply_outcome;
use super::session_commands::{delete_session, remove_worktree};

fn write_project_skill(workspace: &std::path::Path, name: &str, description: &str) {
    let dir = workspace.join(".agents/skills").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {description}\n---\nBody\n"),
    )
    .unwrap();
}

/// An app talking to session `current`, with saved sessions `(id, first
/// message)` in a file memory under `home`.
async fn app_with_sessions(
    home: &tempfile::TempDir,
    current: Option<&str>,
    saved: &[(&str, &str)],
) -> (App, Arc<capability_memory::FileMemory>) {
    use agent::capabilities_core::SessionMemory as _;
    let memory = Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
    for (id, first) in saved {
        memory
            .save_transcript(id, &[agent::Message::user(*first)], "m", "/w")
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
    }
    let app = App::new_with_runtime_capabilities(crate::app::AppSeed {
        model: Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        cfg: Arc::new(crate::app::test_config()),
        global_cfg: Arc::new(crate::app::test_config()),
        session_id: current.map(str::to_string),
        slash_commands: vec![],
        workspace_dirs: Arc::from([]),
        capabilities: crate::app::CapabilityHandles::new(
            capability_mcp::McpCapability::shared(),
            memory.clone(),
            Arc::default(),
        ),
    });
    (app, memory)
}

mod chips;
mod dispatch;
mod forms;
mod model;
mod panel_commands;
mod sessions;
mod skill_commands;
mod thinking;
mod verbs;
