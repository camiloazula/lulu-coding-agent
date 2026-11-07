//! The capabilities sheet (§10 `/capabilities`): every capability the
//! agent's registry holds, saved to the config.
//!
//! - A capability that cannot be turned off is `locked`.
//! - Any other is a toggle, unless it has settings: then it is a link, and
//!   its sub-screen holds its toggle and its settings.
//! - Capabilities that share a slot (the web search providers) are one
//!   toggle that turns the slot on or off. Which one it uses, and each
//!   one's settings, live in one section of the integrations page
//!   ([`agent::capability_rows::slot_members`],
//!   [`CapabilitiesSheet::settings_of`]).
//!
//! The rows and the changes are the SDK's (`agent::capability_rows`), the
//! same the app's window uses. A change rebuilds the agent (`ReloadConfig`)
//! so it applies from the next turn, never in the middle of one.

use std::sync::Arc;

use agent::capability_rows::{
    self, build_rows, cap_id, find_capability, members_of, setting_fields, slot_id, slot_on,
    CapabilityNode, GroupState, Row as Node, SettingChange, SettingField, SettingFieldKind,
    CAPABILITY, SETTING, SLOT, SLOT_DESCRIPTION,
};
use agent::config_writer::ConfigWriter;
use agent::Config;
use agent::Registry;

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use crate::format::Unset;

#[cfg(test)]
use agent::capabilities_core::{capability_statuses_from, Capability, CapabilityKind};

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
        find_capability(&self.nodes, id)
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

    /// Show the result of a change the SDK made, when it made one: the agent
    /// reloads.
    fn changed(&mut self, changed: bool, cfg: &Config) -> PanelAction {
        if !changed {
            return PanelAction::None;
        }
        self.rebuild(cfg);
        PanelAction::ReloadConfig
    }

    /// Show what [`capability_rows::set_setting`] did: a refused entry is a
    /// notice with the SDK's reason, and nothing was written, so the row
    /// keeps its value and the agent is not reloaded.
    fn setting_changed(&mut self, change: SettingChange, cfg: &Config) -> PanelAction {
        match change {
            SettingChange::Rejected(reason) => PanelAction::Message(reason),
            other => self.changed(other.changed(), cfg),
        }
    }
}

/// The settings of every member of `slot`, as the palette lists them
/// (§9.13): each under its member's name (`Exa › API key`), so the
/// name finds them, its id the one [`CapabilitiesSheet::settings_of`]
/// focuses.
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

/// The list, under each capability's group (§9.12, the settings mockup): a
/// slot is a toggle, `on` while one of its members holds it; a capability
/// with settings a link showing `on`, `off` or `locked` (a locked one's
/// settings are still the user's: io's sandbox switches); any other a
/// toggle, or `locked`.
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
                if !cap.settings.is_empty() {
                    let state = if cap.locked {
                        "locked"
                    } else {
                        on_off(cap.enabled)
                    };
                    Row::link(&cap_id(&cap.id), &cap.name, state)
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
    setting_fields(cap)
        .into_iter()
        .map(|field| setting_row(field).in_group(&format!("{} settings", cap.name)))
        .collect()
}

/// A setting's row.
fn setting_row(field: SettingField) -> Row {
    let SettingField {
        id, label, kind, ..
    } = field;
    match kind {
        SettingFieldKind::Boolean { on } => Row::toggle(&id, &label, on),
        SettingFieldKind::Secret { set } => {
            let unset = if set { Unset::Secret } else { Unset::NotSet };
            Row::value(&id, &label, None, unset).secret()
        }
        SettingFieldKind::Text { stored, default } => Row::value(
            &id,
            &label,
            stored.as_deref(),
            Unset::Default(Some(&default)),
        ),
    }
}

/// A slot member's settings on its own sub-screen, under its title: no
/// group heading.
fn provider_settings_rows(cap: &CapabilityNode) -> Vec<Row> {
    settings_rows(cap)
        .into_iter()
        .map(|row| Row { group: None, ..row })
        .collect()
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
        let changed = match event {
            SheetEvent::Close => return PanelAction::Close,
            SheetEvent::Back => {
                self.sub = None;
                return PanelAction::None;
            }
            SheetEvent::Open(row) => {
                if let Some(id) = row.strip_prefix(CAPABILITY) {
                    self.open(Opened::Capability(id.to_string()));
                }
                return PanelAction::None;
            }
            SheetEvent::Toggle(row) if row.starts_with(SETTING) => {
                let change =
                    capability_rows::set_setting(&self.nodes, &row, None, cfg, global_cfg, writer);
                return self.setting_changed(change, cfg);
            }
            SheetEvent::Toggle(row) => {
                if let Some(slot) = row.strip_prefix(SLOT) {
                    capability_rows::toggle_slot(&self.nodes, slot, cfg, global_cfg, writer)
                } else if let Some(id) = row.strip_prefix(CAPABILITY) {
                    capability_rows::toggle_capability(&self.nodes, id, cfg, global_cfg, writer)
                } else {
                    false
                }
            }
            SheetEvent::Save { row, value } => {
                let change = capability_rows::set_setting(
                    &self.nodes,
                    &row,
                    Some(&value),
                    cfg,
                    global_cfg,
                    writer,
                );
                return self.setting_changed(change, cfg);
            }
            _ => false,
        };
        self.changed(changed, cfg)
    }
}

#[cfg(test)]
mod tests;
