use std::sync::{Arc, PoisonError};

use async_trait::async_trait;
use capabilities_core::{
    Capability, CapabilityContext, CapabilityKind, RequestEdit, SlashCmd, SlashCommandSpec,
    SlashOutcome,
};
use model::Tool;
use serde_json::Value;

use crate::policy::DEFAULT_TRUST_PROJECT_SKILLS;
use crate::presentation;
use crate::state::SkillsState;

#[derive(Clone, Default)]
pub struct SkillsCapability {
    pub(crate) state: Arc<SkillsState>,
}

#[async_trait]
impl Capability for SkillsCapability {
    fn name(&self) -> &'static str {
        "skills"
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Open
    }

    fn description(&self) -> &'static str {
        "Agent skills from your skill folders"
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![self.use_skill_tool()]
    }

    fn slash_commands(&self) -> &[SlashCmd] {
        &presentation::SKILLS_SLASH
    }

    fn dynamic_slash_commands(&self, ctx: &CapabilityContext) -> Vec<SlashCommandSpec> {
        presentation::dynamic_slash_commands(self, ctx)
    }

    fn bind_resources(&self, resources: &capabilities_core::CapabilityResources) {
        *self
            .state
            .workspace_dirs
            .write()
            .unwrap_or_else(PoisonError::into_inner) = resources.workspace_dirs();
    }

    fn configure(&self, cfg: &config::Config) {
        self.configure_state(cfg);
    }

    fn default_config(&self) -> serde_json::Map<String, Value> {
        let mut m = serde_json::Map::new();
        m.insert(
            "trust_project_skills".to_string(),
            Value::String(DEFAULT_TRUST_PROJECT_SKILLS.as_str().to_string()),
        );
        m
    }

    /// The session's Skills index goes at the end of its system prompt:
    /// its profile names the skill folders, and a session can change it.
    async fn before_request(&self, ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        if let Some(index) = presentation::index(self, ctx) {
            if !edit.system_suffix.is_empty() {
                edit.system_suffix.push_str("\n\n");
            }
            edit.system_suffix.push_str(&index);
        }
    }

    async fn handle_slash(&self, verb: &str, arg: &str, ctx: &CapabilityContext) -> SlashOutcome {
        presentation::handle_slash(self, verb, arg, ctx)
    }
}
