use std::collections::HashSet;
use std::sync::PoisonError;

use capabilities_core::{CapabilityContext, PluginSkillRoot, ToolIdentity};
use config::Profile;
use model::{ApprovalDecision, Decision};

use crate::capability::SkillsCapability;
use crate::config_access::SkillsConfigExt;
use crate::discovery;
use crate::skill::{Skill, SkillRoot};
use crate::trust::{
    session_grant_key, session_grants, skill_trust_key, switch_key, SkillTrustState,
};

pub(crate) const DEFAULT_TRUST_PROJECT_SKILLS: TrustMode = TrustMode::Prompt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrustMode {
    Prompt,
    Never,
}

impl TrustMode {
    const ALL: [Self; 2] = [Self::Prompt, Self::Never];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Never => "never",
        }
    }

    fn from_config(value: Option<&str>) -> Self {
        value
            .and_then(|raw| Self::ALL.into_iter().find(|mode| mode.as_str() == raw))
            .unwrap_or(DEFAULT_TRUST_PROJECT_SKILLS)
    }
}

impl Default for TrustMode {
    fn default() -> Self {
        DEFAULT_TRUST_PROJECT_SKILLS
    }
}

impl SkillsCapability {
    pub(crate) fn configure_state(&self, cfg: &config::Config) {
        // The plugins are asked under the config being applied, not what
        // they last configured: they configure after this capability does.
        *self
            .state
            .config
            .write()
            .unwrap_or_else(PoisonError::into_inner) = cfg.clone();
        self.state.replace_skills(discovery::discover_every_profile(
            cfg,
            &self.workspace_dirs(),
            &self.plugin_roots(),
        ));
        *self
            .state
            .default_profile
            .write()
            .unwrap_or_else(PoisonError::into_inner) = cfg.profile();
        *self
            .state
            .trust_mode
            .write()
            .unwrap_or_else(PoisonError::into_inner) =
            TrustMode::from_config(cfg.skills_trust_mode().as_deref());
        *self
            .state
            .trusted_pins
            .write()
            .unwrap_or_else(PoisonError::into_inner) = cfg.skills_trusted_pins();
        *self
            .state
            .off
            .write()
            .unwrap_or_else(PoisonError::into_inner) = cfg.skills_off();
    }

    /// Whether `skill` is on: not in the config's off list. An off skill is
    /// in no index, no `/name` and no `use_skill`.
    pub(crate) fn is_on(&self, skill: &Skill) -> bool {
        !self
            .state
            .off
            .read()
            .unwrap_or_else(PoisonError::into_inner)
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
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .is_some_and(|hash| hash == &skill.content_hash)
    }

    fn workspace_dirs(&self) -> std::sync::Arc<[std::path::PathBuf]> {
        self.state
            .workspace_dirs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The plugins whose skills are read: the ones the plugins capability
    /// says are on and trusted under the config last applied. None when it is
    /// not loaded.
    fn plugin_roots(&self) -> Vec<PluginSkillRoot> {
        let provider = self
            .state
            .plugin_roots
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        provider.map_or_else(Vec::new, |roots| roots.skill_roots(&self.config()))
    }

    /// The config last applied: the folders and the plugins a reload reads
    /// are the ones it says.
    fn config(&self) -> config::Config {
        self.state
            .config
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The profile the session in `ctx` uses: its own choice, else the
    /// configured one.
    pub(crate) fn profile(&self, ctx: &CapabilityContext) -> Profile {
        ctx.session_state.profile(self.state.default_profile())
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
        if session_grants(ctx)
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&key)
        {
            SkillTrustState::Session
        } else {
            SkillTrustState::Untrusted
        }
    }

    fn trust_mode(&self) -> TrustMode {
        *self
            .state
            .trust_mode
            .read()
            .unwrap_or_else(PoisonError::into_inner)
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
            .unwrap_or_else(PoisonError::into_inner)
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
        match &ctx.call_decision {
            Some(Decision::Approve | Decision::ApproveWith { .. }) => return Ok(()),
            Some(Decision::Deny { reason }) => return Err(reason.clone()),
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
            .approval
            .approve(
                ToolIdentity::UseSkill.as_str(),
                &args,
                &ctx.tool_call_id,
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
                    .unwrap_or_else(PoisonError::into_inner)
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
            .unwrap_or_else(PoisonError::into_inner)
            .insert(profile, skills);
    }
}
