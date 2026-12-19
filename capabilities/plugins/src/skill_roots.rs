//! The skill roots plugins add, for `capability-skills`.
//!
//! The plugins capability decides which plugins count and checks each skill
//! ([`crate::discovery`]); the skills capability reads the folders it is
//! handed. They meet in [`capabilities_core::PluginSkillRoots`], so neither
//! depends on the other.

use std::path::PathBuf;
use std::sync::Arc;

use capabilities_core::{
    PluginMcpServer, PluginMcpTransport, PluginSkillRoot, SpawnError, SpawnGuard,
};

use crate::config_access::{PluginsConfigExt as _, CAPABILITY_ID};
use crate::discovery::{discover, Roots};
use crate::plugin::Plugin;
use crate::status::{state_of, PluginState};
use crate::trust::{hash_pinned, PinWatch};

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
    session_skill_roots_in(cfg, &Roots::lulu(workspace_dirs))
}

/// [`session_skill_roots`] over `roots`, for a frontend that serves a home
/// other than Lulu's own.
#[must_use]
pub fn session_skill_roots_in(cfg: &config::Config, roots: &Roots) -> Vec<PluginSkillRoot> {
    if !cfg.capability_enabled(CAPABILITY_ID) {
        return Vec::new();
    }
    skill_roots(cfg, roots)
}

/// The servers of the plugins under `roots` that are on and trusted under
/// `cfg`, as the MCP capability starts them: global plugins before project
/// ones, each by name. An off, untrusted, shadowed or rejected plugin has
/// none, and a plugin whose `mcp.json` is invalid has none (its row says
/// why). Like [`skill_roots`], it scans the folders itself and decides by
/// [`state_of`], so the answer is right in the rebuild that carries a switch.
#[must_use]
pub fn mcp_servers(cfg: &config::Config, roots: &Roots) -> Vec<PluginMcpServer> {
    plugins_with_servers(cfg, roots)
        .into_iter()
        .flat_map(|plugin| plugin.mcp_servers)
        .collect()
}

/// The plugins that are on and trusted under `cfg` and have a server to start.
pub(crate) fn plugins_with_servers(cfg: &config::Config, roots: &Roots) -> Vec<Plugin> {
    let off = cfg.plugins_off();
    let pins = cfg.plugins_trusted_pins();
    let mut found = discover(roots);
    hash_pinned(&mut found, &pins);
    found
        .iter()
        .filter(|entry| state_of(entry, &off, &pins) == PluginState::On)
        .filter_map(|entry| entry.plugin())
        .filter(|plugin| !plugin.mcp_servers.is_empty())
        .cloned()
        .map(guarded)
        .collect()
}

/// `plugin` with each of its stdio servers asking, as it spawns, whether the
/// plugin is still what its pin says: a project plugin changed after the scan
/// (a `git checkout`, an edit) does not start its server as trusted. A global
/// plugin is not pinned and has nothing to ask.
fn guarded(mut plugin: Plugin) -> Plugin {
    let Some(watch) = PinWatch::of(&plugin) else {
        return plugin;
    };
    for server in &mut plugin.mcp_servers {
        if let PluginMcpTransport::Stdio { guard, .. } = &mut server.transport {
            let (key, watch) = (watch.pin().to_owned(), Arc::clone(&watch));
            *guard = Some(SpawnGuard::new(key, move || {
                watch.spawn_check().map_err(SpawnError::new)
            }));
        }
    }
    plugin
}

/// The plugin servers a frontend lists for a session in `workspace_dirs`
/// under `cfg`: the ones the agent starts, and none while `cfg` switches the
/// plugins capability off. Every frontend calls this one function, or reads
/// the servers' statuses from the MCP capability, which was handed the same
/// answer; none builds the list itself.
#[must_use]
pub fn session_mcp_servers(
    cfg: &config::Config,
    workspace_dirs: &[PathBuf],
) -> Vec<PluginMcpServer> {
    session_mcp_servers_in(cfg, &Roots::lulu(workspace_dirs))
}

/// [`session_mcp_servers`] over `roots`, for a frontend that serves a home
/// other than Lulu's own.
#[must_use]
pub fn session_mcp_servers_in(cfg: &config::Config, roots: &Roots) -> Vec<PluginMcpServer> {
    if !cfg.capability_enabled(CAPABILITY_ID) {
        return Vec::new();
    }
    mcp_servers(cfg, roots)
}
