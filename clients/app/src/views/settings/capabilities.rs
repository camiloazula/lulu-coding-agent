//! Settings › Capabilities and Web search (`app.md` §10, `tui.md` §9.12,
//! §10): what the agent can do and the programs behind it. Every name,
//! description and group is the capability's own
//! (`agent::capability_rows`).

use std::collections::HashMap;
use std::path::PathBuf;

use agent::capabilities_core::CapabilityGroup;
use agent::capability_rows::{
    self, build_rows, capability_page_fields, choose_web_search, slot_on, toggle_capability,
    toggle_slot, web_search_members, web_search_note, CapabilityNode, CapabilityRow, GroupState,
    Member, SettingChange, SettingFieldKind,
};
use agent::server_keys::KeyRow;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, Context, ElementId, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, Window,
};

use super::index::setting_element;
use super::keys::KeyBoxes;
use super::kit::{self, ButtonPurpose, Tone};
use super::{Integrations, SettingsSheet, Show, TextBox};
use crate::nav_sections::NavSection;
use crate::theme::Tokens;

/// What the Capabilities page keeps between draws.
#[derive(Default)]
pub(super) struct CapabilitiesPageState {
    /// The capability whose settings are shown under its row.
    expanded: Option<String>,
}

impl SettingsSheet {
    // -- Capabilities ---------------------------------------------------

    pub(super) fn toggle_cap(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.refuse_while_busy(cx) {
            return;
        }
        let Some(integ) = self.backend.integrations.clone() else {
            return;
        };
        let saver = self.backend.saver.clone();
        let changed = saver.with_docs(|cfg, global, writer| {
            let nodes = build_rows(cfg, &integ.registry);
            toggle_capability(&nodes, id, cfg, global, writer)
        });
        if changed {
            self.saved(None, Vec::new(), cx);
        }
    }

    fn toggle_slot_of(&mut self, slot: &str, cx: &mut Context<Self>) {
        if self.refuse_while_busy(cx) {
            return;
        }
        let Some(integ) = self.backend.integrations.clone() else {
            return;
        };
        let saver = self.backend.saver.clone();
        let changed = saver.with_docs(|cfg, global, writer| {
            let nodes = build_rows(cfg, &integ.registry);
            toggle_slot(&nodes, slot, cfg, global, writer)
        });
        if changed {
            self.saved(None, Vec::new(), cx);
        }
    }

    pub(super) fn flip_setting(&mut self, row_id: &str, cx: &mut Context<Self>) {
        if self.refuse_while_busy(cx) {
            return;
        }
        let Some(integ) = self.backend.integrations.clone() else {
            return;
        };
        let saver = self.backend.saver.clone();
        let change = saver.with_docs(|cfg, global, writer| {
            let nodes = build_rows(cfg, &integ.registry);
            capability_rows::set_setting(&nodes, row_id, None, cfg, global, writer)
        });
        self.setting_changed(change, cx);
    }

    /// Show what [`capability_rows::set_setting`] did: a change reloads the
    /// agent and ends an earlier refusal's words; a refused entry says the
    /// SDK's reason under the content, and nothing was written (the field
    /// shows the saved value again).
    pub(super) fn setting_changed(&mut self, change: SettingChange, cx: &mut Context<Self>) {
        match change {
            SettingChange::Rejected(reason) => self.say(Tone::Err, reason, cx),
            other if other.changed() => {
                self.status = None;
                self.saved(None, Vec::new(), cx);
            }
            _ => {}
        }
    }

    /// Show the settings of capability `id` under its row.
    pub(super) fn expand_capability(&mut self, id: String) {
        self.capabilities.expanded = Some(id);
    }
}

/// What one frame of the Capabilities page shows: the capabilities' rows,
/// and the boxes of the open capability's text settings, keyed as the field
/// book keys them.
pub(super) struct CapabilitiesShown {
    /// The rows, when an agent is running.
    nodes: Option<Vec<CapabilityRow>>,
    boxes: HashMap<String, Entity<InputState>>,
}

impl CapabilitiesShown {
    /// What the page shows now: the rows read from the config, and the box
    /// of each text setting of the capability whose settings are open, in
    /// their order.
    pub(super) fn of(
        settings: &mut SettingsSheet,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        let mut boxes = HashMap::new();
        let Some(integ) = settings.backend.integrations.clone() else {
            return Self { nodes: None, boxes };
        };
        let config = settings.backend.saver.config();
        let nodes = build_rows(&config, &integ.registry);
        for node in &nodes {
            let CapabilityRow::Capability {
                level: 0,
                capability,
            } = node
            else {
                continue;
            };
            let open = settings.capabilities.expanded.as_deref() == Some(capability.id.as_str());
            if capability.settings.is_empty() || !open {
                continue;
            }
            let (fields, _) = capability_page_fields(capability);
            for field in fields {
                let input_id = format!("i.{}", field.id);
                let state = match field.kind {
                    SettingFieldKind::Boolean { .. } => continue,
                    SettingFieldKind::Secret { set } => {
                        let placeholder = agent::present::Unset::Secret.render();
                        let placeholder = if set {
                            placeholder
                        } else {
                            agent::present::Unset::NotSet.render()
                        };
                        settings.field(
                            TextBox {
                                id: &input_id,
                                value: "",
                                placeholder: &placeholder,
                                masked: true,
                            },
                            window,
                            cx,
                        )
                    }
                    SettingFieldKind::Text { stored, default } => {
                        let placeholder = agent::present::Unset::Default(Some(&default)).render();
                        settings.field(
                            TextBox {
                                id: &input_id,
                                value: &stored.unwrap_or_default(),
                                placeholder: &placeholder,
                                masked: false,
                            },
                            window,
                            cx,
                        )
                    }
                };
                boxes.insert(input_id, state);
            }
        }
        Self {
            nodes: Some(nodes),
            boxes,
        }
    }

    pub(super) fn draw(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let Some(nodes) = &self.nodes else {
            return kit::page(
                &settings.scroll,
                "capabilities",
                "Capabilities",
                vec![kit::note(
                    "capabilities-none",
                    "No agent is running.",
                    Tone::Hint,
                    tokens,
                )],
                tokens,
            );
        };
        let mut body = vec![kit::note(
            "capabilities-note",
            "Changes apply from the next turn.",
            Tone::Muted,
            tokens,
        )];
        // A group's rows, closed into one list (rules between them) when the
        // next group starts or the nodes end.
        let mut group: Option<CapabilityGroup> = None;
        let mut listed: Vec<AnyElement> = Vec::new();
        for (at, node) in nodes.iter().enumerate() {
            let Some((this_group, element)) = node_row(at, node, tokens, cx) else {
                continue;
            };
            if group != Some(this_group) {
                if !listed.is_empty() {
                    body.push(kit::rows(std::mem::take(&mut listed), tokens));
                }
                group = Some(this_group);
                body.push(kit::heading(this_group.as_str(), tokens).into_any_element());
            }
            let mut entry = vec![element];
            if let CapabilityRow::Capability {
                level: 0,
                capability,
            } = node
            {
                entry.extend(self.settings_entry(settings, at, capability, tokens, cx));
            }
            // The row, and under it the button and the fields of its settings,
            // are one entry of the list.
            listed.push(v_flex().gap(px(10.)).children(entry).into_any_element());
        }
        if !listed.is_empty() {
            body.push(kit::rows(listed, tokens));
        }
        kit::page(
            &settings.scroll,
            "capabilities",
            "Capabilities",
            body,
            tokens,
        )
    }

    /// Under a capability's row, when it has settings: the button that shows
    /// or hides them, and the fields of its settings while they show. A
    /// locked capability's settings are still the user's (io's sandbox
    /// switches): only its own switch is locked.
    fn settings_entry(
        &self,
        settings: &SettingsSheet,
        at: usize,
        capability: &CapabilityNode,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> Vec<AnyElement> {
        let mut entry = Vec::new();
        if capability.settings.is_empty() {
            return entry;
        }
        let open = settings.capabilities.expanded.as_deref() == Some(capability.id.as_str());
        let id = capability.id.clone();
        entry.push(
            div()
                .child(kit::button(
                    ("capability-settings", at),
                    if open { "Hide settings" } else { "Settings" },
                    ButtonPurpose::Plain,
                    tokens,
                    cx.listener(move |settings, _, _, cx| {
                        let open = settings.capabilities.expanded.as_deref() == Some(id.as_str());
                        settings.capabilities.expanded = (!open).then(|| id.clone());
                        cx.notify();
                    }),
                ))
                .into_any_element(),
        );
        if open {
            let rows = self.setting_rows(settings, capability, tokens, cx);
            entry.push(kit::rows(rows, tokens));
        }
        entry
    }

    /// The fields of a capability's settings, as rows under it.
    fn setting_rows(
        &self,
        settings: &SettingsSheet,
        capability: &CapabilityNode,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let (fields, pointer) = capability_page_fields(capability);
        for field in fields {
            let input_id = format!("i.{}", field.id);
            let label = field.label.clone();
            let element = setting_element(&field);
            match field.kind {
                SettingFieldKind::Boolean { on } => {
                    let row_id = field.id.clone();
                    rows.push(kit::row(
                        element,
                        &label,
                        kit::switch(
                            (ElementId::from("setting-switch"), field.id.clone()),
                            on,
                            &label,
                            tokens,
                            SettingsSheet::on_switch(cx, move |settings, _, cx| {
                                settings.flip_setting(&row_id, cx);
                            }),
                        ),
                        None,
                        tokens,
                    ));
                }
                SettingFieldKind::Secret { .. } => {
                    let state = &self.boxes[&input_id];
                    let reach = settings.reach_of(&input_id);
                    rows.push(kit::field(
                        element,
                        &label,
                        kit::secret_box(state, input_id.clone(), label.clone(), reach, tokens, cx),
                        None,
                        tokens,
                    ));
                }
                SettingFieldKind::Text { .. } => {
                    let state = &self.boxes[&input_id];
                    rows.push(kit::field(
                        element,
                        &label,
                        kit::input_box_keyed(state, input_id.clone(), label.clone(), tokens),
                        None,
                        tokens,
                    ));
                }
            }
        }
        // The settings that are not here are on Security: say so, and go there.
        if let Some(words) = pointer {
            rows.push(
                h_flex()
                    .id((
                        ElementId::from("capability-security"),
                        capability.id.clone(),
                    ))
                    .items_center()
                    .justify_between()
                    .gap(px(16.))
                    .child(kit::note(
                        (
                            ElementId::from("capability-security-note"),
                            capability.id.clone(),
                        ),
                        words,
                        Tone::Muted,
                        tokens,
                    ))
                    .child(kit::button(
                        (
                            ElementId::from("capability-security-open"),
                            capability.id.clone(),
                        ),
                        "Open Security",
                        ButtonPurpose::Plain,
                        tokens,
                        cx.listener(|settings, _, window, cx| {
                            settings.show(&Show::section(NavSection::Security), window, cx);
                        }),
                    ))
                    .into_any_element(),
            );
        }
        rows
    }
}

/// A row of the list: a slot's switch over its members, or a capability's
/// own switch, with the group it is listed under. A slot's members are on
/// the Web search page: they have no row here.
fn node_row(
    at: usize,
    node: &CapabilityRow,
    tokens: &Tokens,
    cx: &mut Context<SettingsSheet>,
) -> Option<(CapabilityGroup, AnyElement)> {
    let row = match node {
        CapabilityRow::Group {
            slot,
            label,
            group,
            children,
            state,
        } => {
            let control = if *state == GroupState::Locked {
                kit::locked_word(tokens)
            } else {
                let slot = (*slot).to_string();
                kit::switch(
                    ("capability-switch", at),
                    slot_on(children),
                    label,
                    tokens,
                    SettingsSheet::on_switch(cx, move |settings, _, cx| {
                        settings.toggle_slot_of(&slot, cx);
                    }),
                )
            };
            (
                *group,
                kit::row(
                    ("capability", at),
                    label,
                    control,
                    Some(capability_rows::SLOT_DESCRIPTION),
                    tokens,
                ),
            )
        }
        CapabilityRow::Capability {
            level: 0,
            capability,
        } => {
            let control = if capability.locked {
                kit::locked_word(tokens)
            } else {
                let id = capability.id.clone();
                kit::switch(
                    ("capability-switch", at),
                    capability.enabled,
                    &capability.name,
                    tokens,
                    SettingsSheet::on_switch(cx, move |settings, _, cx| {
                        settings.toggle_cap(&id, cx);
                    }),
                )
            };
            (
                capability.group,
                kit::row(
                    ("capability", at),
                    &capability.name,
                    control,
                    Some(&capability.description),
                    tokens,
                ),
            )
        }
        // A slot's members are on the Web search page.
        CapabilityRow::Capability { .. } => return None,
    };
    Some(row)
}

/// What one frame of the Web search page shows: the plugins that claim web
/// search, what the page says of them, and the boxes of the keys a plugin's
/// server is owed.
pub(super) struct WebSearchShown {
    /// The agent's registry and servers, when one is running.
    integ: Option<Integrations>,
    /// The session's folders, whose plugins are choices too.
    folders: Vec<PathBuf>,
    members: Vec<Member>,
    /// Whether web search is on, as the page says it.
    note: Option<String>,
    /// Why no plugin searches, if none does.
    notice: Option<String>,
    /// Each member's keys and their boxes, in the members' order.
    keys: Vec<Option<(Vec<KeyRow>, KeyBoxes)>>,
}

impl WebSearchShown {
    /// What the page shows now: the members read from the config, and the
    /// boxes of each member's keys, in the members' order.
    pub(super) fn of(
        settings: &mut SettingsSheet,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        let Some(integ) = settings.backend.integrations.clone() else {
            return Self {
                integ: None,
                folders: Vec::new(),
                members: Vec::new(),
                note: None,
                notice: None,
                keys: Vec::new(),
            };
        };
        let config = settings.backend.saver.config();
        // A project's plugins that claim `web_search` are choices too.
        let folders = settings.skills_at(cx).folders;
        let (members, on) = web_search_members(&config, &integ.registry, &folders);
        let note = web_search_note(on);
        let notice = capability_rows::web_search_notice(&config, &members);
        let keys = members
            .iter()
            .map(|member| {
                let keys = member.keys.as_ref()?;
                let rows = settings.keys_of(std::slice::from_ref(keys));
                let boxes = KeyBoxes::labelled(settings, &rows, window, cx);
                Some((rows, boxes))
            })
            .collect();
        Self {
            integ: Some(integ),
            folders,
            members,
            note,
            notice,
            keys,
        }
    }

    pub(super) fn draw(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let Some(integ) = &self.integ else {
            return kit::page(
                &settings.scroll,
                "web-search",
                "Web search",
                vec![kit::note(
                    "web-search-none",
                    "No agent is running.",
                    Tone::Hint,
                    tokens,
                )],
                tokens,
            );
        };
        let mut body = Vec::new();
        if let Some(words) = self.note.clone() {
            body.push(kit::note("web-search-note", words, Tone::Muted, tokens));
        }
        if let Some(words) = self.notice.clone() {
            body.push(kit::note("web-search-no-plugin", words, Tone::Hint, tokens));
        }
        for (at, member) in self.members.iter().enumerate() {
            let id = member.id.clone();
            let integ = integ.clone();
            let folders = self.folders.clone();
            body.push(kit::choice(
                ("web-search-provider", at),
                &member.name,
                &format!("{}  ·  {}", member.description, member.aside()),
                member.chosen,
                tokens,
                cx.listener(move |settings, _, _, cx| {
                    if settings.refuse_while_busy(cx) {
                        return;
                    }
                    let saver = settings.backend.saver.clone();
                    let chosen = saver.with_docs(|cfg, global, writer| {
                        choose_web_search(&id, &integ.registry, &folders, cfg, global, writer)
                    });
                    if chosen {
                        settings.saved(None, Vec::new(), cx);
                    }
                }),
            ));
            if let Some((rows, boxes)) = &self.keys[at] {
                // A plugin's server is owed a key: its box sits under the plugin.
                let fields = boxes.draw(settings, rows, tokens, cx);
                body.push(
                    div()
                        .pl(px(32.))
                        .child(v_flex().gap(px(10.)).children(fields))
                        .into_any_element(),
                );
            }
        }
        kit::page(&settings.scroll, "web-search", "Web search", body, tokens)
    }
}
