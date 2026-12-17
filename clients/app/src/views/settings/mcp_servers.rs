//! Settings › MCP servers (`app.md` §10, `tui.md` §9.12, §10): the servers
//! behind what the agent can do. The MCP form's fields and words are
//! `agent::mcp_config`'s.

mod mcp_shown;
mod server_form;

use agent::capabilities_core::McpServerStatus;
use agent::capability_rows::{self, build_rows};
use agent::mcp_config::{self, ServerField, ServerState, ServerTestStanding};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

pub(super) use self::mcp_shown::McpShown;
use super::kit::{self, ButtonPurpose, Tone};
use super::SettingsSheet;
use crate::settings::SaveError;
use crate::theme::{TextRole, Tokens, Type as _};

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

    /// The transport `next` was chosen in server `id`'s form.
    fn set_server_transport(&mut self, id: &str, next: &'static str, cx: &mut Context<Self>) {
        if self.refuse_while_busy(cx) {
            return;
        }
        let saver = self.backend.saver.clone();
        let changed = saver.with_docs(|cfg, global, writer| {
            mcp_config::set_transport(id, next, cfg, global, writer)
        });
        if changed {
            self.resync_fields("i.mcp");
            self.mcp_changed(mcp_config::transport_notice(next), cx);
        }
    }

    /// The trust switch was flipped in server `id`'s form.
    fn flip_server_trust(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.refuse_while_busy(cx) {
            return;
        }
        let saver = self.backend.saver.clone();
        let words = saver
            .with_docs(|cfg, global, writer| mcp_config::toggle_trusted(id, cfg, global, writer));
        self.mcp_changed(words, cx);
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
}
