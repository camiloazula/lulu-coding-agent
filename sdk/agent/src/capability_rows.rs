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

use std::path::PathBuf;

use capabilities_core::{
    capability_statuses, owner_of, CanonicalTool, Capability, CapabilityGroup, CapabilityKind,
    CapabilitySetting, CapabilitySettingKind, CapabilityStatus, ClaimState, Registry, ToolClaims,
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
    /// Whether it has settings for `ctrl+e` to open: a provider's
    /// capability settings, or the key rows of a plugin's server.
    pub has_settings: bool,
    /// The keys the server of a plugin's `web_search` alias is owed from the
    /// credential store, when it declares any: `ctrl+e` opens their rows
    /// (`crate::server_keys`). `None` for a provider of the slot.
    pub keys: Option<capabilities_core::ServerSecrets>,
    /// A plugin that declares a `web_search` alias: where its claim stands.
    /// `None` for a provider of the slot.
    pub claim: Option<ClaimState>,
}

impl Member {
    /// What the row says on its right: a provider's key (`no key needed`,
    /// `not set`), or that a plugin serves it and where its claim stands
    /// (`plugin`, `plugin · off`, `plugin · shadowed by lulu-exa`).
    #[must_use]
    pub fn aside(&self) -> String {
        match &self.claim {
            None => self.key.words(),
            Some(state) => state
                .words()
                .map_or_else(|| "plugin".to_string(), |words| format!("plugin · {words}")),
        }
    }

    /// The plugin this member is, when it is one.
    #[must_use]
    pub fn plugin(&self) -> Option<&str> {
        self.id.strip_prefix(PLUGIN_MEMBER)
    }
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
                claim: None,
                keys: None,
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

/// The id prefix of a web search member that is a plugin: `plugin:<name>`.
pub const PLUGIN_MEMBER: &str = "plugin:";

/// The plugins' claims on the canonical names, from the capability that
/// keeps them (the plugins capability), when the registry holds one.
fn tool_claims(cfg: &Config, registry: &Registry) -> Option<Arc<dyn ToolClaims>> {
    capability_statuses(cfg, registry)
        .iter()
        .find_map(|status| status.capability().tool_claims())
}

/// The choices of `/websearch` (Settings › Integrations › Web search) for a
/// session in `workspace_dirs`: the providers of the `web-search` slot while
/// lulu still has in-tree backends, then every installed plugin that declares
/// a `web_search` alias, and whether web search is on. The in-tree part is
/// the first line and the owner override below it: removing the backends
/// (#770) deletes those and leaves the plugins' list. While a plugin owns `web_search` it is the one chosen and
/// web search is on, whatever the slot says (the slot's tool is withheld);
/// with no owner the slot's pick is, as before. Every frontend lists these.
#[must_use]
pub fn web_search_members(
    cfg: &Config,
    registry: &Registry,
    workspace_dirs: &[PathBuf],
) -> (Vec<Member>, bool) {
    let (mut members, mut on) = slot_members(cfg, registry, WEB_SEARCH);
    let claims: Vec<_> = tool_claims(cfg, registry)
        .map(|provider| provider.claims(cfg, workspace_dirs, None))
        .unwrap_or_default()
        .into_iter()
        .filter(|claim| claim.tool == CanonicalTool::WebSearch)
        .collect();
    if owner_of(&claims, CanonicalTool::WebSearch).is_some() {
        for member in &mut members {
            member.chosen = false;
        }
        on = true;
    }
    // Switched off by the config (a project that forbids web search): nothing
    // serves it, whatever the slot or a plugin says.
    let switched_off = CanonicalTool::WebSearch.switched_off(cfg);
    if switched_off {
        for member in &mut members {
            member.chosen = false;
        }
        on = false;
    }
    members.extend(claims.into_iter().map(|claim| Member {
        id: format!("{PLUGIN_MEMBER}{}", claim.plugin),
        chosen: claim.state == ClaimState::Owns,
        name: claim.plugin,
        description: claim.description,
        key: KeyState::NotNeeded,
        // Its key rows are the alias server's own (Settings › Integrations ›
        // MCP servers › <plugin>/<server>), not a capability setting.
        has_settings: claim.keys.is_some(),
        keys: claim.keys,
        claim: Some(claim.state),
    }));
    (members, on)
}

/// The search plugins of lulu's registry, the first the one to start with:
/// what the chooser names when no web search plugin is installed.
pub const WEB_SEARCH_PLUGINS: &[&str] =
    &["lulu-duckduckgo", "lulu-tavily", "lulu-exa", "lulu-brave"];

/// What the web search chooser says when no installed plugin declares a
/// `web_search` alias: that plainly, and the command that adds one. `None`
/// when one does. Every frontend shows it under the choices.
#[must_use]
pub fn web_search_no_plugin(members: &[Member]) -> Option<String> {
    if members.iter().any(|member| member.plugin().is_some()) {
        return None;
    }
    let (first, rest) = WEB_SEARCH_PLUGINS.split_first()?;
    Some(format!(
        "No web search plugin is installed. Add one with `lulu plugin add {first}` (or {}).",
        rest.join(", ")
    ))
}

/// What the web search chooser says under its choices, the same in every
/// frontend: that the config switches web search off here (a project that
/// forbids it), else that no search plugin is installed
/// ([`web_search_no_plugin`]), else nothing.
#[must_use]
pub fn web_search_notice(cfg: &Config, members: &[Member]) -> Option<String> {
    if CanonicalTool::WebSearch.switched_off(cfg) {
        return Some(crate::present::web_search_switched_off());
    }
    web_search_no_plugin(members)
}

/// The member of `members` that `text` names: its id, or its name without
/// regard to case (`duckduckgo`, `lulu-tavily`).
#[must_use]
pub fn web_search_member_named<'a>(members: &'a [Member], text: &str) -> Option<&'a Member> {
    let text = text.trim();
    members
        .iter()
        .find(|member| member.id == text)
        .or_else(|| {
            members
                .iter()
                .find(|member| member.name.eq_ignore_ascii_case(text))
        })
        .or_else(|| {
            members
                .iter()
                .find(|member| member.plugin().is_some_and(|plugin| plugin == text))
        })
}

/// Make member `id` of [`web_search_members`] the one web search uses, in
/// `c`: a plugin is turned on and every other plugin that claims
/// `web_search` off; a provider of the slot takes the slot (and is turned on
/// while web search is on), and every claiming plugin is turned off, since a
/// plugin that owns the name would serve it instead. Whether `id` could be
/// chosen.
pub fn apply_web_search_choice(
    c: &mut Config,
    registry: &Registry,
    workspace_dirs: &[PathBuf],
    id: &str,
) -> bool {
    let claims = tool_claims(c, registry);
    if let Some(plugin) = id.strip_prefix(PLUGIN_MEMBER) {
        return claims.is_some_and(|claims| {
            claims.choose(c, workspace_dirs, CanonicalTool::WebSearch, Some(plugin))
        });
    }
    let (members, on) = slot_members(c, registry, WEB_SEARCH);
    if !members.iter().any(|member| member.id == id) {
        return false;
    }
    c.set_capability_slot(WEB_SEARCH, id);
    if on {
        c.capabilities.entry(id.to_string()).or_default().enabled = true;
    }
    if let Some(claims) = claims {
        claims.choose(c, workspace_dirs, CanonicalTool::WebSearch, None);
    }
    true
}

/// What `/websearch [name]` asks for, the same in every frontend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebSearchAsk {
    /// No name: show the choices (the TUI's and the app's Integrations ›
    /// Web search, ACP's table).
    Open,
    /// Choose member `id` with [`apply_web_search_choice`], save it, rebuild,
    /// and say `said`.
    Choose { id: String, said: String },
    /// Nothing to change: say this.
    Say(String),
    /// The name is no choice, or one that cannot serve: say this as a failure.
    Error(String),
}

/// Read `/websearch [name]` against the choices of [`web_search_members`].
#[must_use]
pub fn web_search_ask(
    cfg: &Config,
    registry: &Registry,
    workspace_dirs: &[PathBuf],
    arg: &str,
) -> WebSearchAsk {
    if arg.trim().is_empty() {
        return WebSearchAsk::Open;
    }
    // Nothing chosen here would serve: the config switches web search off.
    if CanonicalTool::WebSearch.switched_off(cfg) {
        return WebSearchAsk::Error(crate::present::web_search_switched_off());
    }
    let (members, on) = web_search_members(cfg, registry, workspace_dirs);
    let Some(member) = web_search_member_named(&members, arg) else {
        return WebSearchAsk::Error(crate::present::unknown_web_search(arg, &members));
    };
    if member.chosen && on {
        return WebSearchAsk::Say(crate::present::web_search_already(&member.name));
    }
    let mut probe = cfg.clone();
    if !apply_web_search_choice(&mut probe, registry, workspace_dirs, &member.id) {
        return WebSearchAsk::Error(crate::present::web_search_refused(member));
    }
    WebSearchAsk::Choose {
        id: member.id.clone(),
        said: crate::present::web_search_chosen(&member.name),
    }
}

/// [`apply_web_search_choice`], saved: `enter` on a web search row. Whether
/// `id` is a member that could be chosen; the frontend reloads the agent
/// when it is.
pub fn choose_web_search(
    id: &str,
    registry: &Registry,
    workspace_dirs: &[PathBuf],
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> bool {
    // Judged once, on the config in force: the save applies the same choice.
    let mut probe = (**cfg).clone();
    if !apply_web_search_choice(&mut probe, registry, workspace_dirs, id) {
        return false;
    }
    apply_config_change(cfg, global_cfg, writer, |c| {
        apply_web_search_choice(c, registry, workspace_dirs, id);
    });
    true
}

#[cfg(test)]
mod tests;
