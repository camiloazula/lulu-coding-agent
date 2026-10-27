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
//! [`apply_config_change`](crate::config_writer::apply_config_change), and
//! the frontend reloads the agent after one that reports a change.

use std::sync::Arc;

use capabilities_core::{
    capability_statuses, Capability, CapabilityGroup, CapabilityKind, CapabilitySetting,
    CapabilitySettingKind, CapabilityStatus, Registry,
};
use config::Config;

use crate::config_writer::{apply_config_change, ConfigWriter};
use crate::present::{Frontend, Unset};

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
pub enum Row {
    /// A slot with alternatives (web search): one switch for its members.
    Group {
        /// The slot's id (`web-search`).
        slot: &'static str,
        label: String,
        group: CapabilityGroup,
        children: Vec<CapabilityNode>,
        state: GroupState,
    },
    Capability {
        level: usize,
        cap: CapabilityNode,
    },
}

/// Build the row list from the agent's registry + config state: by group,
/// then in registration order; a slot with more than one member is a
/// [`Row::Group`] followed by its members one level down.
#[must_use]
pub fn build_rows(cfg: &Config, registry: &Registry) -> Vec<Row> {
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
    let mut entries: Vec<(CapabilityGroup, Vec<Row>)> = Vec::new();
    let mut slots_seen: Vec<&'static str> = Vec::new();
    for node in &nodes {
        match node.slot {
            Some(slot) if members(slot).len() > 1 => {
                if slots_seen.contains(&slot) {
                    continue;
                }
                slots_seen.push(slot);
                let children = members(slot);
                let mut rows = vec![Row::Group {
                    slot,
                    label: slot_label(slot),
                    group: node.group,
                    state: group_state(&children),
                    children: children.clone(),
                }];
                rows.extend(
                    children
                        .into_iter()
                        .map(|cap| Row::Capability { level: 1, cap }),
                );
                entries.push((node.group, rows));
            }
            _ => entries.push((
                node.group,
                vec![Row::Capability {
                    level: 0,
                    cap: node.clone(),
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

fn build_node(cfg: &Config, cap: &dyn Capability, status: &CapabilityStatus) -> CapabilityNode {
    let slot = match cap.kind() {
        CapabilityKind::Slot(slot) => Some(slot),
        CapabilityKind::Mandatory | CapabilityKind::Open => None,
    };
    CapabilityNode {
        slot,
        id: cap.name().to_string(),
        name: cap.display_name().to_string(),
        description: cap.description().to_string(),
        group: cap.group(),
        selected: status.selected(),
        enabled: status.enabled(),
        locked: cap.locked(),
        settings: cap.settings(),
        values: cap
            .settings()
            .iter()
            .map(|setting| stored_value(cfg, cap.name(), *setting))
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

fn group_state(caps: &[CapabilityNode]) -> GroupState {
    let mut unlocked = caps.iter().filter(|cap| !cap.locked).peekable();
    if unlocked.peek().is_none() {
        return GroupState::Locked;
    }
    let mut any_enabled = false;
    let mut any_disabled = false;
    for cap in unlocked {
        if cap.enabled {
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
pub fn find_capability<'a>(nodes: &'a [Row], id: &str) -> Option<&'a CapabilityNode> {
    nodes.iter().find_map(|node| match node {
        Row::Capability { cap, .. } if cap.id == id => Some(cap),
        _ => None,
    })
}

/// Whether a slot is on: one of its members holds it.
#[must_use]
pub fn slot_on(members: &[CapabilityNode]) -> bool {
    members.iter().any(|cap| cap.selected)
}

/// Whether a provider needs an API key, and whether it has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyState {
    NotNeeded,
    Set,
    NotSet,
}

impl KeyState {
    /// The §8 words for it: `no key needed`, `••••••••  set`, `not set`.
    #[must_use]
    pub fn words(self) -> String {
        match self {
            KeyState::NotNeeded => Unset::NoKeyNeeded,
            KeyState::Set => Unset::Secret,
            KeyState::NotSet => Unset::NotSet,
        }
        .render()
    }
}

/// A member of a slot, as the integrations page lists it (a web search
/// provider).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub description: String,
    /// The one the slot uses: the member holding it, or, while the slot is
    /// off, the one that holds it when it is turned on.
    pub chosen: bool,
    /// Its secret setting (the API key), if it has one.
    pub key: KeyState,
    /// Whether it has settings for `ctrl+e` to open.
    pub has_settings: bool,
}

/// The members of `slot` the registry holds, as the Capabilities tab sorts
/// them, and whether the slot is on. A provider the registry gains is
/// listed with no change here.
#[must_use]
pub fn slot_members(cfg: &Config, registry: &Registry, slot: &str) -> (Vec<Member>, bool) {
    let caps = members_of(&build_rows(cfg, registry), slot);
    let on = slot_on(&caps);
    let chosen = if on {
        caps.iter()
            .find(|cap| cap.selected)
            .map(|cap| cap.id.clone())
    } else {
        // Off, the slot holds none: the one it would hold with every
        // member on is the one turning it on brings back.
        let mut every_on = cfg.clone();
        for cap in &caps {
            every_on
                .capabilities
                .entry(cap.id.clone())
                .or_default()
                .enabled = true;
        }
        members_of(&build_rows(&every_on, registry), slot)
            .into_iter()
            .find(|cap| cap.selected)
            .map(|cap| cap.id)
    };
    let members = caps
        .into_iter()
        .map(|cap| {
            let key = cap
                .settings
                .iter()
                .zip(&cap.values)
                .find(|(setting, _)| setting.sensitive())
                .map_or(KeyState::NotNeeded, |(_, stored)| {
                    if stored.is_some() {
                        KeyState::Set
                    } else {
                        KeyState::NotSet
                    }
                });
            Member {
                chosen: chosen.as_deref() == Some(cap.id.as_str()),
                has_settings: !cap.settings.is_empty(),
                id: cap.id,
                name: cap.name,
                description: cap.description,
                key,
            }
        })
        .collect();
    (members, on)
}

/// The capabilities of `slot` among `nodes`: a group's members, or the one
/// capability of a slot without alternatives.
#[must_use]
pub fn members_of(nodes: &[Row], slot: &str) -> Vec<CapabilityNode> {
    nodes
        .iter()
        .flat_map(|node| match node {
            Row::Group { children, .. } => children.clone(),
            Row::Capability { level: 0, cap } => vec![cap.clone()],
            Row::Capability { .. } => Vec::new(),
        })
        .filter(|cap| cap.slot == Some(slot))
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
/// at a time, chosen on the integrations page.
pub const SLOT_DESCRIPTION: &str = "One backend at a time, chosen in Integrations";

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
    /// The label in the one sentence-case style ([`crate::text::label`]).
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
pub fn setting_fields(cap: &CapabilityNode) -> Vec<SettingField> {
    cap.settings
        .iter()
        .zip(&cap.values)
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
                id: setting_id(&cap.id, setting.key()),
                key: setting.key(),
                label: crate::text::label(setting.label()),
                kind,
            }
        })
        .collect()
}

/// Turn capability `id` on or off. A capability that holds a slot, or is
/// turned on, takes the slot. Whether anything changed: none does for an
/// unknown or locked capability.
pub fn toggle_capability(
    nodes: &[Row],
    id: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> bool {
    let Some(cap) = find_capability(nodes, id).filter(|cap| !cap.locked) else {
        return false;
    };
    apply_config_change(cfg, global_cfg, writer, |c| {
        let enabled = !cap.enabled;
        if enabled || cap.selected {
            if let Some(slot) = cap.slot {
                c.set_capability_slot(slot.to_string(), cap.id.clone());
            }
        }
        c.capabilities.entry(cap.id.clone()).or_default().enabled = enabled;
    });
    true
}

/// Turn `slot` on or off: while one of its members holds it, turn every
/// member off; otherwise turn every member on, and the one chosen takes it
/// again. Whether anything changed: none does for an unknown or locked slot.
pub fn toggle_slot(
    nodes: &[Row],
    slot: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> bool {
    let Some((children, state)) = nodes.iter().find_map(|node| match node {
        Row::Group {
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
    apply_config_change(cfg, global_cfg, writer, |c| {
        for cap in children.iter().filter(|cap| !cap.locked) {
            c.capabilities.entry(cap.id.clone()).or_default().enabled = enable;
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
    /// The setting refused the input: the words to show (`Max results per
    /// search must be between 1 and 20.`). The config is untouched.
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
    nodes: &[Row],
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
        .and_then(|cap| cap.settings.iter().find(|setting| setting.key() == key))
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
            let label = crate::text::label(setting.label());
            return SettingChange::Rejected(format!("{label} {why}."));
        }
    };
    let change = if value.is_some() {
        SettingChange::Set
    } else {
        SettingChange::Reset
    };
    apply_config_change(cfg, global_cfg, writer, |c| match &value {
        Some(value) => c.set_capability_config_value(id, setting.key(), value.clone()),
        None => c.remove_capability_config(id, setting.key()),
    });
    change
}

/// The slot whose members are the web search providers.
pub const WEB_SEARCH: &str = "web-search";
/// The web search section's heading.
pub const WEB_SEARCH_GROUP: &str = "Web search";

/// What the web search providers say under them: one at a time while it is
/// on, and where to turn it on while it is off.
#[must_use]
pub fn web_search_note(on: bool, words: Frontend) -> String {
    if on {
        "Web search uses one provider at a time, from the next turn.".to_string()
    } else {
        format!(
            "Web search is off: {} turns it on.",
            words.capabilities_place()
        )
    }
}

/// Choose `id` as the member `slot` uses, from the next turn. While the slot is
/// on, the member is turned on too, so it takes the slot; while it is off, it
/// stays off, and the member is the one turning it on brings. Whether `id` is a
/// member of the slot.
pub fn choose_member(
    slot: &str,
    id: &str,
    registry: &Registry,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> bool {
    let (members, on) = slot_members(cfg, registry, slot);
    if !members.iter().any(|member| member.id == id) {
        return false;
    }
    apply_config_change(cfg, global_cfg, writer, |c| {
        c.set_capability_slot(slot, id);
        if on {
            c.capabilities.entry(id.to_string()).or_default().enabled = true;
        }
    });
    true
}

#[cfg(test)]
mod tests;
