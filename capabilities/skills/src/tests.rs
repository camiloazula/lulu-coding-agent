use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{
    Capability, CapabilityContext, RequestHooks, SlashCommands, SlashOutcome, TurnHooks,
};
use model::{ApprovalDecision, ApprovalProvider, ResumeDecision, RiskFinding};
use serde_json::Value;

use crate::policy::TrustMode;
use crate::presentation::{parse_skills_subcommand, SkillsSubcommand};
use crate::tools::use_skill::UseSkillArgs;
use crate::{trust_key, Skill, SkillRoot, SkillsCapability, SkillsConfigExt, MAX_SKILL_BODY_BYTES};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

mod configure;
mod listing;
mod pins;
mod use_skill;

/// The Skills index a session that chose no profile gets.
fn index(capability: &SkillsCapability) -> Option<String> {
    crate::presentation::index(capability, &CapabilityContext::detached())
}

fn skill(root: SkillRoot, workspace: &Path, name: &str, description: &str, hash: &str) -> Skill {
    let dir = match root {
        SkillRoot::Global => workspace.join(name),
        SkillRoot::Project => workspace.join(".agents/skills").join(name),
    };
    Skill {
        name: name.to_string(),
        description: description.to_string(),
        body: "Body".to_string(),
        body_truncated: false,
        dir,
        root,
        folder: crate::skill::Folder::Convention,
        workspace: (root == SkillRoot::Project).then(|| workspace.to_path_buf()),
        content_hash: hash.to_string(),
    }
}

struct CountingApproval {
    calls: Arc<AtomicUsize>,
    decision: ApprovalDecision,
}

#[async_trait]
impl ApprovalProvider for CountingApproval {
    async fn approve(
        &self,
        _tool_name: &str,
        _args: &Value,
        _call_id: &str,
        _risks: &[RiskFinding],
    ) -> ApprovalDecision {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.decision.clone()
    }
}

fn ctx_with_approval(approval: Arc<dyn ApprovalProvider>) -> CapabilityContext {
    let mut ctx = CapabilityContext::detached();
    ctx.run.approval = approval;
    ctx
}

/// `path`, written as Unix writes an absolute one, as this platform does: on a
/// drive on Windows, where `/x` alone is no absolute path.
pub(crate) fn absolute(path: &str) -> String {
    if cfg!(windows) {
        format!("C:{path}")
    } else {
        path.to_string()
    }
}

/// A Lulu home of the test process's own, so no test reads or writes the
/// developer's `~/.lulu/skills`. Every test that discovers skills calls it
/// first; the first call picks the folder for the whole process.
pub(crate) fn scratch_home() -> &'static Path {
    static HOME: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let home = HOME.get_or_init(|| tempfile::tempdir().unwrap());
    let _ = config::StorageDirs::set_lulu_home_override(home.path());
    home.path()
}
