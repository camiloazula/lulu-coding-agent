//! The skill roots plugins add, handed from the plugins capability to the
//! skills capability without either depending on the other.
//!
//! The plugins capability contributes a [`PluginSkillRoots`]
//! ([`Capability::plugin_skill_roots`](crate::Capability::plugin_skill_roots));
//! bundle assembly puts it in [`CapabilityResources`](crate::CapabilityResources)
//! and the skills capability binds it. The plugins capability has already
//! decided which plugins count (on, and trusted) and has checked each skill, so
//! skills reads what it is given and does not ask a plugin again.

use std::path::PathBuf;

/// One plugin whose `skills/` folder is a skill root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSkillRoot {
    /// The plugin's name, shown as the source of its skills.
    pub plugin: String,
    /// The plugin's folder; its skills are in `<plugin_dir>/skills`.
    pub plugin_dir: PathBuf,
}

/// The plugins whose skills are read under a config.
pub trait PluginSkillRoots: Send + Sync {
    /// The roots of the plugins that are on and trusted under `cfg`, in the
    /// order they win a name clash: global plugins before project ones, each
    /// by name. A plugin that is off, untrusted, shadowed or rejected, or that
    /// has no `skills/` folder it can read, is not here.
    ///
    /// The answer follows `cfg` and the disk, not what the plugins capability
    /// last configured, so skills gets it right in the same rebuild as a switch
    /// even though plugins is configured after it.
    fn skill_roots(&self, cfg: &config::Config) -> Vec<PluginSkillRoot>;
}
