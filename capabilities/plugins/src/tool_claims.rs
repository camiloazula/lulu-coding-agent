//! Who owns each canonical tool name (`web_search`): one plugin at a time.
//!
//! A plugin claims a name with an entry of the `tools` stanza of its
//! `dev.lulu/hooks.json`. Of the plugins that are on and trusted and whose
//! entry is valid, the first in plugin order (global before project, then by
//! name) owns the name; each later one is shadowed by it and publishes
//! nothing. The decision is made here once, from the same scan and the same
//! [`state_of`] the hooks, skills and servers follow, and handed to the MCP
//! capability (only the owner's server carries the alias, and a shadowed
//! claimant's alias tool is withheld), to bundle assembly
//! (which withholds every tool of a canonical name no plugin owns) and to `/websearch`
//! (which lists and switches the claimants), through
//! [`capabilities_core::ToolClaims`].

use std::collections::{BTreeSet, HashMap, HashSet};

use capabilities_core::{
    decide_claims, switch_off_claims, CanonicalTool, ClaimState, Claimant, ToolClaim,
    WithheldReason,
};

use crate::config_access::{PluginsConfigExt as _, CAPABILITY_ID};
use crate::discovery::{discover, Roots};
use crate::plugin::{Found, Plugin};
use crate::status::{state_of, PluginState};
use crate::trust::hash_pinned;

/// Each claim among `found` under the switches `off` and the pins `pins`,
/// with the switch key of the plugin that makes it, in plugin order. A name in
/// `switched_off` (the config switches it off) has no owner.
#[expect(
    clippy::implicit_hasher,
    reason = "the config hands these over as std collections; no caller has another hasher"
)]
#[must_use]
pub fn claims_of(
    found: &[Found],
    off: &HashSet<String>,
    pins: &HashMap<String, String>,
    switched_off: &BTreeSet<CanonicalTool>,
) -> Vec<(String, ToolClaim)> {
    let mut keys = Vec::new();
    let mut claimants = Vec::new();
    for entry in found {
        let Some(plugin) = entry.plugin() else {
            continue;
        };
        let state = state_of(entry, off, pins);
        // Trusted whatever the switch says: the same rule with nothing off.
        let trusted = state_of(entry, &HashSet::new(), pins) == PluginState::On;
        for tool in CanonicalTool::ALL {
            let refused = if aliases(plugin, *tool) {
                None
            } else {
                let Some(why) = refusal_of(plugin, *tool) else {
                    continue;
                };
                Some(why)
            };
            keys.push(entry.switch_key());
            claimants.push(Claimant {
                tool: *tool,
                plugin: plugin.name.clone(),
                description: plugin.manifest.description.clone().unwrap_or_default(),
                on: state == PluginState::On,
                trusted,
                refused,
                keys: plugin
                    .hooks
                    .tools
                    .iter()
                    .find(|alias| alias.canonical == *tool)
                    .and_then(|alias| {
                        plugin
                            .server_secrets()
                            .into_iter()
                            .find(|held| held.server == format!("{}/{}", plugin.name, alias.server))
                    }),
            });
        }
    }
    let claims = switch_off_claims(decide_claims(claimants), switched_off);
    keys.into_iter().zip(claims).collect()
}

/// Whether `plugin` declares an alias of `tool` that passed its check.
fn aliases(plugin: &Plugin, tool: CanonicalTool) -> bool {
    plugin
        .hooks
        .tools
        .iter()
        .any(|alias| alias.canonical == tool)
}

/// Why `plugin`'s entry for `tool` was refused, in its row's words; `None`
/// when it has no refused entry for it.
fn refusal_of(plugin: &Plugin, tool: CanonicalTool) -> Option<String> {
    plugin
        .hooks
        .refused_tools
        .iter()
        .find(|refused| refused.name == tool.as_str())
        .map(|refused| refused.reason.clone())
}

/// The claims under `cfg` for the plugins under `roots`, scanned now; none
/// while `cfg` switches the plugins capability off (the agent loads no
/// plugin then).
#[must_use]
pub fn claims(cfg: &config::Config, roots: &Roots) -> Vec<(String, ToolClaim)> {
    if !cfg.capability_enabled(CAPABILITY_ID) {
        return Vec::new();
    }
    let off = cfg.plugins_off();
    let pins = cfg.plugins_trusted_pins();
    let mut found = discover(roots);
    hash_pinned(&mut found, &pins);
    claims_of(&found, &off, &pins, &CanonicalTool::switched_off_in(cfg))
}

/// Make `plugin` the owner of `tool` in `cfg`: on, and every other claimant
/// of `tool` off; `None` turns every claimant off. Whether it could: a
/// plugin that does not claim `tool`, or whose claim is refused or untrusted,
/// changes nothing.
pub fn choose(
    cfg: &mut config::Config,
    roots: &Roots,
    tool: CanonicalTool,
    plugin: Option<&str>,
) -> bool {
    let claims: Vec<(String, ToolClaim)> = claims(cfg, roots)
        .into_iter()
        .filter(|(_, claim)| claim.tool == tool)
        .collect();
    if let Some(name) = plugin {
        let usable = claims.iter().any(|(_, claim)| {
            claim.plugin == name
                && !matches!(claim.state, ClaimState::Refused(_) | ClaimState::Untrusted)
        });
        if !usable {
            return false;
        }
    }
    for (key, claim) in &claims {
        cfg.set_plugin_on(key, Some(claim.plugin.as_str()) == plugin);
    }
    true
}

/// The server tools `plugin` names in an alias of a name it does not serve,
/// by server, each with why: the config switches the name off, or another
/// plugin owns it. lulu neither lists nor calls them, so the search a project
/// forbade, or one that another plugin serves, is not reachable under the
/// vendor's own name either: there is one way to search. The owner's own alias
/// tool is not here: the MCP capability reserves it from the alias.
pub(crate) fn withheld_by<'a>(
    claims: &'a [(String, ToolClaim)],
    plugin: &'a Plugin,
) -> impl Iterator<Item = (&'a str, &'a str, WithheldReason)> + 'a {
    plugin.hooks.tools.iter().filter_map(move |alias| {
        claims
            .iter()
            .find(|(_, claim)| claim.plugin == plugin.name && claim.tool == alias.canonical)
            .and_then(|(_, claim)| match &claim.state {
                ClaimState::SwitchedOff => Some(WithheldReason::SwitchedOff),
                ClaimState::Shadowed { by } => Some(WithheldReason::ServedBy {
                    canonical: alias.canonical,
                    plugin: by.clone(),
                }),
                _ => None,
            })
            .map(|reason| (alias.server.as_str(), alias.tool.as_str(), reason))
    })
}

/// The names `plugin` owns among `claims`.
pub(crate) fn owned_by<'a>(
    claims: &'a [(String, ToolClaim)],
    plugin: &'a str,
) -> impl Iterator<Item = CanonicalTool> + 'a {
    claims
        .iter()
        .filter(move |(_, claim)| claim.plugin == plugin && claim.state == ClaimState::Owns)
        .map(|(_, claim)| claim.tool)
}

/// The `/status` row that names the plugin serving `tool`: `web search`.
#[must_use]
pub fn status_field(tool: CanonicalTool) -> String {
    tool.as_str().replace('_', " ")
}
