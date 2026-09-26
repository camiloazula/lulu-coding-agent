use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::{PoisonError, RwLock};

use crate::policy::TrustMode;
use crate::skill::Skill;

/// Live skills configuration shared by the capability and every tool handler
/// it has already published. A reload mutates this allocation in place, so
/// handlers created before the reload observe the new inventory.
pub(crate) struct SkillsState {
    pub(crate) skills: RwLock<Vec<Skill>>,
    pub(crate) profile: RwLock<capability_profile::Profile>,
    pub(crate) trust_mode: RwLock<TrustMode>,
    pub(crate) trusted_pins: RwLock<HashMap<String, String>>,
    pub(crate) workspace_dirs: RwLock<Arc<[PathBuf]>>,
}

impl Default for SkillsState {
    fn default() -> Self {
        Self {
            skills: RwLock::new(Vec::new()),
            profile: RwLock::new(capability_profile::Profile::Agents),
            trust_mode: RwLock::new(TrustMode::default()),
            trusted_pins: RwLock::new(HashMap::new()),
            workspace_dirs: RwLock::new(Arc::from([])),
        }
    }
}

impl SkillsState {
    pub(crate) fn replace_skills(&self, skills: Vec<Skill>) {
        *self.skills.write().unwrap_or_else(PoisonError::into_inner) = skills;
    }
}
