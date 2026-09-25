use std::collections::HashSet;
use std::sync::PoisonError;

use capabilities_core::CapabilityContext;
use model::{ApprovalDecision, Decision};

use crate::capability::SkillsCapability;
use crate::config_access::SkillsConfigExt;
use crate::discovery;
use crate::skill::{Skill, SkillRoot};
use crate::trust::{session_grant_key, session_grants, skill_trust_key, SkillTrustState};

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
        let profile = capability_profile::profile_from_config(cfg);
        let workspace_dirs = self
            .state
            .workspace_dirs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let skills =
            discovery::discover(&discovery::roots_for_profile_in(profile, &workspace_dirs));
        self.state.replace_skills(skills);
        *self
            .state
            .profile
            .write()
            .unwrap_or_else(PoisonError::into_inner) = profile;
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

    pub(crate) fn lookup_skill(&self, name: &str) -> Option<Skill> {
        self.state
            .skills
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|skill| skill.name == name)
            .cloned()
    }

    pub(crate) fn skill_names(&self) -> Vec<String> {
        self.state
            .skills
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|skill| skill.name.clone())
            .collect()
    }

    pub(crate) fn reload_message(&self) -> String {
        let before: HashSet<String> = self.skill_names().into_iter().collect();
        let profile = *self
            .state
            .profile
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let workspace_dirs = self
            .state
            .workspace_dirs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let after_skills =
            discovery::discover(&discovery::roots_for_profile_in(profile, &workspace_dirs));
        let after: HashSet<String> = after_skills
            .iter()
            .map(|skill| skill.name.clone())
            .collect();
        self.state.replace_skills(after_skills);
        let added = after.difference(&before).count();
        let removed = before.difference(&after).count();
        format!(
            "Reloaded skills: {added} added, {removed} removed. The system-prompt Skills index updates fully on the next config refresh or session rebuild."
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
                "Project skill '{}' is not trusted. Open `/skills` and select it to pin this SKILL.md hash.",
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

        let args = serde_json::json!({
            "skill": skill.name,
            "root": skill.root.as_str(),
            "directory": skill.dir.display().to_string(),
            "content_hash": skill.content_hash,
        });
        match ctx
            .approval
            .approve("use_skill", &args, &ctx.tool_call_id)
            .await
        {
            ApprovalDecision::Allow => {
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
                "Project skill '{}' needs your approval, and this run has no \
                 interactive approval channel. Open `/skills` to trust it.",
                skill.name
            )),
        }
    }

    #[cfg(test)]
    pub(crate) fn set_test_skills(&self, skills: Vec<Skill>) {
        self.state.replace_skills(skills);
    }
}
