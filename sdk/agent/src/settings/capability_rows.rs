//! The capabilities page (design spec §9.12, Settings › Capabilities): what a
//! frontend lists and how a change to it is made, the same for the terminal's
//! sheet and the app's window.
//!
//! Every name, description and group comes from the capability itself
//! (`Capability::display_name`, `description`, `group`); [`build_rows`] only
//! orders them: by group (`CapabilityGroup::ALL`), then in registration
//! order, a slot with alternatives as one node where its first member is.
//! The three changes a page makes ([`toggle_capability`], [`toggle_slot`],
//! [`set_setting`]) go through
//! [`apply_config_change`](crate::settings::config_writer::apply_config_change), and
//! the frontend reloads the agent after one that reports a change.

use std::sync::Arc;

use capabilities_core::{
    capability_statuses, Capability, CapabilityGroup, CapabilityKind, CapabilitySetting,
    CapabilitySettingKind, CapabilityStatus, ClaimState, Registry,
};
use config::Config;

use crate::settings::config_writer::{apply_config_change, ConfigWriter};

mod web_search;

pub use web_search::{
    apply_web_search_choice, choose_web_search, web_search_ask, web_search_member_named,
    web_search_members, web_search_no_plugin, web_search_note, web_search_notice, WebSearchAsk,
    PLUGIN_MEMBER, WEB_SEARCH_GROUP, WEB_SEARCH_PLUGINS,
};

/// One capability as the page shows it.
#[derive(Debug, Clone)]
pub struct CapabilityNode {
    pub slot: Option<&'static str>,
    pub id: String,
    pub name: String,
    pub description: String,
    pub group: CapabilityGroup,
    pub selected: bool,
    pub enabled: bool,
    pub locked: bool,
    /// What the capability lets you set (`Capability::settings`).
    pub settings: &'static [CapabilitySetting],
    /// Each setting's stored value, `None` when unset. A secret is never
    /// held: only [`SECRET_SET`] when it is set.
    pub values: Vec<Option<String>>,
}

/// Whether a slot's members are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupState {
    Enabled,
    Disabled,
    Mixed,
    Locked,
}

/// One renderable row in the capability tree.
#[derive(Debug, Clone)]
pub enum CapabilityRow {
    /// A slot with alternatives (none of lulu's own has one; a host that
    /// registers a second `io` or `web-fetch` gets it): one switch for its
    /// members.
    Group {
        /// The slot's id (`web-fetch`).
        slot: &'static str,
        label: String,
        group: CapabilityGroup,
        children: Vec<CapabilityNode>,
        state: GroupState,
    },
    Capability {
        level: usize,
        capability: CapabilityNode,
    },
}

/// Build the row list from the agent's registry + config state: by group,
/// then in registration order; a slot with more than one member is a
/// [`CapabilityRow::Group`] followed by its members one level down.
#[must_use]
pub fn build_rows(cfg: &Config, registry: &Registry) -> Vec<CapabilityRow> {
    let statuses = capability_statuses(cfg, registry);
    let nodes: Vec<CapabilityNode> = statuses
        .iter()
        .map(|status| build_node(cfg, status.capability().as_ref(), status))
        .collect();
    let members = |slot: &str| {
        nodes
            .iter()
            .filter(|node| node.slot == Some(slot))
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut entries: Vec<(CapabilityGroup, Vec<CapabilityRow>)> = Vec::new();
    let mut slots_seen: Vec<&'static str> = Vec::new();
    for node in &nodes {
        match node.slot {
            Some(slot) if members(slot).len() > 1 => {
                if slots_seen.contains(&slot) {
                    continue;
                }
                slots_seen.push(slot);
                let children = members(slot);
                let mut rows = vec![CapabilityRow::Group {
                    slot,
                    label: slot_label(slot),
                    group: node.group,
                    state: group_state(&children),
                    children: children.clone(),
                }];
                rows.extend(
                    children
                        .into_iter()
                        .map(|capability| CapabilityRow::Capability {
                            level: 1,
                            capability,
                        }),
                );
                entries.push((node.group, rows));
            }
            _ => entries.push((
                node.group,
                vec![CapabilityRow::Capability {
                    level: 0,
                    capability: node.clone(),
                }],
            )),
        }
    }
    // A stable sort: registration order within each group.
    entries.sort_by_key(|(group, _)| {
        CapabilityGroup::ALL
            .iter()
            .position(|candidate| candidate == group)
    });
    entries.into_iter().flat_map(|(_, rows)| rows).collect()
}

/// A slot's name as its row says it: its id, words apart (`web search`),
/// lower case like every capability's name.
#[must_use]
pub fn slot_label(slot: &str) -> String {
    slot.replace(['-', '_'], " ")
}

fn build_node(
    cfg: &Config,
    capability: &dyn Capability,
    status: &CapabilityStatus,
) -> CapabilityNode {
    let slot = match capability.kind() {
        CapabilityKind::Slot(slot) => Some(slot),
        CapabilityKind::Mandatory | CapabilityKind::Open => None,
    };
    CapabilityNode {
        slot,
        id: capability.name().to_string(),
        name: capability.display_name().to_string(),
        description: capability.description().to_string(),
        group: capability.group(),
        selected: status.selected(),
        enabled: status.enabled(),
        locked: capability.locked(),
        settings: capability.settings(),
        values: capability
            .settings()
            .iter()
            .map(|setting| stored_value(cfg, capability.name(), *setting))
            .collect(),
    }
}

/// What a node keeps of a secret that is set.
pub const SECRET_SET: &str = "<set>";

/// A setting's stored value as text; only whether a secret is set, so no
/// sheet state (nor its `Debug`) can hold a credential.
fn stored_value(cfg: &Config, id: &str, setting: CapabilitySetting) -> Option<String> {
    let value = cfg
        .capability_config_value(id, setting.key())
        .and_then(|value| setting.value_text(value))
        .filter(|value| !value.is_empty())?;
    Some(if setting.sensitive() {
        SECRET_SET.to_string()
    } else {
        value
    })
}

fn group_state(capabilities: &[CapabilityNode]) -> GroupState {
    let mut unlocked = capabilities
        .iter()
        .filter(|capability| !capability.locked)
        .peekable();
    if unlocked.peek().is_none() {
        return GroupState::Locked;
    }
    let mut any_enabled = false;
    let mut any_disabled = false;
    for capability in unlocked {
        if capability.enabled {
            any_enabled = true;
        } else {
            any_disabled = true;
        }
    }
    match (any_enabled, any_disabled) {
        (true, true) => GroupState::Mixed,
        (true, false) => GroupState::Enabled,
        (false, true) => GroupState::Disabled,
        (false, false) => GroupState::Locked,
    }
}

/// The capability `id` among `nodes`.
#[must_use]
pub fn find_capability<'a>(nodes: &'a [CapabilityRow], id: &str) -> Option<&'a CapabilityNode> {
    nodes.iter().find_map(|node| match node {
        CapabilityRow::Capability { capability, .. } if capability.id == id => Some(capability),
        _ => None,
    })
}

/// Whether a slot is on: one of its members holds it.
#[must_use]
pub fn slot_on(members: &[CapabilityNode]) -> bool {
    members.iter().any(|capability| capability.selected)
}

/// A choice of the web search chooser: an installed plugin that declares a
/// `web_search` alias.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub description: String,
    /// The one web search uses: the plugin that owns `web_search`.
    pub chosen: bool,
    /// Whether it has settings for `ctrl+e` to open: the key rows of its
    /// server.
    pub has_settings: bool,
    /// The keys the server of the plugin's `web_search` alias is owed from the
    /// credential store, when it declares any: `ctrl+e` opens their rows
    /// (`crate::bundle::server_keys`).
    pub keys: Option<capabilities_core::ServerSecrets>,
    /// Where the plugin's claim on `web_search` stands.
    pub claim: ClaimState,
}

impl Member {
    /// What the row says on its right: that a plugin serves it and where its
    /// claim stands (`plugin`, `plugin · off`, `plugin · shadowed by
    /// lulu-other`).
    #[must_use]
    pub fn aside(&self) -> String {
        self.claim
            .words()
            .map_or_else(|| "plugin".to_string(), |words| format!("plugin · {words}"))
    }

    /// The plugin this member is, when it is one.
    #[must_use]
    pub fn plugin(&self) -> Option<&str> {
        self.id.strip_prefix(PLUGIN_MEMBER)
    }
}

/// The capabilities of `slot` among `nodes`: a group's members, or the one
/// capability of a slot without alternatives.
#[must_use]
pub fn members_of(nodes: &[CapabilityRow], slot: &str) -> Vec<CapabilityNode> {
    nodes
        .iter()
        .flat_map(|node| match node {
            CapabilityRow::Group { children, .. } => children.clone(),
            CapabilityRow::Capability {
                level: 0,
                capability,
            } => vec![capability.clone()],
            CapabilityRow::Capability { .. } => Vec::new(),
        })
        .filter(|capability| capability.slot == Some(slot))
        .collect()
}

/// The capability a setting row's id names, and the setting's key.
#[must_use]
pub fn setting_of(row: &str) -> Option<(&str, &str)> {
    row.strip_prefix(SETTING)?.split_once('/')
}

/// Row ids: a capability, a setting, a slot's switch.
pub const CAPABILITY: &str = "cap:";
pub const SETTING: &str = "set:";
pub const SLOT: &str = "slot:";

/// The row id of capability `id`.
#[must_use]
pub fn cap_id(id: &str) -> String {
    format!("{CAPABILITY}{id}")
}

/// The row id of the setting `key` of capability `id`.
#[must_use]
pub fn setting_id(id: &str, key: &str) -> String {
    format!("{SETTING}{id}/{key}")
}

/// The row id of `slot`'s switch.
#[must_use]
pub fn slot_id(slot: &str) -> String {
    format!("{SLOT}{slot}")
}

/// What a slot's one switch says it is: its members are its backends, one
/// at a time, the one `capability_slots` in the user's config picks (or the
/// first one on). No page chooses it: lulu's own slots have one member each,
/// and only a host that registers a second gets this switch.
pub const SLOT_DESCRIPTION: &str = "One backend at a time, picked in your config";

/// The boolean setting's value now, its default when unset.
#[must_use]
pub fn boolean_value(cfg: &Config, id: &str, setting: CapabilitySetting) -> bool {
    cfg.capability_config_value(id, setting.key())
        .and_then(|value| setting.value_text(value))
        .map_or_else(
            || setting.default().display() == "true",
            |value| value == "true",
        )
}

/// One setting of a capability, as a form shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingField {
    /// The row id: [`setting_id`] of the capability and the key.
    pub id: String,
    pub key: &'static str,
    /// The label in the one sentence-case style ([`crate::present::text::label`]).
    pub label: String,
    pub kind: SettingFieldKind,
}

/// What kind of field a setting is, with what it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingFieldKind {
    /// A switch.
    Boolean { on: bool },
    /// A secret (never held, only whether it is set).
    Secret { set: bool },
    /// A value; `stored` is `None` when unset, then `default` applies.
    Text {
        stored: Option<String>,
        default: String,
    },
}

/// A capability's settings under its name: a value, a secret (never held
/// here, only whether it is set), or a boolean toggle.
#[must_use]
pub fn setting_fields(capability: &CapabilityNode) -> Vec<SettingField> {
    capability
        .settings
        .iter()
        .zip(&capability.values)
        .map(|(setting, stored)| {
            let kind = if setting.kind() == CapabilitySettingKind::Boolean {
                SettingFieldKind::Boolean {
                    on: stored.as_deref().map_or_else(
                        || setting.default().display() == "true",
                        |value| value == "true",
                    ),
                }
            } else if setting.sensitive() {
                SettingFieldKind::Secret {
                    set: stored.is_some(),
                }
            } else {
                SettingFieldKind::Text {
                    stored: stored.clone(),
                    default: setting.default().display(),
                }
            };
            SettingField {
                id: setting_id(&capability.id, setting.key()),
                key: setting.key(),
                label: crate::present::text::label(setting.label()),
                kind,
            }
        })
        .collect()
}

/// The fields Settings › Capabilities lists under `capability`, and the line that
/// points elsewhere for the rest: the io capability's sandbox settings are on
/// Security ([`crate::commands::security`]), so its row lists the foreground
/// budget only and says so ([`SANDBOX_POINTER`]). The pointer is there only
/// where the capability has those settings (Windows has none).
///
/// [`SANDBOX_POINTER`]: crate::commands::security::SANDBOX_POINTER
#[must_use]
pub fn capability_page_fields(
    capability: &CapabilityNode,
) -> (Vec<SettingField>, Option<&'static str>) {
    let mut fields = setting_fields(capability);
    if capability.id != capabilities_core::sandbox::CAPABILITY {
        return (fields, None);
    }
    let before = fields.len();
    fields.retain(|field| !crate::commands::security::SANDBOX_KEYS.contains(&field.key));
    let pointer = (fields.len() < before).then_some(crate::commands::security::SANDBOX_POINTER);
    (fields, pointer)
}

/// Turn capability `id` on or off. A capability that holds a slot, or is
/// turned on, takes the slot. Whether anything changed: none does for an
/// unknown or locked capability.
pub fn toggle_capability(
    nodes: &[CapabilityRow],
    id: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> bool {
    let Some(capability) = find_capability(nodes, id).filter(|capability| !capability.locked)
    else {
        return false;
    };
    apply_config_change(cfg, global_cfg, writer, |edited_cfg| {
        let enabled = !capability.enabled;
        if enabled || capability.selected {
            if let Some(slot) = capability.slot {
                edited_cfg.set_capability_slot(slot.to_string(), capability.id.clone());
            }
        }
        edited_cfg
            .capabilities
            .entry(capability.id.clone())
            .or_default()
            .enabled = enabled;
    });
    true
}

/// Turn `slot` on or off: while one of its members holds it, turn every
/// member off; otherwise turn every member on, and the one chosen takes it
/// again. Whether anything changed: none does for an unknown or locked slot.
pub fn toggle_slot(
    nodes: &[CapabilityRow],
    slot: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> bool {
    let Some((children, state)) = nodes.iter().find_map(|node| match node {
        CapabilityRow::Group {
            slot: id,
            children,
            state,
            ..
        } if *id == slot => Some((children, *state)),
        _ => None,
    }) else {
        return false;
    };
    if state == GroupState::Locked {
        return false;
    }
    let enable = !slot_on(children);
    apply_config_change(cfg, global_cfg, writer, |edited_cfg| {
        for capability in children.iter().filter(|capability| !capability.locked) {
            edited_cfg
                .capabilities
                .entry(capability.id.clone())
                .or_default()
                .enabled = enable;
        }
    });
    true
}

/// What [`set_setting`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingChange {
    /// The value was saved.
    Set,
    /// Empty input removed the stored value: the declared default applies.
    Reset,
    /// The setting refused the input: the words to show (the setting's
    /// label and why it refused). The config is untouched.
    Rejected(String),
    /// No such capability or setting.
    NotFound,
}

impl SettingChange {
    /// Whether the config changed, so the agent reloads.
    #[must_use]
    pub const fn changed(&self) -> bool {
        matches!(self, Self::Set | Self::Reset)
    }
}

/// A setting's new value, from the field editor (`text`) or a toggle
/// (`None`: the other boolean). `row_id` is the setting's row id
/// ([`setting_id`]). Empty text for a number or a boolean is a clear, back to
/// the declared default; text the setting refuses leaves the stored value as
/// it is and says why.
pub fn set_setting(
    nodes: &[CapabilityRow],
    row_id: &str,
    text: Option<&str>,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> SettingChange {
    let Some((id, key)) = setting_of(row_id) else {
        return SettingChange::NotFound;
    };
    let Some(setting) = find_capability(nodes, id)
        .and_then(|capability| {
            capability
                .settings
                .iter()
                .find(|setting| setting.key() == key)
        })
        .copied()
    else {
        return SettingChange::NotFound;
    };
    let input = match text {
        Some(text) => text.to_string(),
        None => (!boolean_value(cfg, id, setting)).to_string(),
    };
    let value = match setting.normalize_input(&input) {
        Ok(value) => value,
        Err(why) => {
            let label = crate::present::text::label(setting.label());
            return SettingChange::Rejected(format!("{label} {why}."));
        }
    };
    let change = if value.is_some() {
        SettingChange::Set
    } else {
        SettingChange::Reset
    };
    apply_config_change(cfg, global_cfg, writer, |edited_cfg| match &value {
        Some(value) => edited_cfg.set_capability_config_value(id, setting.key(), value.clone()),
        None => edited_cfg.remove_capability_config(id, setting.key()),
    });
    change
}

#[cfg(test)]
mod tests;
