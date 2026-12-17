//! Settings › Capabilities, MCP servers and Web search (`app.md`
//! §10, `tui.md` §9.12, §10): what the agent can do and the servers and
//! programs behind it. Every name, description and group is the capability's
//! own (`agent::capability_rows`); the MCP form's fields and words are
//! `agent::mcp_config`'s.

use agent::capabilities_core::{CapabilityGroup, McpServerStatus};
use agent::capability_rows::{
    self, build_rows, capability_page_fields, choose_web_search, slot_on, toggle_capability,
    toggle_slot, web_search_members, web_search_note, CapabilityNode, CapabilityRow, GroupState,
    SettingChange, SettingFieldKind,
};
use agent::mcp_config::{self, ServerField, ServerFormKind, ServerState, ServerTestStanding};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, Context, ElementId, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::index::setting_element;
use super::keys::KeyBoxes;
use super::kit::{self, ButtonPurpose, Tone};
use super::{SettingsSheet, Show, TextBox};
use crate::icons::Glyph;
use crate::settings::SaveError;

/// Why the servers were not read again after their config was saved: the
/// file was not written, or the reload failed.
#[derive(Debug, thiserror::Error)]
enum ServersSaveError {
    /// The config file was not written.
    #[error(transparent)]
    Save(#[from] SaveError),
    /// The servers could not be read again.
    #[error(transparent)]
    Reload(#[from] capability_mcp::McpError),
}
use crate::nav_sections::NavSection;
use crate::theme::{TextRole, Tokens, Type as _};

/// What the Capabilities page keeps between draws.
#[derive(Default)]
pub(super) struct CapabilitiesPageState {
    /// The capability whose settings are shown under its row.
    expanded: Option<String>,
}

/// What the MCP servers page keeps between draws.
#[derive(Default)]
pub(super) struct McpPageState {
    /// The MCP server whose form is open.
    pub(super) server: Option<String>,
    /// Delete was pressed on that server and is waiting to be confirmed.
    pub(super) asking_delete: bool,
    /// Where the open server's own test stands.
    pub(super) test: ServerTestStanding,
    /// The open server's raw error is shown under its status.
    pub(super) raw_open: bool,
}

/// The id of an MCP form's trust row.
pub(super) const MCP_TRUSTED: &str = "mcp.trusted";

/// The id a typed MCP field's box and its row have, the same whichever
/// transport the form is for (its input's key is this with `i.` before it).
pub(super) fn mcp_key(field: ServerField) -> &'static str {
    match field {
        ServerField::Name => "mcp.name",
        ServerField::Primary => "mcp.primary",
        ServerField::BearerToken => "mcp.token",
        ServerField::Secondary => "mcp.secondary",
        ServerField::Map => "mcp.map",
        ServerField::MapFrom => "mcp.mapfrom",
        ServerField::StartupTimeout => "mcp.startup",
        ServerField::ToolTimeout => "mcp.tool",
    }
}

fn mcp_field(key: &str) -> Option<ServerField> {
    [
        ServerField::Name,
        ServerField::Primary,
        ServerField::BearerToken,
        ServerField::Secondary,
        ServerField::Map,
        ServerField::MapFrom,
        ServerField::StartupTimeout,
        ServerField::ToolTimeout,
    ]
    .into_iter()
    .find(|field| mcp_key(*field) == key)
}

impl SettingsSheet {
    /// MCP servers was opened: rest on the list.
    pub(super) fn enter_mcp(&mut self, cx: &mut Context<Self>) {
        let global = self.backend.saver.global();
        let plugin_servers = self.declared_keys(cx);
        let gone = self.mcp_servers.server.as_ref().is_some_and(|id| {
            mcp_config::server_object(&global, id).is_none()
                && !plugin_servers.iter().any(|server| &server.server == id)
        });
        if gone {
            self.mcp_servers.server = None;
        }
        cx.notify();
    }

    /// Whether a turn is running: what must not change under it waits.
    fn turn_running(&self, cx: &gpui_kit::App) -> bool {
        self.backend
            .workspace
            .as_ref()
            .and_then(|workspace| {
                workspace
                    .read_with(cx, |session_view, _| session_view.conversation.running())
                    .ok()
            })
            .unwrap_or(false)
    }

    /// A text field of an integration was left holding `text`.
    pub(super) fn save_integrations_field(
        &mut self,
        field: &str,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if super::keys::is_key_field(field) {
            self.save_server_key(field, text, cx);
            return;
        }
        let saver = self.backend.saver.clone();
        let integ = self.backend.integrations.clone();
        if field.starts_with("set:") {
            let Some(integ) = integ else {
                return;
            };
            let change = saver.with_docs(|cfg, global, writer| {
                let nodes = build_rows(cfg, &integ.registry);
                capability_rows::set_setting(&nodes, field, Some(text), cfg, global, writer)
            });
            self.setting_changed(change, cx);
        } else if let (Some(mcp_field), Some(id)) =
            (mcp_field(field), self.mcp_servers.server.clone())
        {
            let outcome = saver.with_docs(|cfg, global, writer| {
                mcp_config::save_field(&id, mcp_field, text, cfg, global, writer)
            });
            match outcome {
                Ok(Some(saved)) => {
                    if let Some(renamed) = saved.renamed_to {
                        self.mcp_servers.server = Some(renamed);
                        self.resync_fields("i.mcp");
                    }
                    self.mcp_changed(saved.message, cx);
                }
                Ok(None) => {}
                Err(refusal) => self.say(Tone::Err, refusal.to_string(), cx),
            }
        }
    }

    /// An MCP change was handed to the writer: write the file, then have MCP
    /// read the servers again, saying `message` when it has.
    fn mcp_changed(&mut self, message: String, cx: &mut Context<Self>) {
        let Some(integ) = self.backend.integrations.clone() else {
            return;
        };
        // What was tested is not what is saved now.
        self.mcp_servers.test = ServerTestStanding::Idle;
        self.mcp_servers.raw_open = false;
        let saver = self.backend.saver.clone();
        let work = self.backend.bridge.run(async move {
            let config = {
                let saver = saver.clone();
                tokio::task::spawn_blocking(move || saver.flush().map(|()| saver.config()))
                    .await
                    .map_err(SaveError::from)
                    .and_then(|flushed| flushed.map_err(SaveError::from))?
            };
            integ
                .mcp
                .reload_global(config)
                .await
                .map_err(ServersSaveError::from)
        });
        cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |settings, cx| match outcome {
                Ok(Ok(_)) => settings.say(Tone::Muted, message, cx),
                Ok(Err(why)) => settings.say(Tone::Err, why.to_string(), cx),
                Err(failed) => settings.say(Tone::Err, failed.to_string(), cx),
            });
        })
        .detach();
        cx.notify();
    }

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
    fn setting_changed(&mut self, change: SettingChange, cx: &mut Context<Self>) {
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

    // -- MCP servers ----------------------------------------------------

    fn add_mcp(&mut self, transport: &'static str, cx: &mut Context<Self>) {
        if self.refuse_while_busy(cx) {
            return;
        }
        let saver = self.backend.saver.clone();
        let id = saver.with_docs(|cfg, global, writer| {
            mcp_config::add_server(cfg, global, writer, transport)
        });
        self.mcp_servers.server = Some(id.clone());
        self.mcp_servers.asking_delete = false;
        self.resync_fields("i.mcp");
        self.mcp_changed(mcp_config::added_notice(&id), cx);
    }

    /// Show the settings of capability `id` under its row.
    pub(super) fn expand_capability(&mut self, id: String) {
        self.capabilities.expanded = Some(id);
    }

    /// Open the form of a server of `transport` (any, for `None`): the one
    /// open if it is of that kind, else the first of that kind in the config.
    /// Nothing opens when the config has none.
    pub(super) fn open_server_of_kind(
        &mut self,
        transport: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        let global = self.backend.saver.global();
        let fits = |id: &str| {
            mcp_config::server_object(&global, id).is_some()
                && transport.is_none_or(|kind| mcp_config::server_transport(&global, id) == kind)
        };
        if self.mcp_servers.server.as_deref().is_some_and(fits) {
            return;
        }
        if let Some(first) = mcp_config::server_ids(&global)
            .into_iter()
            .find(|id| fits(id))
        {
            self.open_mcp(first, cx);
        }
    }

    pub(super) fn open_mcp(&mut self, id: String, cx: &mut Context<Self>) {
        self.mcp_servers.server = Some(id);
        self.mcp_servers.asking_delete = false;
        self.mcp_servers.test = ServerTestStanding::Idle;
        self.mcp_servers.raw_open = false;
        self.resync_fields("i.mcp");
        cx.notify();
    }

    /// Connect to the open server on its own and list its tools. What is
    /// loaded stays as it is; a server that passed while the list still says
    /// it failed has MCP read the servers again, so the list agrees.
    fn test_mcp(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.mcp_servers.server.clone() else {
            return;
        };
        if self.mcp_servers.test == ServerTestStanding::Testing {
            return;
        }
        let Some(integ) = self.backend.integrations.clone() else {
            return;
        };
        let config = self.backend.saver.config();
        let target = id.clone();
        let was_failing = self.mcp_state_of(&id).failed;
        let work = self
            .backend
            .bridge
            .run(async move { integ.mcp.test_server(&config, &target).await });
        self.mcp_servers.test = ServerTestStanding::Testing;
        cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |settings, cx| {
                // The window moved to another server, or the server was
                // changed, while it ran: the answer is of what is gone.
                if settings.mcp_servers.server.as_deref() != Some(id.as_str())
                    || settings.mcp_servers.test != ServerTestStanding::Testing
                {
                    return;
                }
                let standing = match outcome {
                    Ok(Ok(report)) => ServerTestStanding::Passed(mcp_config::test_passed(
                        report.tools,
                        report.implementation.as_deref(),
                    )),
                    Ok(Err(why)) => ServerTestStanding::Failed(why.to_string()),
                    Err(failed) => ServerTestStanding::Failed(failed.to_string()),
                };
                if was_failing && matches!(standing, ServerTestStanding::Passed(_)) {
                    let words = mcp_config::reloaded_notice(mcp_config::server_count(
                        &settings.backend.saver.global(),
                    ));
                    settings.mcp_changed(words, cx);
                }
                settings.mcp_servers.test = standing;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn delete_mcp(&mut self, cx: &mut Context<Self>) {
        self.mcp_servers.asking_delete = false;
        let Some(id) = self.mcp_servers.server.take() else {
            return;
        };
        if self.refuse_while_busy(cx) {
            return;
        }
        let saver = self.backend.saver.clone();
        let words = saver
            .with_docs(|cfg, global, writer| mcp_config::delete_server(&id, cfg, global, writer));
        self.mcp_changed(words, cx);
    }

    fn mcp_reload(&mut self, cx: &mut Context<Self>) {
        if self.turn_running(cx) {
            let words = agent::present::finish_turn_first("reloading MCP servers");
            self.say(Tone::Err, words, cx);
            return;
        }
        self.mcp_changed("MCP reload requested.".to_string(), cx);
    }

    fn mcp_disconnect(&mut self, cx: &mut Context<Self>) {
        if self.turn_running(cx) {
            let words = agent::present::finish_turn_first("disconnecting MCP servers");
            self.say(Tone::Err, words, cx);
            return;
        }
        let Some(integ) = self.backend.integrations.clone() else {
            return;
        };
        let work = self
            .backend
            .bridge
            .run(async move { integ.mcp.disconnect_all().await });
        cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |settings, cx| match outcome {
                Ok(Ok(())) => settings.say(Tone::Muted, mcp_config::DISCONNECTED, cx),
                Ok(Err(why)) => settings.say(
                    Tone::Err,
                    mcp_config::disconnect_failed(&why.to_string()),
                    cx,
                ),
                Err(failed) => settings.say(Tone::Err, failed.to_string(), cx),
            });
        })
        .detach();
    }

    /// How MCP says each server is doing.
    fn mcp_statuses(&self) -> Vec<McpServerStatus> {
        self.backend
            .integrations
            .as_ref()
            .map(|integ| integ.mcp.server_statuses())
            .unwrap_or_default()
    }

    /// Server `id`'s state as the list has it.
    fn mcp_state_of(&self, id: &str) -> ServerState {
        let statuses = self.mcp_statuses();
        mcp_config::server_state(
            id,
            statuses.iter().find(|status| status.id == id),
            &self.backend.saver.global(),
        )
    }

    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    pub(super) fn mcp_page(
        &mut self,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let global = self.backend.saver.global();
        let statuses = self.mcp_statuses();
        let open = self.mcp_servers.server.clone();
        // The servers plugins bundle that are owed a key are listed after the
        // configured ones, each a form of its keys.
        let declared = self.declared_keys(cx);
        let plugin_servers: Vec<(String, String)> = declared
            .iter()
            .filter_map(|server| Some((server.server.clone(), server.plugin.clone()?)))
            .collect();
        let mut list = Vec::new();
        let ids = mcp_config::server_ids(&global)
            .into_iter()
            .map(|id| (id, None))
            .chain(
                plugin_servers
                    .iter()
                    .map(|(id, plugin)| (id.clone(), Some(plugin.as_str()))),
            );
        for (at, (id, plugin)) in ids.enumerate() {
            let state = mcp_config::server_state(
                &id,
                statuses.iter().find(|status| status.id == id),
                &global,
            );
            // The row says the name the transcript and `/status` say; the
            // server it opens is still the id's.
            let name = mcp_config::server_name(
                &id,
                plugin,
                statuses.iter().find(|status| status.id == id),
                &global,
            );
            let here = open.as_deref() == Some(id.as_str());
            let target = id.clone();
            list.push(
                h_flex()
                    .id(("mcp-server", at))
                    .test_support()
                    .items_baseline()
                    .gap(px(10.))
                    .px(px(14.))
                    .py(px(6.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|row| row.bg(tokens.raised))
                    .bg(if here { tokens.raised } else { tokens.clear() })
                    .aria_label(name.clone())
                    .child(
                        div()
                            .w(px(12.))
                            .flex_none()
                            .text_color(tokens.accent)
                            .child(if here { "›" } else { "" }),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .strong()
                                            .text_color(if state.failed {
                                                tokens.err
                                            } else {
                                                tokens.text
                                            })
                                            .child(name.clone()),
                                    )
                                    // A server that failed is marked by its
                                    // name in `err` and the faulty glyph, not
                                    // by words; what it failed with is on its
                                    // form.
                                    .children(state.failed.then(|| {
                                        div()
                                            .id(("mcp-server-faulty", at))
                                            .test_support()
                                            .aria_label(format!("{name} failed"))
                                            .flex_none()
                                            .child(Glyph::Faulty.element(tokens))
                                    })),
                            )
                            .child(
                                div()
                                    .slot(TextRole::Meta, tokens)
                                    .text_color(tokens.hint)
                                    .child(if state.failed {
                                        state.describe()
                                    } else {
                                        format!("{} · {}", state.describe(), state.state)
                                    }),
                            ),
                    )
                    .on_click(cx.listener(move |settings, _, _, cx| {
                        settings.open_mcp(target.clone(), cx);
                    }))
                    .into_any_element(),
            );
        }
        let list_column = v_flex()
            .id("mcp-list")
            .test_support()
            .w(px(300.))
            .flex_none()
            .h_full()
            .px(px(8.))
            .py(px(10.))
            .gap(px(2.))
            .border_r_1()
            .border_color(tokens.line)
            .overflow_y_scroll()
            .children(list)
            .child(
                v_flex()
                    .mt(px(8.))
                    .px(px(6.))
                    .gap(px(6.))
                    .child(kit::button(
                        "mcp-add-stdio",
                        mcp_config::ADD_STDIO_LABEL,
                        ButtonPurpose::Plain,
                        tokens,
                        cx.listener(|settings, _, _, cx| settings.add_mcp(mcp_config::STDIO, cx)),
                    ))
                    .child(kit::button(
                        "mcp-add-http",
                        mcp_config::ADD_HTTP_LABEL,
                        ButtonPurpose::Plain,
                        tokens,
                        cx.listener(|settings, _, _, cx| settings.add_mcp(mcp_config::HTTP, cx)),
                    ))
                    .child(kit::button(
                        "mcp-reload",
                        mcp_config::RELOAD_LABEL,
                        ButtonPurpose::Plain,
                        tokens,
                        cx.listener(|settings, _, _, cx| settings.mcp_reload(cx)),
                    ))
                    .child(kit::button(
                        "mcp-disconnect",
                        mcp_config::DISCONNECT_LABEL,
                        ButtonPurpose::Plain,
                        tokens,
                        cx.listener(|settings, _, _, cx| settings.mcp_disconnect(cx)),
                    )),
            )
            .child(
                div()
                    .px(px(14.))
                    .pt(px(12.))
                    .slot(TextRole::Meta, tokens)
                    .text_color(tokens.hint)
                    .child(mcp_config::LIST_NOTE),
            );
        let keys = self.keys_of(&declared);
        let form = match open
            .as_deref()
            .and_then(|id| mcp_config::server_form(&global, id))
        {
            Some(form) => {
                let state = mcp_config::server_state(
                    &form.id,
                    statuses.iter().find(|status| status.id == form.id),
                    &global,
                );
                let mine: Vec<_> = keys
                    .iter()
                    .filter(|key| key.server == form.id)
                    .cloned()
                    .collect();
                self.mcp_form(form, state, &mine, tokens, window, cx)
            }
            None if open
                .as_ref()
                .is_some_and(|id| plugin_servers.iter().any(|(held, _)| held == id)) =>
            {
                let id = open.unwrap_or_default();
                let state = mcp_config::server_state(
                    &id,
                    statuses.iter().find(|status| status.id == id),
                    &global,
                );
                let mine: Vec<_> = keys
                    .iter()
                    .filter(|key| key.server == id)
                    .cloned()
                    .collect();
                let plugin = plugin_servers
                    .iter()
                    .find(|(held, _)| *held == id)
                    .map(|(_, plugin)| plugin.as_str());
                let name = mcp_config::server_name(
                    &id,
                    plugin,
                    statuses.iter().find(|status| status.id == id),
                    &global,
                );
                self.plugin_server_form(&name, state, &mine, tokens, window, cx)
            }
            None => v_flex()
                .p(px(28.))
                .gap(px(8.))
                .child(kit::note(
                    "mcp-empty",
                    if mcp_config::server_count(&global) == 0 {
                        "No servers yet. Add one to give lulu its tools."
                    } else {
                        "Choose a server to edit it."
                    },
                    Tone::Muted,
                    tokens,
                ))
                .child(kit::note(
                    "mcp-add-detail",
                    format!(
                        "{} · {}",
                        mcp_config::ADD_STDIO_DETAIL,
                        mcp_config::ADD_HTTP_DETAIL
                    ),
                    Tone::Hint,
                    tokens,
                ))
                .child(kit::note(
                    "mcp-disconnect-detail",
                    mcp_config::DISCONNECT_DETAIL,
                    Tone::Hint,
                    tokens,
                ))
                .into_any_element(),
        };
        h_flex()
            .id("mcp")
            .test_support()
            .items_start()
            .size_full()
            .child(list_column)
            .child(form)
            .into_any_element()
    }

    /// The status row of the open server: what it is doing and, beside it,
    /// the button that tests it. A server that failed shows `Error`, and
    /// pressing that shows what it failed with, as the server said it. A test
    /// that failed is the newer word, so it stands in for the list's.
    fn mcp_status(
        &self,
        state: &ServerState,
        mono: gpui_kit::SharedString,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let test = &self.mcp_servers.test;
        let raw = match test {
            ServerTestStanding::Failed(why) => Some(why.as_str()),
            _ => state.raw_error(),
        };
        let (word, colour) = match (raw, state.state) {
            (Some(_), _) => (mcp_config::ERROR_WORD, tokens.err),
            (None, "connected") => (state.status_word(), tokens.ok),
            (None, _) => (state.status_word(), tokens.hint),
        };
        let testing = *test == ServerTestStanding::Testing;
        let open = self.mcp_servers.raw_open && raw.is_some();
        let status: AnyElement = if raw.is_some() {
            kit::problem_pill(
                "mcp-status",
                word,
                Some(open),
                colour,
                tokens,
                cx.listener(|settings, _, _, cx| {
                    settings.mcp_servers.raw_open = !settings.mcp_servers.raw_open;
                    cx.notify();
                }),
            )
        } else {
            let light = div().flex_none().size(px(8.)).rounded_full().bg(colour);
            h_flex()
                .id("mcp-status")
                .test_support()
                .items_center()
                .gap(px(6.))
                .text_color(colour)
                .strong()
                .aria_label(word)
                .child(light)
                .child(word)
                .into_any_element()
        };
        let answer = match test {
            ServerTestStanding::Idle => None,
            ServerTestStanding::Testing => Some((Tone::Hint, mcp_config::TESTING.to_string())),
            ServerTestStanding::Passed(words) => Some((Tone::Ok, words.clone())),
            ServerTestStanding::Failed(_) => Some((Tone::Err, mcp_config::TEST_FAILED.to_string())),
        };
        v_flex()
            .id("mcp-status-row")
            .test_support()
            .gap(px(8.))
            .child(
                h_flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .slot(TextRole::Meta, tokens)
                            .text_color(tokens.muted)
                            .child(mcp_config::STATUS_LABEL),
                    )
                    .child(status)
                    .child(div().flex_1())
                    .child(kit::button(
                        "mcp-test",
                        if testing {
                            mcp_config::TESTING
                        } else {
                            mcp_config::TEST_LABEL
                        },
                        ButtonPurpose::Plain,
                        tokens,
                        cx.listener(|settings, _, _, cx| settings.test_mcp(cx)),
                    )),
            )
            .children(answer.map(|(tone, words)| kit::note("mcp-test-answer", words, tone, tokens)))
            .children(
                raw.filter(|_| open)
                    .map(|words| kit::problem_details("mcp-raw-error", words, mono, tokens)),
            )
            .into_any_element()
    }

    /// The form of the server called `name` (a name people read, not its id)
    /// that a plugin bundles: the plugin owns its command, so the form is its
    /// status and the keys it is owed. Where to change
    /// the rest is said under them.
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    fn plugin_server_form(
        &mut self,
        name: &str,
        state: ServerState,
        keys: &[agent::server_keys::KeyRow],
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let status = self.mcp_status(&state, crate::theme::mono(cx), tokens, cx);
        let key_fields = KeyBoxes::labelled(self, keys, window, cx).draw(self, keys, tokens, cx);
        v_flex()
            .id("mcp-form")
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(28.))
            .py(px(22.))
            .gap(px(14.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(kit::title(mcp_config::form_title(name), tokens))
            .child(status)
            .child(v_flex().gap(px(12.)).children(key_fields))
            .child(kit::note(
                "mcp-plugin-note",
                "This server comes with a plugin: its command is on the Plugins page.",
                Tone::Hint,
                tokens,
            ))
            .into_any_element()
    }

    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    fn mcp_form(
        &mut self,
        form: mcp_config::ServerForm,
        state: ServerState,
        keys: &[agent::server_keys::KeyRow],
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let asking = self.mcp_servers.asking_delete;
        let status = self.mcp_status(&state, crate::theme::mono(cx), tokens, cx);
        let mut fields: Vec<AnyElement> = Vec::new();
        let mut delete_words = String::new();
        for (at, field) in form.fields.iter().enumerate() {
            match &field.kind {
                ServerFormKind::Text {
                    field: typed,
                    secret,
                } => {
                    let input_id = format!("i.{}", mcp_key(*typed));
                    let state = self.field(
                        TextBox {
                            id: &input_id,
                            value: &field.value,
                            placeholder: &agent::present::Unset::NotSet.render(),
                            masked: *secret,
                        },
                        window,
                        cx,
                    );
                    let control = if *secret {
                        let reach = self.reach_of(&input_id);
                        kit::secret_box(&state, input_id, field.label.clone(), reach, tokens, cx)
                            .into_any_element()
                    } else {
                        kit::input_box_keyed(&state, input_id, field.label.clone(), tokens)
                            .into_any_element()
                    };
                    fields.push(kit::field(
                        mcp_key(*typed),
                        &field.label,
                        control,
                        (!field.detail.is_empty()).then(|| (field.detail.clone(), Tone::Hint)),
                        tokens,
                    ));
                }
                ServerFormKind::Transport { transport, chosen } => {
                    let (id, next) = (form.id.clone(), *transport);
                    fields.push(kit::choice(
                        ("mcp-transport", at),
                        &field.label,
                        &field.detail,
                        *chosen,
                        tokens,
                        cx.listener(move |settings, _, _, cx| {
                            if settings.refuse_while_busy(cx) {
                                return;
                            }
                            let saver = settings.backend.saver.clone();
                            let changed = saver.with_docs(|cfg, global, writer| {
                                mcp_config::set_transport(&id, next, cfg, global, writer)
                            });
                            if changed {
                                settings.resync_fields("i.mcp");
                                settings.mcp_changed(mcp_config::transport_notice(next), cx);
                            }
                        }),
                    ));
                }
                ServerFormKind::Trusted { on } => {
                    let id = form.id.clone();
                    fields.push(kit::rows(
                        vec![kit::row(
                            MCP_TRUSTED,
                            &field.label,
                            kit::switch(
                                ("mcp-trusted", at),
                                *on,
                                &field.label,
                                tokens,
                                SettingsSheet::on_switch(cx, move |settings, _, cx| {
                                    if settings.refuse_while_busy(cx) {
                                        return;
                                    }
                                    let saver = settings.backend.saver.clone();
                                    let words = saver.with_docs(|cfg, global, writer| {
                                        mcp_config::toggle_trusted(&id, cfg, global, writer)
                                    });
                                    settings.mcp_changed(words, cx);
                                }),
                            ),
                            Some(&field.detail),
                            tokens,
                        )],
                        tokens,
                    ));
                }
                ServerFormKind::Seconds {
                    field: typed,
                    default_words,
                    ..
                } => {
                    let state = self.field(
                        TextBox {
                            id: &format!("i.{}", mcp_key(*typed)),
                            value: &field.value,
                            placeholder: &agent::present::Unset::Default(Some(default_words))
                                .render(),
                            masked: false,
                        },
                        window,
                        cx,
                    );
                    fields.push(kit::field(
                        mcp_key(*typed),
                        &format!("{} ({})", field.label, mcp_config::SECONDS_UNIT),
                        kit::input_box_keyed(
                            &state,
                            format!("i.{}", mcp_key(*typed)),
                            field.label.clone(),
                            tokens,
                        ),
                        Some((field.detail.clone(), Tone::Hint)),
                        tokens,
                    ));
                }
                ServerFormKind::Delete { asking: words } => delete_words.clone_from(words),
            }
        }
        let key_fields = KeyBoxes::labelled(self, keys, window, cx).draw(self, keys, tokens, cx);
        let bar = if asking {
            h_flex()
                .gap(px(10.))
                .items_center()
                .child(
                    div()
                        .text_color(tokens.err)
                        .child(format!("{delete_words}?")),
                )
                .child(div().flex_1())
                .child(kit::button(
                    "mcp-delete-confirm",
                    "Delete",
                    ButtonPurpose::Danger,
                    tokens,
                    cx.listener(|settings, _, _, cx| settings.delete_mcp(cx)),
                ))
                .child(kit::button(
                    "mcp-delete-keep",
                    "Keep",
                    ButtonPurpose::Plain,
                    tokens,
                    cx.listener(|settings, _, _, cx| {
                        settings.mcp_servers.asking_delete = false;
                        cx.notify();
                    }),
                ))
        } else {
            h_flex().child(div().flex_1()).child(kit::button(
                "mcp-delete",
                "Delete server…",
                ButtonPurpose::Danger,
                tokens,
                cx.listener(|settings, _, _, cx| {
                    settings.mcp_servers.asking_delete = true;
                    cx.notify();
                }),
            ))
        };
        v_flex()
            .id("mcp-form")
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(28.))
            .py(px(22.))
            .gap(px(14.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(kit::title(mcp_config::form_title(&form.id), tokens))
            .child(status)
            .child(v_flex().gap(px(12.)).children(fields))
            .children((!key_fields.is_empty()).then(|| v_flex().gap(px(12.)).children(key_fields)))
            .child(bar)
            .into_any_element()
    }
}
