use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{
    Capability, CapabilityContext, CapabilityKind, Hooks, RequestEdit, RequestHooks, SlashCmd,
    SlashCommandSpec, SlashCommands, SlashOutcome, TurnFrozen, TurnHooks,
};
use model::Tool;
use serde_json::Value;

use crate::policy::DEFAULT_TRUST_PROJECT_SKILLS;
use crate::presentation;
use crate::state::SkillsState;
use crate::trust::STATE_OWNER;

/// The session-state key of the Skills index frozen for a turn.
const INDEX_KEY: &str = "index";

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

    fn bind_resources(&self, resources: &capabilities_core::CapabilityResources) {
        *self.state.workspace_dirs.write().recover_poisoned() = resources.workspace_dirs();
        *self.state.plugin_roots.write().recover_poisoned() = resources.plugin_skill_roots();
    }

    fn configure(&self, cfg: &config::Config) {
        self.configure_state(cfg);
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn default_config(&self) -> serde_json::Map<String, Value> {
        let mut m = serde_json::Map::new();
        m.insert(
            "trust_project_skills".to_string(),
            Value::String(DEFAULT_TRUST_PROJECT_SKILLS.as_str().to_string()),
        );
        m
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            turn: Some(self),
            request: Some(self),
            slash: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait]
impl RequestHooks for SkillsCapability {
    /// The session's Skills index goes at the end of its system prompt:
    /// its profile names the skill folders, and a session can change it.
    ///
    /// It is fixed at the turn's first request: a skill discovered or a
    /// profile changed mid-turn must not change the system text, which an
    /// engine caches. The next turn lists what the session has by then.
    async fn before_request(&self, ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        let index = TurnFrozen::text(ctx, STATE_OWNER, INDEX_KEY, || {
            presentation::index(self, ctx).unwrap_or_default()
        });
        edit.append_system_context(&index);
    }
}

#[async_trait]
impl TurnHooks for SkillsCapability {
    async fn after_turn(&self, ctx: &CapabilityContext) {
        TurnFrozen::thaw(ctx, STATE_OWNER, INDEX_KEY);
    }
}

#[async_trait]
impl SlashCommands for SkillsCapability {
    fn slash_commands(&self) -> &[SlashCmd] {
        &presentation::SKILLS_SLASH
    }

    fn dynamic_slash_commands(&self, ctx: &CapabilityContext) -> Vec<SlashCommandSpec> {
        presentation::dynamic_slash_commands(self, ctx)
    }

    async fn handle_slash(&self, verb: &str, arg: &str, ctx: &CapabilityContext) -> SlashOutcome {
        presentation::handle_slash(self, verb, arg, ctx)
    }
}
