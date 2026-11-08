//! The skill roots plugins add, for `capability-skills`.
//!
//! The plugins capability decides which plugins count and checks each skill
//! ([`crate::discovery`]); the skills capability reads the folders it is
//! handed. They meet in [`capabilities_core::PluginSkillRoots`], so neither
//! depends on the other.

use std::path::PathBuf;

use capabilities_core::PluginSkillRoot;

use crate::config_access::{PluginsConfigExt as _, CAPABILITY_ID};
use crate::discovery::{discover, Roots};
use crate::status::{state_of, PluginState};
use crate::trust::hash_pinned;

/// The plugins under `roots` whose `skills/` folder is a skill root under
/// `cfg`: loaded, switched on and trusted (a project plugin only when its pin
/// matches), with a `skills/` that is a folder inside the plugin. An off,
/// untrusted, shadowed or rejected plugin is not here, and a plugin's other
/// parts do not matter. Global plugins come before project ones, each by name.
///
/// This scans the plugin folders itself, so the answer is right whenever it is
/// asked, whatever the plugins capability last configured: a switch reaches
/// the skills in the rebuild that carries it. It decides by [`state_of`], the
/// one rule the hooks run by too.
#[must_use]
pub fn skill_roots(cfg: &config::Config, roots: &Roots) -> Vec<PluginSkillRoot> {
    let off = cfg.plugins_off();
    let pins = cfg.plugins_trusted_pins();
    let mut found = discover(roots);
    hash_pinned(&mut found, &pins);
    found
        .iter()
        .filter(|entry| state_of(entry, &off, &pins) == PluginState::On)
        .filter_map(|entry| entry.plugin())
        .filter(|plugin| plugin.skills_dir.is_some())
        .map(|plugin| PluginSkillRoot {
            plugin: plugin.name.clone(),
            plugin_dir: plugin.dir.clone(),
        })
        .collect()
}

/// The plugin skill roots a frontend's skills sheet and `/skills` forms read
/// for a session in `workspace_dirs` under `cfg`, so a form acts on what the
/// agent reads: the plugins in Lulu's home and the session's project, and
/// none while `cfg` switches the plugins capability off (the agent then loads
/// no plugin, so its skills are not read either). Every frontend calls this
/// one function; none builds the roots itself.
#[must_use]
pub fn session_skill_roots(
    cfg: &config::Config,
    workspace_dirs: &[PathBuf],
) -> Vec<PluginSkillRoot> {
    if !cfg.capability_enabled(CAPABILITY_ID) {
        return Vec::new();
    }
    skill_roots(cfg, &Roots::lulu(workspace_dirs))
}
