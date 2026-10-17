//! The capabilities sheet (§10 `/capabilities`): every capability the
//! agent's registry holds, saved to the config.
//!
//! - A capability that cannot be turned off is `locked`.
//! - Any other is a toggle, unless it has settings: then it is a link, and
//!   its sub-screen holds its toggle and its settings.
//! - Capabilities that share a slot (the web search providers) are one
//!   toggle that turns the slot on or off. Which one it uses, and each
//!   one's settings, live in one section of the integrations page
//!   ([`slot_members`], [`CapabilitiesSheet::settings_of`]).
//!
//! A change rebuilds the agent (`ReloadConfig`) so it applies from the next
//! turn, never in the middle of one.

use std::sync::Arc;

use agent::capabilities_core::CapabilitySettingKind;
use agent::Config;
use agent::Registry;

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use crate::format::Unset;
use agent::config_writer::ConfigWriter;

mod view_model;

#[cfg(test)]
use agent::capabilities_core::{
    capability_statuses_from, Capability, CapabilityGroup, CapabilityKind,
};
use view_model::{build_rows, CapabilityNode, GroupState, Row as Node};

/// What a sub-screen is about.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Opened {
    /// One capability with settings, by id: its switch and its settings.
    Capability(String),
    /// A slot member's settings alone, by id (a web search provider's,
    /// opened from the integrations page).
    Settings(String),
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
        let list = Sheet::new("Capabilities", Scope::Saved, list_rows(&nodes))
            .with_note("Changes apply from the next turn.");
        Self {
            registry,
            nodes,
            list,
            sub: None,
        }
    }

    /// Only the settings of slot member `id` (a web search provider), its
    /// first setting focused: what `ctrl+e` on a provider of the
    /// integrations page opens.
    pub(crate) fn settings_of(cfg: &Config, registry: Arc<Registry>, id: &str) -> Self {
        let mut sheet = Self::new(cfg, registry);
        sheet.open(Opened::Settings(id.to_string()));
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
            Opened::Capability(id) => match self.find(id) {
                Some(cap) => {
                    let mut rows = vec![toggle_row(cap)];
                    rows.extend(settings_rows(cap));
                    (cap.name.clone(), rows)
                }
                None => (id.clone(), Vec::new()),
            },
            Opened::Settings(id) => match self.find(id) {
                Some(cap) => (cap.name.clone(), provider_settings_rows(cap)),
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
        agent::config_writer::apply_config_change(cfg, global_cfg, writer, change);
        self.rebuild(cfg);
        PanelAction::ReloadConfig
    }

    /// `enter` on a capability: turn it on or off. A capability that holds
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

    /// `enter` on a slot: while one of its members holds it, turn every
    /// member off; otherwise turn every member on, and the one chosen
    /// takes it again.
    fn toggle_slot(
        &mut self,
        slot: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let Some((children, state)) = self.nodes.iter().find_map(|node| match node {
            Node::Group {
                slot: id,
                children,
                state,
                ..
            } if *id == slot => Some((children.clone(), *state)),
            _ => None,
        }) else {
            return PanelAction::None;
        };
        if state == GroupState::Locked {
            return PanelAction::None;
        }
        let enable = !slot_on(&children);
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
        let Some((id, key)) = setting_of(row) else {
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

/// Whether a slot is on: one of its members holds it.
fn slot_on(members: &[CapabilityNode]) -> bool {
    members.iter().any(|cap| cap.selected)
}

/// Whether a provider needs an API key, and whether it has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyState {
    NotNeeded,
    Set,
    NotSet,
}

impl KeyState {
    /// The §8 words for it: `no key needed`, `••••••••  set`, `not set`.
    pub(crate) fn words(self) -> String {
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
pub(crate) struct Member {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) description: String,
    /// The one the slot uses: the member holding it, or, while the slot is
    /// off, the one that holds it when it is turned on.
    pub(crate) chosen: bool,
    /// Its secret setting (the API key), if it has one.
    pub(crate) key: KeyState,
    /// Whether it has settings for `ctrl+e` to open.
    pub(crate) has_settings: bool,
}

/// The members of `slot` the registry holds, as the Capabilities tab sorts
/// them, and whether the slot is on. A provider the registry gains is
/// listed with no change here.
pub(crate) fn slot_members(cfg: &Config, registry: &Registry, slot: &str) -> (Vec<Member>, bool) {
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
fn members_of(nodes: &[Node], slot: &str) -> Vec<CapabilityNode> {
    nodes
        .iter()
        .flat_map(|node| match node {
            Node::Group { children, .. } => children.clone(),
            Node::Capability { level: 0, cap } => vec![cap.clone()],
            Node::Capability { .. } => Vec::new(),
        })
        .filter(|cap| cap.slot == Some(slot))
        .collect()
}

/// The settings of every member of `slot`, as the palette lists them
/// (§9.13): each under its member's name (`Exa › API key`), so the name
/// finds them, its id the one [`CapabilitiesSheet::settings_of`] focuses.
pub(crate) fn slot_settings_rows(cfg: &Config, registry: &Registry, slot: &str) -> Vec<Row> {
    let trail = crate::glyph::Glyph::Focus.as_str();
    members_of(&build_rows(cfg, registry), slot)
        .iter()
        .flat_map(|cap| {
            provider_settings_rows(cap).into_iter().map(|row| Row {
                label: format!("{} {trail} {}", cap.name, row.label),
                ..row
            })
        })
        .collect()
}

/// The capability a setting row's id names, and the setting's key.
pub(crate) fn setting_of(row: &str) -> Option<(&str, &str)> {
    row.strip_prefix(SETTING)?.split_once('/')
}

/// Row ids: a capability, a setting, a slot's switch.
const CAPABILITY: &str = "cap:";
const SETTING: &str = "set:";
const SLOT: &str = "slot:";

fn cap_id(id: &str) -> String {
    format!("{CAPABILITY}{id}")
}

fn setting_id(id: &str, key: &str) -> String {
    format!("{SETTING}{id}/{key}")
}

fn slot_id(slot: &str) -> String {
    format!("{SLOT}{slot}")
}

/// What a slot's one switch says it is: its members are its backends, one
/// at a time, chosen on the integrations page.
const SLOT_DESCRIPTION: &str = "One backend at a time, chosen in Integrations";

/// The list, under each capability's group (§9.12, the settings mockup): a
/// slot is a toggle, `on` while one of its members holds it; a capability
/// with settings a link showing `on` or `off`; any other a toggle, or
/// `locked`.
fn list_rows(nodes: &[Node]) -> Vec<Row> {
    nodes
        .iter()
        .filter_map(|node| match node {
            Node::Group {
                slot,
                label,
                group,
                children,
                state,
            } => Some(
                if *state == GroupState::Locked {
                    Row::locked(&slot_id(slot), label)
                } else {
                    Row::toggle(&slot_id(slot), label, slot_on(children))
                }
                .describe(SLOT_DESCRIPTION)
                .in_group(group.as_str()),
            ),
            Node::Capability { level: 0, cap, .. } => Some(
                if !cap.locked && !cap.settings.is_empty() {
                    Row::link(&cap_id(&cap.id), &cap.name, on_off(cap.enabled))
                } else if cap.locked {
                    Row::locked(&cap_id(&cap.id), &cap.name)
                } else {
                    Row::toggle(&cap_id(&cap.id), &cap.name, cap.enabled)
                }
                .describe(&cap.description)
                .in_group(cap.group.as_str()),
            ),
            // A slot's members are on the integrations page.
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

/// A slot member's settings on its own sub-screen, under its title: no
/// group heading.
fn provider_settings_rows(cap: &CapabilityNode) -> Vec<Row> {
    settings_rows(cap)
        .into_iter()
        .map(|row| Row { group: None, ..row })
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
                if let Some(id) = row.strip_prefix(CAPABILITY) {
                    self.open(Opened::Capability(id.to_string()));
                }
                PanelAction::None
            }
            SheetEvent::Toggle(row) if row.starts_with(SETTING) => {
                self.set(&row, None, cfg, global_cfg, writer)
            }
            SheetEvent::Toggle(row) => {
                if let Some(slot) = row.strip_prefix(SLOT) {
                    self.toggle_slot(slot, cfg, global_cfg, writer)
                } else if let Some(id) = row.strip_prefix(CAPABILITY) {
                    self.toggle(id, cfg, global_cfg, writer)
                } else {
                    PanelAction::None
                }
            }
            SheetEvent::Save { row, value } => {
                self.set(&row, Some(&value), cfg, global_cfg, writer)
            }
            _ => PanelAction::None,
        }
    }
}

#[cfg(test)]
mod tests;
