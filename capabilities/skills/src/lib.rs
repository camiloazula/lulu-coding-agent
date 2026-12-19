//! Agent Skills capability.

use std::sync::Arc;

use capabilities_core::Capability;

mod capability;
mod config_access;
mod discovery;
mod error;
mod folders;
#[cfg(test)]
mod golden_schemas;
mod homes;
pub mod ops;
mod policy;
mod presentation;
pub mod sheet;
mod skill;
mod state;
mod tools;
mod trust;

pub use capabilities_core::PluginSkillRoot;
pub use capability::SkillsCapability;
pub use config_access::{FolderSetting, SkillsConfigExt};
pub use discovery::{
    discover_for_profile, discover_for_profile_in, folders_for_profile, folders_for_profile_in,
    skill_names, skill_names_in, SkillFolder, LULU_GLOBAL_RELATIVE, LULU_PROJECT_RELATIVE,
    MAX_SKILLS,
};
pub use error::{FolderPathError, SkillOpError};
pub use folders::FolderPath;
pub use homes::SkillHomes;
pub use presentation::format_skills_list;
pub use skill::{Folder, Skill, SkillRoot, MAX_SKILL_BODY_BYTES};
pub use trust::{
    off_words, skill_trust_key, switch_key, trust_key, trust_state_from_config, SkillTrustState,
};

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
pub const ID: &str = "skills";

#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(SkillsCapability::default())
}

#[cfg(test)]
mod tests;
