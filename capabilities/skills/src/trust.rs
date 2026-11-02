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

/// The key a skill is switched on and off by: a project skill's trust key
/// (its workspace and name), so it is switched apart from a global skill of
/// its name; `global:<name>` for a global one (discovery keeps one global
/// skill of a name); a project skill with no workspace to key it by, its
/// folder and name.
#[must_use]
pub fn switch_key(skill: &Skill) -> String {
    match skill.root {
        SkillRoot::Global => format!("global:{}", skill.name),
        SkillRoot::Project => skill_trust_key(skill)
            .unwrap_or_else(|| format!("{}:{}", skill.dir.display(), skill.name)),
    }
}

/// What a client says when an off skill is asked for, by `/name` or by the
/// model's `use_skill`.
#[must_use]
pub fn off_words(name: &str) -> String {
    format!("Skill {name} is off; turn it on in /skills.")
}
