use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::{PoisonError, RwLock};

use capabilities_core::PluginSkillRoots;
use config::Profile;

use crate::policy::TrustMode;
use crate::skill::Skill;

/// Live skills configuration shared by the capability and every tool handler
/// it has already published. A reload mutates this allocation in place, so
/// handlers created before the reload observe the new inventory.
pub(crate) struct SkillsState {
    /// Every profile's skills: each session reads its own profile's.
    pub(crate) skills: RwLock<HashMap<Profile, Vec<Skill>>>,
    /// The configured profile, for a session that chose none.
    pub(crate) default_profile: RwLock<Profile>,
    pub(crate) trust_mode: RwLock<TrustMode>,
    pub(crate) trusted_pins: RwLock<HashMap<String, String>>,
    /// The skills turned off, by switch key: listed in the sheet and nowhere
    /// else.
    pub(crate) off: RwLock<HashSet<String>>,
    pub(crate) workspace_dirs: RwLock<Arc<[PathBuf]>>,
    /// Where the plugins' skills are, when the plugins capability is loaded.
    pub(crate) plugin_roots: RwLock<Option<Arc<dyn PluginSkillRoots>>>,
    /// The config the last `configure` read: a reload asks the plugins which
    /// of them count under it.
    pub(crate) config: RwLock<config::Config>,
}

impl Default for SkillsState {
    fn default() -> Self {
        Self {
            skills: RwLock::new(HashMap::new()),
            default_profile: RwLock::new(config::DEFAULT_PROFILE),
            trust_mode: RwLock::new(TrustMode::default()),
            trusted_pins: RwLock::new(HashMap::new()),
            off: RwLock::new(HashSet::new()),
            workspace_dirs: RwLock::new(Arc::from([])),
            plugin_roots: RwLock::new(None),
            config: RwLock::new(config::Config::default()),
        }
    }
}

impl SkillsState {
    pub(crate) fn replace_skills(&self, skills: HashMap<Profile, Vec<Skill>>) {
        *self.skills.write().unwrap_or_else(PoisonError::into_inner) = skills;
    }

    /// `profile`'s skills.
    pub(crate) fn skills_of(&self, profile: Profile) -> Vec<Skill> {
        self.skills
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&profile)
            .cloned()
            .unwrap_or_default()
    }

    pub(crate) fn default_profile(&self) -> Profile {
        *self
            .default_profile
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }
}
