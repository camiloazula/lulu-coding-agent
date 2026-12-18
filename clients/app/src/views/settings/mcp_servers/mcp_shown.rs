//! What one frame of Settings › MCP servers shows: the servers listed, the
//! servers plugins bundle that are owed a key, and the open server's form;
//! and the page drawn from them.

use agent::capabilities_core::McpServerStatus;
use agent::mcp_config;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::server_form::ServerFormShown;
use crate::icons::Glyph;
use crate::theme::{TextRole, Tokens, Type as _};
use crate::views::settings::kit::{self, ButtonPurpose, Tone};
use crate::views::settings::SettingsSheet;

/// What one frame of the MCP servers page shows.
pub(in crate::views::settings) struct McpShown {
    /// The user's own config, where the servers are.
    global: agent::Config,
    statuses: Vec<McpServerStatus>,
    /// The server whose form is open.
    open: Option<String>,
    /// The servers plugins bundle that are owed a key, each with its plugin.
    plugin_servers: Vec<(String, String)>,
    /// The open server's form, when one is open.
    form: Option<ServerFormShown>,
}

impl McpShown {
    /// What the page shows now: the servers, the keys plugins' servers are
    /// owed (the plugins are found again if they went stale), and the open
    /// server's form with its boxes.
    pub(in crate::views::settings) fn of(
        settings: &mut SettingsSheet,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        let global = settings.backend.saver.global();
        let statuses = settings.mcp_statuses();
        let open = settings.mcp_servers.server.clone();
        // The servers plugins bundle that are owed a key are listed after the
        // configured ones, each a form of its keys.
        let declared = settings.declared_keys(cx);
        let plugin_servers: Vec<(String, String)> = declared
            .iter()
            .filter_map(|server| Some((server.server.clone(), server.plugin.clone()?)))
            .collect();
        let keys = settings.keys_of(&declared);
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
                Some(ServerFormShown::of(settings, form, state, mine, window, cx))
            }
            None if open
                .as_ref()
                .is_some_and(|id| plugin_servers.iter().any(|(held, _)| held == id)) =>
            {
                let id = open.clone().unwrap_or_default();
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
                Some(ServerFormShown::of_plugin_server(
                    settings, name, state, mine, window, cx,
                ))
            }
            None => None,
        };
        Self {
            global,
            statuses,
            open,
            plugin_servers,
            form,
        }
    }

    pub(in crate::views::settings) fn draw(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let list_column = self.list_column(tokens, cx);
        let form = match &self.form {
            Some(shown) => shown.draw(settings, tokens, cx),
            None => self.no_server(tokens),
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

    /// The list: the servers of the config, then the servers plugins
    /// bundle that are owed a key; under them the buttons that add a server,
    /// reload them all or disconnect them, and what the list is.
    fn list_column(&self, tokens: &Tokens, cx: &mut Context<SettingsSheet>) -> AnyElement {
        let mut list = Vec::new();
        let ids = mcp_config::server_ids(&self.global)
            .into_iter()
            .map(|id| (id, None))
            .chain(
                self.plugin_servers
                    .iter()
                    .map(|(id, plugin)| (id.clone(), Some(plugin.as_str()))),
            );
        for (at, (id, plugin)) in ids.enumerate() {
            list.push(self.server_row(at, &id, plugin, tokens, cx));
        }
        v_flex()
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
            )
            .into_any_element()
    }

    /// A server's row in the list: its name (in `err`, with the faulty
    /// glyph, when it failed), what it is and how it is doing; a press opens
    /// its form. The row says the name the transcript and `/status` say; the
    /// server it opens is still the id's.
    fn server_row(
        &self,
        at: usize,
        id: &str,
        plugin: Option<&str>,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let global = &self.global;
        let statuses = &self.statuses;
        let open = &self.open;
        let state =
            mcp_config::server_state(id, statuses.iter().find(|status| status.id == id), global);
        let name = mcp_config::server_name(
            id,
            plugin,
            statuses.iter().find(|status| status.id == id),
            global,
        );
        let here = open.as_deref() == Some(id);
        let target = id.to_string();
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
            .into_any_element()
    }

    /// Beside the list when no server is open: what to do, and what the
    /// buttons under the list do.
    fn no_server(&self, tokens: &Tokens) -> AnyElement {
        v_flex()
            .p(px(28.))
            .gap(px(8.))
            .child(kit::note(
                "mcp-empty",
                if mcp_config::server_count(&self.global) == 0 {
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
            .into_any_element()
    }
}
