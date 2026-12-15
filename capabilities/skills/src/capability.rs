//! The skills capability: its type, `impl Capability`, its turn, request and slash command
//! hooks, how it configures, trusts and looks up a skill, and the `use_skill` tool.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{
    workspace_fs, Capability, CapabilityContext, CapabilityKind, Hooks, PluginSkillRoot,
    RequestEdit, RequestHooks, SlashCmd, SlashCommandSpec, SlashCommands, SlashOutcome,
    ToolIdentity, ToolResponse, TurnFrozen, TurnHooks,
};
use config::Profile;
use model::{ApprovalDecision, ResumeDecision, Tool};
use serde_json::Value;
use tool_macro::tool;

use crate::config_access::SkillsConfigExt;
use crate::discovery;
use crate::policy::{TrustMode, DEFAULT_TRUST_PROJECT_SKILLS};
use crate::presentation::{self, format_skills_list};
use crate::skill::{Skill, SkillRoot};
use crate::state::SkillsState;
use crate::tools::use_skill::{read_utf8_capped, UseSkillArgs, UseSkillData};
use crate::trust::{
    session_grant_key, session_grants, skill_trust_key, switch_key, SkillTrustState, STATE_OWNER,
};

/// The session-state key of the Skills index frozen for a turn.
const INDEX_KEY: &str = "index";

#[derive(Clone, Default)]
pub struct SkillsCapability {
    pub(crate) state: Arc<SkillsState>,
}

impl Capability for SkillsCapability {
    fn name(&self) -> &'static str {
        crate::ID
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
impl TurnHooks for SkillsCapability {
    async fn after_turn(&self, ctx: &CapabilityContext) {
        TurnFrozen::thaw(ctx, STATE_OWNER, INDEX_KEY);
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

impl SkillsCapability {
    pub(crate) fn configure_state(&self, cfg: &config::Config) {
        // The plugins are asked under the config being applied, not what
        // they last configured: they configure after this capability does.
        *self.state.config.write().recover_poisoned() = cfg.clone();
        self.state.replace_skills(discovery::discover_every_profile(
            cfg,
            &self.workspace_dirs(),
            &self.plugin_roots(),
        ));
        *self.state.default_profile.write().recover_poisoned() = cfg.profile();
        *self.state.trust_mode.write().recover_poisoned() =
            TrustMode::from_config(cfg.skills_trust_mode().as_deref());
        *self.state.trusted_pins.write().recover_poisoned() = cfg.skills_trusted_pins();
        *self.state.off.write().recover_poisoned() = cfg.skills_off();
    }

    /// Whether `skill` is on: not in the config's off list. An off skill is
    /// in no index, no `/name` and no `use_skill`.
    pub(crate) fn is_on(&self, skill: &Skill) -> bool {
        !self
            .state
            .off
            .read()
            .recover_poisoned()
            .contains(&switch_key(skill))
    }

    pub(crate) fn is_visible(&self, skill: &Skill) -> bool {
        skill.root == SkillRoot::Global || self.is_durably_trusted(skill)
    }

    fn is_durably_trusted(&self, skill: &Skill) -> bool {
        let Some(key) = skill_trust_key(skill) else {
            return false;
        };
        self.state
            .trusted_pins
            .read()
            .recover_poisoned()
            .get(&key)
            .is_some_and(|hash| hash == &skill.content_hash)
    }

    fn workspace_dirs(&self) -> Arc<[std::path::PathBuf]> {
        self.state.workspace_dirs.read().recover_poisoned().clone()
    }

    /// The plugins whose skills are read: the ones the plugins capability
    /// says are on and trusted under the config last applied. None when it is
    /// not loaded.
    fn plugin_roots(&self) -> Vec<PluginSkillRoot> {
        let provider = self.state.plugin_roots.read().recover_poisoned().clone();
        provider.map_or_else(Vec::new, |roots| roots.skill_roots(&self.config()))
    }

    /// The config last applied: the folders and the plugins a reload reads
    /// are the ones it says.
    fn config(&self) -> config::Config {
        self.state.config.read().recover_poisoned().clone()
    }

    /// The profile the session in `ctx` uses: its own choice, else the
    /// configured one.
    pub(crate) fn profile(&self, ctx: &CapabilityContext) -> Profile {
        ctx.session.state.profile(self.state.default_profile())
    }

    /// The skills of the session in `ctx`: its profile's.
    pub(crate) fn skills(&self, ctx: &CapabilityContext) -> Vec<Skill> {
        self.state.skills_of(self.profile(ctx))
    }

    pub(crate) fn lookup_skill(&self, ctx: &CapabilityContext, name: &str) -> Option<Skill> {
        self.skills(ctx)
            .into_iter()
            .find(|skill| skill.name == name)
    }

    pub(crate) fn skill_names(&self, ctx: &CapabilityContext) -> Vec<String> {
        self.skills(ctx)
            .into_iter()
            .map(|skill| skill.name)
            .collect()
    }

    /// Rediscover every profile's skills, reporting the change in the
    /// session in `ctx`'s profile. Its Skills index follows from the next
    /// request.
    pub(crate) fn reload_message(&self, ctx: &CapabilityContext) -> String {
        let before: HashSet<String> = self.skill_names(ctx).into_iter().collect();
        self.state.replace_skills(discovery::discover_every_profile(
            &self.config(),
            &self.workspace_dirs(),
            &self.plugin_roots(),
        ));
        let after: HashSet<String> = self.skill_names(ctx).into_iter().collect();
        let added = after.difference(&before).count();
        let removed = before.difference(&after).count();
        format!(
            "Reloaded skills: {added} added, {removed} removed. The Skills index follows from the next request."
        )
    }

    pub(crate) fn trust_state(&self, ctx: &CapabilityContext, skill: &Skill) -> SkillTrustState {
        if skill.root == SkillRoot::Global || self.is_durably_trusted(skill) {
            return SkillTrustState::Trusted;
        }
        let Some(key) = session_grant_key(skill) else {
            return SkillTrustState::Untrusted;
        };
        if session_grants(ctx).read().recover_poisoned().contains(&key) {
            SkillTrustState::Session
        } else {
            SkillTrustState::Untrusted
        }
    }

    fn trust_mode(&self) -> TrustMode {
        *self.state.trust_mode.read().recover_poisoned()
    }

    pub(crate) async fn ensure_skill_trusted(
        &self,
        ctx: &CapabilityContext,
        skill: &Skill,
    ) -> Result<(), String> {
        if skill.root == SkillRoot::Global || self.is_durably_trusted(skill) {
            return Ok(());
        }
        let grant_key = session_grant_key(skill).unwrap_or_else(|| {
            format!(
                "{}:{}:{}",
                skill.dir.display(),
                skill.name,
                skill.content_hash
            )
        });
        if session_grants(ctx)
            .read()
            .recover_poisoned()
            .contains(&grant_key)
        {
            return Ok(());
        }

        if self.trust_mode() == TrustMode::Never {
            return Err(format!(
                "The project skill `{}` is not trusted by the user, so it did not load. Do the task without it, and say in your answer that the user can trust it in /skills.",
                skill.name
            ));
        }

        // In a resumed run the caller may already have answered this very
        // call: that answer is the trust prompt's answer, for this call only
        // (it grants nothing for the session), and no channel is asked. It
        // answers only a prompt, so `never` mode above still refuses.
        match &ctx.call.decision {
            Some(ResumeDecision::Approve | ResumeDecision::ApproveWith { .. }) => return Ok(()),
            Some(ResumeDecision::Deny { reason }) => return Err(reason.clone()),
            None => {}
        }

        // `name` labels the call as `use_skill` declares it (`Use review
        // skill`); `skill` is what an allow for the session covers.
        let args = serde_json::json!({
            "name": skill.name,
            "skill": skill.name,
            "root": skill.root.as_str(),
            "directory": skill.dir.display().to_string(),
            "content_hash": skill.content_hash,
        });
        match ctx
            .run.approval
            .approve(
                ToolIdentity::UseSkill.as_str(),
                &args,
                &ctx.call.id,
                &[],
            )
            .await
        {
            // `Allow once` trusts this call only; `Allow <skill> for this
            // session` grants this skill (at this hash) for the session.
            ApprovalDecision::Allow => Ok(()),
            ApprovalDecision::AllowForSession => {
                session_grants(ctx)
                    .write()
                    .recover_poisoned()
                    .insert(grant_key);
                Ok(())
            }
            ApprovalDecision::Deny(reason) => Err(reason),
            // A tool handler cannot end the run to wait for a decision, so
            // a channel that can only defer is a refusal here.
            ApprovalDecision::Defer => Err(format!(
                "The project skill `{}` needs the user's approval and this run has nobody to ask, so it did not load. Do the task without it, and say in your answer what you could not do.",
                skill.name
            )),
        }
    }

    /// Test inventory: `skills` for the default profile.
    #[cfg(test)]
    pub(crate) fn set_test_skills(&self, skills: Vec<Skill>) {
        self.set_test_skills_for(config::DEFAULT_PROFILE, skills);
    }

    /// Test inventory: `skills` for `profile`, keeping the other profiles'.
    #[cfg(test)]
    pub(crate) fn set_test_skills_for(&self, profile: Profile, skills: Vec<Skill>) {
        self.state
            .skills
            .write()
            .recover_poisoned()
            .insert(profile, skills);
    }
}

impl SkillsCapability {
    pub(crate) fn list_message(&self, ctx: &CapabilityContext) -> String {
        let skills = self.skills(ctx);
        format_skills_list(&skills, |skill| self.trust_state(ctx, skill))
    }
}

impl SkillsCapability {
    #[tool(
        name = "use_skill",
        canonical,
        description = "Load a skill — a reusable procedural guide. Pass the skill name from the Skills list; optionally pass `file` to fetch a support file the skill references.",
        read_only,
        // Deferred: the skills index in the prompt already lists every name
        // this tool takes, so a call by name needs no schema; the tool-search
        // note still names the tool every request.
        deferred
    )]
    #[tracing::instrument(
        name = "tool.use_skill",
        skip_all,
        fields(skill.name = %args.name, skill.file = ?args.file)
    )]
    pub(crate) async fn use_skill(
        &self,
        ctx: CapabilityContext,
        args: UseSkillArgs,
    ) -> Result<ToolResponse<UseSkillData>, String> {
        let skill = self.lookup_skill(&ctx, &args.name).ok_or_else(|| {
            let names = self
                .skills(&ctx)
                .into_iter()
                .filter(|skill| self.is_on(skill))
                .map(|skill| skill.name)
                .collect::<Vec<_>>()
                .join(", ");
            if names.is_empty() {
                format!(
                    "There is no skill named `{}`, and no other skill either. Do the task without one.",
                    args.name
                )
            } else {
                format!(
                    "There is no skill named `{}`. The skills are: {names}.",
                    args.name
                )
            }
        })?;
        // `off_words` is for the person who typed `/name`; the model cannot
        // open `/skills`, so it is told what to do instead.
        if !self.is_on(&skill) {
            return Err(format!(
                "The `{}` skill is switched off, so it did not load. Do the task without it, and say in your answer that the skill is off.",
                skill.name
            ));
        }
        self.ensure_skill_trusted(&ctx, &skill).await?;

        match args.file {
            None => {
                let content = format!(
                    "Skill: {}\nDirectory: {}\n\n{}",
                    skill.name,
                    skill.dir.display(),
                    skill.body
                );
                let truncated = skill.body_truncated;
                let skill_md = skill.dir.join("SKILL.md");
                let summary = if truncated {
                    format!(
                        "Loaded skill '{}' (body cut at the size limit; read the rest in line ranges from {})",
                        skill.name,
                        skill_md.display()
                    )
                } else {
                    format!("Loaded skill '{}'.", skill.name)
                };
                let data = UseSkillData {
                    name: skill.name,
                    root: skill.root.as_str().to_string(),
                    path: skill.dir.display().to_string(),
                    content,
                };
                Ok(if truncated {
                    ToolResponse::truncated(
                        summary,
                        data,
                        format!(
                            "Only the first part of the skill was loaded. For the rest, call \
                             `read` with `path` {} and a `start_line` and `end_line`.",
                            skill_md.display()
                        ),
                    )
                } else {
                    ToolResponse::ok(summary, data)
                })
            }
            Some(file) => {
                let rel = Path::new(&file);
                let opened = workspace_fs::open_file_nofollow(&skill.dir, rel, "skills")
                    .map_err(|error| format!("Could not read skill file '{file}': {error}"))?;
                let (content, truncated) = read_utf8_capped(opened)?;
                let data = UseSkillData {
                    name: skill.name.clone(),
                    root: skill.root.as_str().to_string(),
                    path: skill.dir.join(&file).display().to_string(),
                    content,
                };
                if truncated {
                    let next = format!(
                        "Only the first part of the file was loaded. For the rest, call `read` \
                         with `path` {} and a `start_line` and `end_line`.",
                        data.path
                    );
                    Ok(ToolResponse::truncated(
                        format!("Loaded truncated skill support file '{file}'."),
                        data,
                        next,
                    ))
                } else {
                    Ok(ToolResponse::ok(
                        format!("Loaded skill support file '{file}'."),
                        data,
                    ))
                }
            }
        }
    }
}
