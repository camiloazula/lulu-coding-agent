use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, RwLock};

use capabilities_core::CapabilityContext;

use crate::skill::{Skill, SkillRoot};
use crate::SkillsConfigExt;

pub(crate) const STATE_OWNER: &str = crate::ID;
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
    ctx.session.state.get_or_insert_with(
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
    // The workspace discovery found it in, whatever the depth of its folder.
    skill
        .workspace
        .as_deref()
        .map(|workspace| trust_key(workspace, &skill.name))
}

/// The key a skill is switched on and off by: its own folder. Two skills of
/// one name in different folders (lulu's and a convention's, one workspace's
/// and another's, a global and a project one) are switched apart, so turning
/// one off under one profile leaves another profile's alone.
#[must_use]
pub fn switch_key(skill: &Skill) -> String {
    switch_key_for_dir(&skill.dir)
}

/// The switch key of the skill whose folder is `dir`.
#[must_use]
pub(crate) fn switch_key_for_dir(dir: &Path) -> String {
    dir.display().to_string()
}

/// What a client says to the person who asked for an off skill by `/name`.
/// The model's `use_skill` gets words of its own (it cannot open `/skills`).
#[must_use]
pub fn off_words(name: &str) -> String {
    format!("Skill {name} is off; turn it on in /skills.")
}
