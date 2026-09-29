//! The capabilities sheet (§10 `/capabilities`): every capability the
//! agent's registry holds, saved to the config.
//!
//! - A capability that cannot be turned off is `locked`.
//! - Any other is a toggle, unless it has settings: then it is a link, and
//!   its sub-screen holds its toggle and its settings.
//! - Capabilities that share a slot (the web-search backends) are one link,
//!   showing the one in use. Its sub-screen turns the slot on or off,
//!   chooses the backend, and holds each backend's settings.
//!
//! A change rebuilds the agent (`ReloadConfig`) so it applies from the next
//! turn, never in the middle of one.

use std::sync::Arc;

use agent::capabilities_core::CapabilitySettingKind;
use agent::Config;
use agent::Registry;

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use crate::config_writer::ConfigWriter;
use crate::format::Unset;

mod view_model;

#[cfg(test)]
use agent::capabilities_core::{capability_statuses_from, Capability, CapabilityKind};
#[cfg(test)]
use view_model::group_capabilities;
use view_model::{build_rows, CapabilityNode, GroupState, Row as Node};

/// A sub-screen's row that turns its whole slot on or off.
const SLOT: &str = "slot";

/// What a sub-screen is about.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Opened {
    /// The capabilities sharing the slot labelled so.
    Slot(String),
    /// One capability with settings, by id.
    Capability(String),
}

#[derive(Debug)]
pub(crate) struct CapabilitiesSheet {
    /// The agent's registry: the sheet lists its capabilities, no others.
    registry: Arc<Registry>,
    nodes: Vec<Node>,
    /// The list of every capability.
    list: Sheet,
    /// The open sub-screen, over the list.
    sub: Option<Box<(Opened, Sheet)>>,
}

impl CapabilitiesSheet {
    pub(crate) fn new(cfg: &Config, registry: Arc<Registry>) -> Self {
        let nodes = build_rows(cfg, &registry);
        let list = Sheet::new("Capabilities", Scope::Saved, list_rows(&nodes)).with_note(
            "One web-search backend is used at a time; changes apply from the next turn.",
        );
        Self {
            registry,
            nodes,
            list,
            sub: None,
        }
    }

    /// Opened on the sub-screen of capability `id`, its first setting
    /// focused: how `/ddg`, `/exa` and `/tavily` open.
    pub(crate) fn opened_on(cfg: &Config, registry: Arc<Registry>, id: &str) -> Self {
        let mut sheet = Self::new(cfg, registry);
        let opened = sheet.nodes.iter().find_map(|node| match node {
            Node::Group {
                label, children, ..
            } if children.iter().any(|cap| cap.id == id) => Some(Opened::Slot(label.clone())),
            Node::Capability { level: 0, cap, .. }
                if cap.id == id && !cap.locked && !cap.settings.is_empty() =>
            {
                Some(Opened::Capability(id.to_string()))
            }
            _ => None,
        });
        if let Some(opened) = opened {
            sheet.list.set_focus(&link_id(&opened));
            sheet.open(opened);
            let first = sheet
                .find(id)
                .and_then(|cap| cap.settings.first())
                .map_or_else(|| cap_id(id), |setting| setting_id(id, setting.key()));
            if let Some((_, sub)) = sheet.sub.as_deref_mut() {
                sub.set_focus(&first);
            }
        }
        sheet
    }

    fn find(&self, id: &str) -> Option<&CapabilityNode> {
        self.nodes.iter().find_map(|node| match node {
            Node::Capability { cap, .. } if cap.id == id => Some(cap),
            _ => None,
        })
    }

    fn open(&mut self, opened: Opened) {
        let (title, rows) = self.sub_screen(&opened);
        let sub = Sheet::new(&title, Scope::Saved, rows).going_back();
        self.sub = Some(Box::new((opened, sub)));
    }

    /// A sub-screen's title and rows.
    fn sub_screen(&self, opened: &Opened) -> (String, Vec<Row>) {
        match opened {
            Opened::Slot(label) => {
                let Some(Node::Group {
                    children, state, ..
                }) = self
                    .nodes
                    .iter()
                    .find(|node| matches!(node, Node::Group { label: l, .. } if l == label))
                else {
                    return (label.clone(), Vec::new());
                };
                let mut rows = vec![slot_row(label, *state)];
                let parent_disabled = *state == GroupState::Disabled;
                rows.extend(
                    children
                        .iter()
                        .map(|cap| member_row(cap, parent_disabled).in_group("Backend")),
                );
                for cap in children {
                    rows.extend(settings_rows(cap));
                }
                (label.clone(), rows)
            }
            Opened::Capability(id) => match self.find(id) {
                Some(cap) => {
                    let mut rows = vec![toggle_row(cap)];
                    rows.extend(settings_rows(cap));
                    (cap.name.clone(), rows)
                }
                None => (id.clone(), Vec::new()),
            },
        }
    }

    /// Read the registry and the config again into both screens.
    fn rebuild(&mut self, cfg: &Config) {
        self.nodes = build_rows(cfg, &self.registry);
        self.list.set_rows(list_rows(&self.nodes));
        if let Some((opened, _)) = self.sub.as_deref() {
            let (_, rows) = self.sub_screen(opened);
            if let Some((_, sub)) = self.sub.as_deref_mut() {
                sub.set_rows(rows);
            }
        }
    }

    /// Apply `change` to the config, save it, and show the result.
    fn change(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
        change: impl Fn(&mut Config),
    ) -> PanelAction {
        super::apply_config_change(cfg, global_cfg, writer, change);
        self.rebuild(cfg);
        PanelAction::ReloadConfig
    }

    /// `space` on a capability: turn it on or off. A capability that holds
    /// a slot, or is turned on, takes the slot.
    fn toggle(
        &mut self,
        id: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let Some(cap) = self.find(id).filter(|cap| !cap.locked).cloned() else {
            return PanelAction::None;
        };
        self.change(cfg, global_cfg, writer, |c| {
            let enabled = !cap.enabled;
            if enabled || cap.selected {
                if let Some(slot) = cap.slot {
                    c.set_capability_slot(slot.to_string(), cap.id.clone());
                }
            }
            c.capabilities.entry(cap.id.clone()).or_default().enabled = enabled;
        })
    }

    /// `enter` on a slot's backend: use it.
    fn choose(
        &mut self,
        id: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let Some(cap) = self.find(id).filter(|cap| !cap.locked).cloned() else {
            return PanelAction::None;
        };
        let Some(slot) = cap.slot else {
            return PanelAction::None;
        };
        self.change(cfg, global_cfg, writer, |c| {
            c.set_capability_slot(slot.to_string(), cap.id.clone());
        })
    }

    /// `space` on a slot: turn every backend in it on, or all off when all
    /// are on.
    fn toggle_slot(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let Some((Opened::Slot(label), _)) = self.sub.as_deref() else {
            return PanelAction::None;
        };
        let Some((children, state)) = self.nodes.iter().find_map(|node| match node {
            Node::Group {
                label: l,
                children,
                state,
            } if l == label => Some((children.clone(), *state)),
            _ => None,
        }) else {
            return PanelAction::None;
        };
        if state == GroupState::Locked {
            return PanelAction::None;
        }
        let enable = state != GroupState::Enabled;
        self.change(cfg, global_cfg, writer, |c| {
            for cap in children.iter().filter(|cap| !cap.locked) {
                c.capabilities.entry(cap.id.clone()).or_default().enabled = enable;
            }
        })
    }

    /// A setting's new value, from the field editor (`text`) or a toggle
    /// (`None`: the other boolean).
    fn set(
        &mut self,
        row: &str,
        text: Option<&str>,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let Some((id, key)) = row
            .strip_prefix(SETTING)
            .and_then(|rest| rest.split_once('/'))
        else {
            return PanelAction::None;
        };
        let Some(setting) = self
            .find(id)
            .and_then(|cap| cap.settings.iter().find(|setting| setting.key() == key))
            .copied()
        else {
            return PanelAction::None;
        };
        let input = match text {
            Some(text) => text.to_string(),
            None => (!boolean_value(cfg, id, setting)).to_string(),
        };
        let value = setting.normalize_input(&input);
        let id = id.to_string();
        self.change(cfg, global_cfg, writer, |c| match &value {
            Some(value) => c.set_capability_config_value(&id, setting.key(), value.clone()),
            None => c.remove_capability_config(&id, setting.key()),
        })
    }
}

/// A capability as another page lists it (the integrations page's search
/// backends).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) name: String,
    pub(crate) description: String,
    /// On, and holding its slot.
    pub(crate) in_use: bool,
}

/// Capability `id` as the registry holds it, if it does.
pub(crate) fn listed(cfg: &Config, registry: &Registry, id: &str) -> Option<Listed> {
    build_rows(cfg, registry)
        .into_iter()
        .find_map(|node| match node {
            Node::Capability { cap, .. } if cap.id == id => Some(cap),
            Node::Group { children, .. } => children.into_iter().find(|cap| cap.id == id),
            Node::Capability { .. } => None,
        })
        .map(|cap| Listed {
            name: cap.name,
            description: cap.description,
            in_use: cap.enabled && cap.selected,
        })
}

/// Row ids: a capability, a setting, a slot's link.
const CAPABILITY: &str = "cap:";
const SETTING: &str = "set:";
const SLOT_LINK: &str = "slot:";

fn cap_id(id: &str) -> String {
    format!("{CAPABILITY}{id}")
}

fn setting_id(id: &str, key: &str) -> String {
    format!("{SETTING}{id}/{key}")
}

fn link_id(opened: &Opened) -> String {
    match opened {
        Opened::Slot(label) => format!("{SLOT_LINK}{label}"),
        Opened::Capability(id) => cap_id(id),
    }
}

/// The list: a slot is a link showing its backend in use (or `off`); a
/// capability with settings a link showing `on` or `off`; any other a
/// toggle, or `locked`.
fn list_rows(nodes: &[Node]) -> Vec<Row> {
    nodes
        .iter()
        .filter_map(|node| match node {
            Node::Group {
                label,
                children,
                state,
            } => {
                let value = match state {
                    GroupState::Disabled => "off".to_string(),
                    GroupState::Locked => "locked".to_string(),
                    GroupState::Enabled | GroupState::Mixed => children
                        .iter()
                        .find(|cap| cap.selected)
                        .map_or_else(|| "off".to_string(), |cap| cap.name.clone()),
                };
                Some(
                    Row::link(&link_id(&Opened::Slot(label.clone())), label, &value)
                        .describe(&format!("{} backends", children.len())),
                )
            }
            Node::Capability { level: 0, cap, .. } => Some(
                if !cap.locked && !cap.settings.is_empty() {
                    Row::link(&cap_id(&cap.id), &cap.name, on_off(cap.enabled))
                } else if cap.locked {
                    Row::locked(&cap_id(&cap.id), &cap.name)
                } else {
                    Row::toggle(&cap_id(&cap.id), &cap.name, cap.enabled)
                }
                .describe(&cap.description),
            ),
            // A slot's backends are on its sub-screen.
            Node::Capability { .. } => None,
        })
        .collect()
}

const fn on_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

/// A slot's switch: `on` while every backend in it is on.
fn slot_row(label: &str, state: GroupState) -> Row {
    match state {
        GroupState::Locked => Row::locked(SLOT, label),
        GroupState::Mixed => {
            Row::toggle(SLOT, label, false).detail("Some backends are off; space turns them all on")
        }
        state => Row::toggle(SLOT, label, state == GroupState::Enabled),
    }
}

/// A slot's backend: chosen while it holds the slot and the slot is on.
fn member_row(cap: &CapabilityNode, parent_disabled: bool) -> Row {
    let row = if cap.locked {
        Row::locked(&cap_id(&cap.id), &cap.name)
    } else if cap.multi_slot {
        Row::choice(
            &cap_id(&cap.id),
            &cap.name,
            cap.selected && !parent_disabled,
        )
    } else {
        Row::toggle(&cap_id(&cap.id), &cap.name, cap.enabled && !parent_disabled)
    };
    row.describe(&cap.description)
}

/// A capability's own switch on its sub-screen.
fn toggle_row(cap: &CapabilityNode) -> Row {
    if cap.locked {
        Row::locked(&cap_id(&cap.id), &cap.name)
    } else {
        Row::toggle(&cap_id(&cap.id), &cap.name, cap.enabled)
    }
    .describe(&cap.description)
}

/// A capability's settings under its name: a value, a secret (never held
/// here, only whether it is set), or a boolean toggle.
fn settings_rows(cap: &CapabilityNode) -> Vec<Row> {
    cap.settings
        .iter()
        .zip(&cap.values)
        .map(|(setting, stored)| {
            let id = setting_id(&cap.id, setting.key());
            let label = crate::format::label(setting.label());
            let row = if setting.kind() == CapabilitySettingKind::Boolean {
                let on = stored.as_deref().map_or_else(
                    || setting.default().display() == "true",
                    |value| value == "true",
                );
                Row::toggle(&id, &label, on)
            } else if setting.sensitive() {
                let unset = if stored.is_some() {
                    Unset::Secret
                } else {
                    Unset::NotSet
                };
                Row::value(&id, &label, None, unset).secret()
            } else {
                let default = setting.default().display();
                Row::value(
                    &id,
                    &label,
                    stored.as_deref(),
                    Unset::Default(Some(&default)),
                )
            };
            row.in_group(&format!("{} settings", cap.name))
        })
        .collect()
}

/// The boolean setting's value now, its default when unset.
fn boolean_value(
    cfg: &Config,
    id: &str,
    setting: agent::capabilities_core::CapabilitySetting,
) -> bool {
    cfg.capability_config_value(id, setting.key())
        .and_then(|value| setting.value_text(value))
        .map_or_else(
            || setting.default().display() == "true",
            |value| value == "true",
        )
}

impl SheetOwner for CapabilitiesSheet {
    fn sheet(&self) -> &Sheet {
        self.sub.as_deref().map_or(&self.list, |(_, sub)| sub)
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        match self.sub.as_deref_mut() {
            Some((_, sub)) => sub,
            None => &mut self.list,
        }
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        match event {
            SheetEvent::Close => PanelAction::Close,
            SheetEvent::Back => {
                self.sub = None;
                PanelAction::None
            }
            SheetEvent::Open(row) => {
                let opened = if let Some(label) = row.strip_prefix(SLOT_LINK) {
                    Opened::Slot(label.to_string())
                } else if let Some(id) = row.strip_prefix(CAPABILITY) {
                    Opened::Capability(id.to_string())
                } else {
                    return PanelAction::None;
                };
                self.open(opened);
                PanelAction::None
            }
            SheetEvent::Toggle(row) if row == SLOT => self.toggle_slot(cfg, global_cfg, writer),
            SheetEvent::Toggle(row) if row.starts_with(SETTING) => {
                self.set(&row, None, cfg, global_cfg, writer)
            }
            SheetEvent::Toggle(row) => match row.strip_prefix(CAPABILITY) {
                Some(id) => self.toggle(id, cfg, global_cfg, writer),
                None => PanelAction::None,
            },
            SheetEvent::Choose(row) => match row.strip_prefix(CAPABILITY) {
                Some(id) => self.choose(id, cfg, global_cfg, writer),
                None => PanelAction::None,
            },
            SheetEvent::Save { row, value } => {
                self.set(&row, Some(&value), cfg, global_cfg, writer)
            }
            _ => PanelAction::None,
        }
    }
}

#[cfg(test)]
mod tests;
