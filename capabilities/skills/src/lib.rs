//! Agent Skills capability.

use std::sync::Arc;

use capabilities_core::Capability;

mod capability;
mod config_access;
mod discovery;
mod folders;
#[cfg(test)]
mod golden_schemas;
pub mod ops;
mod policy;
mod presentation;
pub mod sheet;
mod skill;
mod state;
mod trust;
mod use_skill;

pub use capabilities_core::PluginSkillRoot;
pub use capability::SkillsCapability;
pub use config_access::{FolderSetting, SkillsConfigExt};
pub use discovery::{
    discover_for_profile, folders_for_profile, skill_names, SkillFolder, LULU_GLOBAL_RELATIVE,
    LULU_PROJECT_RELATIVE, MAX_SKILLS,
};
pub use folders::FolderPath;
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

/// A Lulu home of the test process's own, so no test reads or writes the
/// developer's `~/.lulu/skills`. Every test that discovers skills calls it
/// first; the first call picks the folder for the whole process.
#[cfg(test)]
pub(crate) fn scratch_home() -> &'static std::path::Path {
    static HOME: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let home = HOME.get_or_init(|| tempfile::tempdir().unwrap());
    let _ = config::StorageDirs::set_lulu_home_override(home.path());
    home.path()
}

#[cfg(test)]
mod tests;
