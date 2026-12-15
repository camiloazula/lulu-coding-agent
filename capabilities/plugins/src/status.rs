//! A plugin's state and the `/status` rows that say it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

use capabilities_core::StatusRow;

use crate::plugin::{Discovered, Found, Scope};

/// What a plugin is doing, as the sheet and `/status` say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginState {
    /// Loaded, switched on, and trusted: it runs.
    On,
    /// Switched off by the user.
    Off,
    /// A project plugin not pinned: nothing of it runs until it is trusted.
    Untrusted,
    /// A project plugin whose name a global plugin has.
    Shadowed,
    /// The loader rejected it; the row says why.
    Unsupported,
}

impl PluginState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
            Self::Untrusted => "untrusted",
            Self::Shadowed => "shadowed",
            Self::Unsupported => "unsupported",
        }
    }
}

/// The state of `found` given the config's off list and pins.
#[expect(
    clippy::implicit_hasher,
    reason = "the config hands these over as std collections; no caller has another hasher"
)]
#[must_use]
pub fn state_of(
    found: &Found,
    off: &HashSet<String>,
    pins: &HashMap<String, String>,
) -> PluginState {
    match &found.discovered {
        Discovered::Shadowed => PluginState::Shadowed,
        Discovered::Rejected(_) => PluginState::Unsupported,
        Discovered::Loaded(plugin) => {
            if off.contains(&found.switch_key()) {
                PluginState::Off
            } else if plugin.scope == Scope::Project
                && !pinned(found, plugin.content_hash.as_ref(), pins)
            {
                PluginState::Untrusted
            } else {
                PluginState::On
            }
        }
    }
}

/// Whether the config pins `found` to exactly `hash`.
fn pinned(found: &Found, hash: Option<&String>, pins: &HashMap<String, String>) -> bool {
    hash.is_some_and(|hash| {
        found
            .trust_key()
            .is_some_and(|key| pins.get(&key) == Some(hash))
    })
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// One `/status` row per plugin found: its name (and where a project plugin
/// is), its state and its hook count.
#[expect(
    clippy::implicit_hasher,
    reason = "the config hands these over as std collections; no caller has another hasher"
)]
#[must_use]
pub fn status_rows(
    found: &[Found],
    off: &HashSet<String>,
    pins: &HashMap<String, String>,
    switched_off: &BTreeSet<capabilities_core::CanonicalTool>,
) -> Vec<StatusRow> {
    let claims = crate::tool_claims::claims_of(found, off, pins, switched_off);
    found
        .iter()
        .map(|entry| {
            let field = match entry.scope {
                Scope::Global => format!("plugin {}", entry.name),
                Scope::Project => format!("plugin {} (project)", entry.name),
            };
            let state = state_of(entry, off, pins);
            let value = match &entry.discovered {
                Discovered::Rejected(rejection) => {
                    format!("{} · {}", state.as_str(), rejection.reason)
                }
                Discovered::Shadowed => {
                    format!("{} · a global plugin has this name", state.as_str())
                }
                Discovered::Loaded(plugin) => {
                    let mut parts = vec![
                        state.as_str().to_owned(),
                        count(plugin.hook_count(), "hook", "hooks"),
                    ];
                    if state == PluginState::Untrusted {
                        parts.push("asks before it loads".to_owned());
                    }
                    let waiting = plugin
                        .hooks
                        .entries
                        .values()
                        .filter(|spec| !spec.runs())
                        .count();
                    if waiting > 0 {
                        parts.push(format!("{waiting} not supported yet"));
                    }
                    let refused = plugin.hooks.refused.len();
                    if refused > 0 {
                        parts.push(format!("{refused} refused"));
                    }
                    if plugin.gate_refusals.any() {
                        parts.push("its gate denies every call".to_owned());
                    }
                    // A claim on a canonical name that does not serve it:
                    // shadowed by the owner, or refused and why.
                    for (_, claim) in claims
                        .iter()
                        .filter(|(_, claim)| claim.plugin == plugin.name)
                    {
                        if matches!(
                            claim.state,
                            capabilities_core::ClaimState::Shadowed { .. }
                                | capabilities_core::ClaimState::Refused(_)
                                | capabilities_core::ClaimState::SwitchedOff
                        ) {
                            if let Some(words) = claim.state.words() {
                                parts.push(format!("{}: {words}", claim.tool.as_str()));
                            }
                        }
                    }
                    if !plugin.other_namespaces.is_empty() {
                        parts.push(count(
                            plugin.other_namespaces.len(),
                            "other client",
                            "other clients",
                        ));
                    }
                    parts.join(" · ")
                }
            };
            StatusRow::new(field, value)
        })
        .collect()
}

/// The plugins as a table for `/plugins` where no sheet draws them: name,
/// where it lives, state and hook count, and what it says it is. `filter`
/// keeps the plugins whose name holds the text.
#[expect(
    clippy::implicit_hasher,
    reason = "the config hands these over as std collections; no caller has another hasher"
)]
#[must_use]
pub fn list_table(
    found: &[Found],
    off: &HashSet<String>,
    pins: &HashMap<String, String>,
    filter: &str,
) -> String {
    let filter = filter.trim().to_lowercase();
    let shown: Vec<&Found> = found
        .iter()
        .filter(|entry| filter.is_empty() || entry.name.to_lowercase().contains(&filter))
        .collect();
    if shown.is_empty() {
        return if found.is_empty() {
            "No plugins found.".to_owned()
        } else {
            format!("No plugin has {filter:?} in its name.")
        };
    }
    let cell = |text: &str| text.replace('|', "\\|").replace('\n', " ");
    let mut out = String::from(
        "| Name | Where | State | Hooks | Description |\n| --- | --- | --- | --- | --- |\n",
    );
    for entry in shown {
        let (hooks, about) = match &entry.discovered {
            Discovered::Loaded(plugin) => (
                plugin.hook_count().to_string(),
                plugin.manifest.description.clone().unwrap_or_default(),
            ),
            Discovered::Rejected(rejection) => (String::new(), rejection.reason.clone()),
            Discovered::Shadowed => (String::new(), "a global plugin has this name".to_owned()),
        };
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            cell(&entry.name),
            cell(&crate::ops::folder_label(&entry.dir, entry.scope)),
            state_of(entry, off, pins).as_str(),
            hooks,
            cell(&about.chars().take(60).collect::<String>()),
        );
    }
    out
}
