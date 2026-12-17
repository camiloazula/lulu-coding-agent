//! Settings › Capabilities and Web search (`app.md` §10, `tui.md` §9.12,
//! §10): what the agent can do and the programs behind it. Every name,
//! description and group is the capability's own
//! (`agent::capability_rows`).

use agent::capabilities_core::CapabilityGroup;
use agent::capability_rows::{
    self, build_rows, capability_page_fields, choose_web_search, slot_on, toggle_capability,
    toggle_slot, web_search_members, web_search_note, CapabilityNode, CapabilityRow, GroupState,
    SettingChange, SettingFieldKind,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, Context, ElementId, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, Window,
};

use super::index::setting_element;
use super::keys::KeyBoxes;
use super::kit::{self, ButtonPurpose, Tone};
use super::{SettingsSheet, Show, TextBox};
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

    /// The fields of a capability's settings, as rows under it.
    fn setting_rows(
        &mut self,
        capability: &CapabilityNode,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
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
                SettingFieldKind::Secret { set } => {
                    let placeholder = agent::present::Unset::Secret.render();
                    let placeholder = if set {
                        placeholder
                    } else {
                        agent::present::Unset::NotSet.render()
                    };
                    let state = self.field(
                        TextBox {
                            id: &input_id,
                            value: "",
                            placeholder: &placeholder,
                            masked: true,
                        },
                        window,
                        cx,
                    );
                    let reach = self.reach_of(&input_id);
                    rows.push(kit::field(
                        element,
                        &label,
                        kit::secret_box(&state, input_id.clone(), label.clone(), reach, tokens, cx),
                        None,
                        tokens,
                    ));
                }
                SettingFieldKind::Text { stored, default } => {
                    let placeholder = agent::present::Unset::Default(Some(&default)).render();
                    let state = self.field(
                        TextBox {
                            id: &input_id,
                            value: &stored.unwrap_or_default(),
                            placeholder: &placeholder,
                            masked: false,
                        },
                        window,
                        cx,
                    );
                    rows.push(kit::field(
                        element,
                        &label,
                        kit::input_box_keyed(&state, input_id.clone(), label.clone(), tokens),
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

    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    pub(super) fn capabilities_page(
        &mut self,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(integ) = self.backend.integrations.clone() else {
            return kit::page(
                &self.scroll,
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
        let config = self.backend.saver.config();
        let nodes = build_rows(&config, &integ.registry);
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
            let (this_group, element) = match node {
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
                CapabilityRow::Capability { .. } => continue,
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
                // A locked capability's settings are still the user's (io's
                // sandbox switches): only its own switch is locked.
                if !capability.settings.is_empty() {
                    let open =
                        self.capabilities.expanded.as_deref() == Some(capability.id.as_str());
                    let id = capability.id.clone();
                    entry.push(
                        div()
                            .child(kit::button(
                                ("capability-settings", at),
                                if open { "Hide settings" } else { "Settings" },
                                ButtonPurpose::Plain,
                                tokens,
                                cx.listener(move |settings, _, _, cx| {
                                    let open = settings.capabilities.expanded.as_deref()
                                        == Some(id.as_str());
                                    settings.capabilities.expanded = (!open).then(|| id.clone());
                                    cx.notify();
                                }),
                            ))
                            .into_any_element(),
                    );
                    if open {
                        let rows = self.setting_rows(capability, tokens, window, cx);
                        entry.push(kit::rows(rows, tokens));
                    }
                }
            }
            // The row, and under it the button and the fields of its settings,
            // are one entry of the list.
            listed.push(v_flex().gap(px(10.)).children(entry).into_any_element());
        }
        if !listed.is_empty() {
            body.push(kit::rows(listed, tokens));
        }
        kit::page(&self.scroll, "capabilities", "Capabilities", body, tokens)
    }

    // -- Web search -----------------------------------------------------

    pub(super) fn web_search_page(
        &mut self,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(integ) = self.backend.integrations.clone() else {
            return kit::page(
                &self.scroll,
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
        let config = self.backend.saver.config();
        // A project's plugins that claim `web_search` are choices too.
        let folders = self.skills_at(cx).folders;
        let (members, on) = web_search_members(&config, &integ.registry, &folders);
        let mut body = Vec::new();
        if let Some(words) = web_search_note(on) {
            body.push(kit::note("web-search-note", words, Tone::Muted, tokens));
        }
        if let Some(words) = capability_rows::web_search_notice(&config, &members) {
            body.push(kit::note("web-search-no-plugin", words, Tone::Hint, tokens));
        }
        for (at, member) in members.iter().enumerate() {
            let id = member.id.clone();
            let integ = integ.clone();
            let folders = folders.clone();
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
            if let Some(keys) = &member.keys {
                // A plugin's server is owed a key: its box sits under the plugin.
                let rows = self.keys_of(std::slice::from_ref(keys));
                let fields =
                    KeyBoxes::labelled(self, &rows, window, cx).draw(self, &rows, tokens, cx);
                body.push(
                    div()
                        .pl(px(32.))
                        .child(v_flex().gap(px(10.)).children(fields))
                        .into_any_element(),
                );
            }
        }
        kit::page(&self.scroll, "web-search", "Web search", body, tokens)
    }

    /// Show the settings of capability `id` under its row.
    pub(super) fn expand_capability(&mut self, id: String) {
        self.capabilities.expanded = Some(id);
    }
}
