//! A plugin's state and the `/status` rows that say it.

use std::collections::{HashMap, HashSet};

use capabilities_core::StatusRow;

use crate::plugin::{Found, Outcome, Scope};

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
#[allow(
    clippy::implicit_hasher,
    reason = "the config hands these over as std collections; no caller has another hasher"
)]
#[must_use]
pub fn state_of(
    found: &Found,
    off: &HashSet<String>,
    pins: &HashMap<String, String>,
) -> PluginState {
    match &found.outcome {
        Outcome::Shadowed => PluginState::Shadowed,
        Outcome::Rejected(_) => PluginState::Unsupported,
        Outcome::Loaded(plugin) => {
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
#[allow(
    clippy::implicit_hasher,
    reason = "the config hands these over as std collections; no caller has another hasher"
)]
#[must_use]
pub fn status_rows(
    found: &[Found],
    off: &HashSet<String>,
    pins: &HashMap<String, String>,
) -> Vec<StatusRow> {
    found
        .iter()
        .map(|entry| {
            let field = match entry.scope {
                Scope::Global => format!("plugin {}", entry.name),
                Scope::Project => format!("plugin {} (project)", entry.name),
            };
            let state = state_of(entry, off, pins);
            let value = match &entry.outcome {
                Outcome::Rejected(rejection) => {
                    format!("{} · {}", state.as_str(), rejection.reason)
                }
                Outcome::Shadowed => {
                    format!("{} · a global plugin has this name", state.as_str())
                }
                Outcome::Loaded(plugin) => {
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
