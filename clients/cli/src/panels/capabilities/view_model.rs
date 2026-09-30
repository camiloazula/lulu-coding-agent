//! Capability registry projection into renderable panel rows.
//!
//! Every name, description and group comes from the capability itself
//! (`Capability::display_name`, `description`, `group`); this module only
//! orders them: by group (`CapabilityGroup::ALL`), then in registration
//! order, a slot with alternatives as one node where its first member is.

use agent::capabilities_core::{
    capability_statuses, Capability, CapabilityGroup, CapabilityKind, CapabilitySetting,
    CapabilityStatus, Registry,
};
use agent::Config;

#[derive(Debug, Clone)]
pub(super) struct CapabilityNode {
    pub(super) slot: Option<&'static str>,
    pub(super) id: String,
    pub(super) name: String,
    pub(super) description: String,
    pub(super) group: CapabilityGroup,
    pub(super) selected: bool,
    pub(super) enabled: bool,
    pub(super) locked: bool,
    /// What the capability lets you set (`Capability::settings`).
    pub(super) settings: &'static [CapabilitySetting],
    /// Each setting's stored value, `None` when unset. A secret is never
    /// held: only [`SECRET_SET`] when it is set.
    pub(super) values: Vec<Option<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GroupState {
    Enabled,
    Disabled,
    Mixed,
    Locked,
}

/// One renderable row in the capability tree.
#[derive(Debug, Clone)]
pub(super) enum Row {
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
pub(super) fn build_rows(cfg: &Config, registry: &Registry) -> Vec<Row> {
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
pub(super) fn slot_label(slot: &str) -> String {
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
pub(super) const SECRET_SET: &str = "<set>";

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
