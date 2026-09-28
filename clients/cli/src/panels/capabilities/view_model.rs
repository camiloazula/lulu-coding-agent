//! Capability registry projection into renderable panel rows.

use std::{collections::HashMap, sync::Arc};

use agent::capabilities_core::{
    capability_statuses, Capability, CapabilityKind, CapabilitySetting, CapabilityStatus, Registry,
};
use agent::Config;

#[derive(Debug, Clone)]
pub(super) struct CapabilityNode {
    pub(super) slot: Option<&'static str>,
    pub(super) id: String,
    pub(super) name: String,
    pub(super) description: String,
    pub(super) selected: bool,
    pub(super) enabled: bool,
    pub(super) locked: bool,
    pub(super) multi_slot: bool,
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
    Group {
        label: String,
        children: Vec<CapabilityNode>,
        state: GroupState,
    },
    Capability {
        level: usize,
        cap: CapabilityNode,
    },
}

/// Build the row list from the agent's registry + config state.
pub(super) fn build_rows(cfg: &Config, registry: &Registry) -> Vec<Row> {
    let statuses = capability_statuses(cfg, registry);
    let all = statuses
        .iter()
        .map(|status| Arc::clone(status.capability()))
        .collect::<Vec<_>>();
    let status_by_name = statuses
        .iter()
        .map(|status| (status.capability().name(), status))
        .collect::<HashMap<_, _>>();
    let groups = group_capabilities(&all);
    let mut rows = Vec::new();
    for group in groups {
        let multi_kind = group.caps.len() > 1;
        let nodes: Vec<CapabilityNode> = group
            .caps
            .iter()
            .filter_map(|cap| {
                status_by_name
                    .get(cap.name())
                    .map(|status| build_node(cfg, cap.as_ref(), multi_kind, status))
            })
            .collect();
        if multi_kind {
            let state = group_state(&nodes);
            rows.push(Row::Group {
                label: group.label.clone(),
                state,
                children: nodes.clone(),
            });
            rows.extend(
                nodes
                    .into_iter()
                    .map(|cap| Row::Capability { level: 1, cap }),
            );
        } else if let Some(cap) = nodes.into_iter().next() {
            rows.push(Row::Capability { level: 0, cap });
        }
    }
    rows
}

pub(super) struct CapabilityGroup<'a> {
    pub(super) label: String,
    pub(super) caps: Vec<&'a Arc<dyn Capability>>,
}

pub(super) fn group_capabilities(caps: &[Arc<dyn Capability>]) -> Vec<CapabilityGroup<'_>> {
    let mut groups: Vec<CapabilityGroup<'_>> = Vec::new();
    for cap in caps {
        let label = group_label(cap.as_ref());
        if let Some(group) = groups.iter_mut().find(|group| group.label == label) {
            group.caps.push(cap);
        } else {
            groups.push(CapabilityGroup {
                label,
                caps: vec![cap],
            });
        }
    }
    for group in &mut groups {
        group.caps.sort_by_key(|cap| display_label(cap.name()));
    }
    groups.sort_by(|a, b| {
        group_sort_label(a)
            .cmp(&group_sort_label(b))
            .then_with(|| a.label.cmp(&b.label))
    });
    groups
}

fn group_sort_label(group: &CapabilityGroup<'_>) -> String {
    if group.caps.len() == 1 {
        display_label(group.caps[0].name())
    } else {
        title_case_label(&group.label)
    }
}

fn build_node(
    cfg: &Config,
    cap: &dyn Capability,
    multi_kind: bool,
    status: &CapabilityStatus,
) -> CapabilityNode {
    let slot = match cap.kind() {
        CapabilityKind::Slot(slot) => Some(slot),
        CapabilityKind::Mandatory | CapabilityKind::Open => None,
    };
    CapabilityNode {
        slot,
        id: cap.name().to_string(),
        name: display_label(cap.name()),
        description: cap.description().to_string(),
        selected: status.selected(),
        enabled: status.enabled(),
        locked: cap.locked(),
        multi_slot: multi_kind && slot.is_some(),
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

fn group_label(cap: &dyn Capability) -> String {
    match cap.kind() {
        CapabilityKind::Mandatory => display_label(cap.name()),
        CapabilityKind::Open => display_label(cap.name()),
        other => title_case_label(kind_label(other)),
    }
}

fn kind_label(kind: CapabilityKind) -> &'static str {
    match kind {
        CapabilityKind::Mandatory => {
            unreachable!("mandatory capabilities are grouped by capability name")
        }
        CapabilityKind::Open => unreachable!("open capabilities are grouped by capability name"),
        CapabilityKind::Slot(slot) => slot,
    }
}

fn display_capability_name(name: &str) -> &str {
    match name {
        "web-fetch-direct" => "web-fetch",
        "web-search-ddg" => "DuckDuckGo",
        "web-search-exa" => "exa",
        "web-search-tavily" => "tavily",
        other => other,
    }
}

fn display_label(name: &str) -> String {
    title_case_label(display_capability_name(name))
}

/// A label in the §8 style: sentence case, words apart (`web-search` is
/// `Web search`).
fn title_case_label(label: &str) -> String {
    let label = label.replace(['-', '_'], " ");
    let mut chars = label.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    first.to_uppercase().chain(chars).collect()
}
