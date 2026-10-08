use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, RwLock};

use capabilities_core::CapabilityContext;

use crate::skill::{Skill, SkillRoot};
use crate::SkillsConfigExt;

pub(crate) const STATE_OWNER: &str = "skills";
const GRANTED_KEY: &str = "granted";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillTrustState {
    Trusted,
    Session,
    Untrusted,
}

impl SkillTrustState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::Session => "session",
            Self::Untrusted => "untrusted",
        }
    }
}

#[must_use]
pub fn trust_state_from_config(skill: &Skill, cfg: &config::Config) -> SkillTrustState {
    if skill.root == SkillRoot::Global {
        return SkillTrustState::Trusted;
    }
    let Some(key) = skill_trust_key(skill) else {
        return SkillTrustState::Untrusted;
    };
    if cfg
        .skills_trusted_pins()
        .get(&key)
        .is_some_and(|hash| hash == &skill.content_hash)
    {
        SkillTrustState::Trusted
    } else {
        SkillTrustState::Untrusted
    }
}

pub(super) fn session_grants(ctx: &CapabilityContext) -> Arc<RwLock<HashSet<String>>> {
    ctx.session_state.get_or_insert_with(
        STATE_OWNER,
        GRANTED_KEY,
        RwLock::<HashSet<String>>::default,
    )
}

pub(super) fn session_grant_key(skill: &Skill) -> Option<String> {
    skill_trust_key(skill).map(|key| format!("{key}:{}", skill.content_hash))
}

#[must_use]
pub fn trust_key(workspace: &Path, name: &str) -> String {
    format!("{}:{name}", workspace.display())
}

#[must_use]
pub fn skill_trust_key(skill: &Skill) -> Option<String> {
    if skill.root != SkillRoot::Project {
        return None;
    }
    project_workspace_from_skill_dir(&skill.dir).map(|workspace| trust_key(&workspace, &skill.name))
}

fn project_workspace_from_skill_dir(dir: &Path) -> Option<std::path::PathBuf> {
    dir.parent()?.parent()?.parent().map(Path::to_path_buf)
}
