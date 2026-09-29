//! The MCP sheet (§10 `/mcp`): the Model Context Protocol servers in the
//! global config, and a sub-screen editing one of them.
//!
//! The list shows each server as a link (its transport and trust, and how
//! it is doing), then the actions: add a stdio or an HTTP server, reload
//! the config, disconnect every server. A server's sub-screen is a form:
//! its name, its transport (a choice), the fields of that transport, its
//! trust, its timeouts, and a delete that asks first. Every change is saved
//! at once and reloads MCP.

use std::sync::Arc;

use agent::Config;
use serde_json::{json, Value};

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use crate::config_writer::ConfigWriter;
use crate::format::{Unset, FACT_SEPARATOR};

mod config_edit;

use config_edit::{
    apply_mcp_config_change, array_to_text, default_server, enable_mcp, map_to_text,
    materialize_transport_defaults, parse_map_preserving_redacted, parse_timeout,
    sanitize_server_id, server_bool, server_bool_from_object, server_ids, server_map_value,
    server_object, server_str_value, server_transport, server_u64_from_object, unique_server_id,
    with_server_mut, with_servers_mut,
};

#[cfg(test)]
use config_edit::parse_map;
#[cfg(test)]
use serde_json::Map;

const MCP_CAPABILITY: &str = "mcp";
const CONFIG_SERVERS: &str = "servers";
/// How a secret in an environment or headers map shows (§8): its value is
/// never drawn, and saving the mask back keeps it.
const REDACTED_VALUE: &str = crate::format::SECRET_MASK;

/// The list's row ids: a server's starts with [`SERVER`], then the actions.
const SERVER: &str = "server:";
const ADD_STDIO: &str = "add-stdio";
const ADD_HTTP: &str = "add-http";
const RELOAD: &str = "reload";
const DISCONNECT: &str = "disconnect";

/// A server form's row ids.
const NAME: &str = "name";
const STDIO: &str = "stdio";
const HTTP: &str = "http";
/// The command (stdio) or the URL (HTTP).
const PRIMARY: &str = "primary";
/// The arguments (stdio) or the bearer token's variable (HTTP).
const SECONDARY: &str = "secondary";
/// The environment (stdio) or the headers (HTTP).
const MAP: &str = "map";
/// Where the environment (stdio) or the headers (HTTP) come from.
const MAP_FROM: &str = "map-from";
const TRUSTED: &str = "trusted";
const STARTUP: &str = "startup";
const TOOL_TIMEOUT: &str = "tool-timeout";
const DELETE: &str = "delete";

/// The timeouts' defaults, in seconds.
const STARTUP_DEFAULT: u64 = 10;
const TOOL_DEFAULT: u64 = 30;

#[derive(Debug)]
pub(crate) struct McpSheet {
    mcp: Arc<capability_mcp::McpCapability>,
    /// The server list.
    list: Sheet,
    /// The server being edited, and its form over the list.
    form: Option<(String, Sheet)>,
}

impl McpSheet {
    /// `global_cfg` is where the servers live: MCP is configured globally.
    pub(crate) fn new(mcp: Arc<capability_mcp::McpCapability>, global_cfg: &Config) -> Self {
        let list = Sheet::new("MCP servers", Scope::Saved, list_rows(&mcp, global_cfg)).with_note(
            "Each change is saved and reloads MCP; untrusted tools ask before they run.",
        );
        Self {
            mcp,
            list,
            form: None,
        }
    }

    /// Open the form of server `id`.
    fn open(&mut self, id: &str, global_cfg: &Config) {
        let form = Sheet::new(
            &format!("MCP server {id}"),
            Scope::Saved,
            form_rows(id, global_cfg),
        )
        .going_back();
        self.form = Some((id.to_string(), form));
    }

    /// Close the open server form; whether one was open. Nested under the
    /// integrations page, `esc` on the server list goes back to that page.
    pub(crate) fn back(&mut self) -> bool {
        self.form.take().is_some()
    }

    fn rebuild(&mut self, global_cfg: &Config) {
        self.list.set_rows(list_rows(&self.mcp, global_cfg));
        if let Some((id, form)) = &mut self.form {
            form.set_rows(form_rows(id, global_cfg));
        }
    }

    /// Enter on a list row: open a server, add one, or run an action.
    fn run(
        &mut self,
        row: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        match row {
            ADD_STDIO => self.add_server(cfg, global_cfg, writer, "stdio"),
            ADD_HTTP => self.add_server(cfg, global_cfg, writer, "http"),
            RELOAD => PanelAction::McpReload,
            DISCONNECT => PanelAction::McpDisconnect,
            DELETE => self.delete_server(cfg, global_cfg, writer),
            _ => PanelAction::None,
        }
    }

    fn add_server(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
        transport: &'static str,
    ) -> PanelAction {
        let id = unique_server_id(global_cfg, transport);
        apply_mcp_config_change(cfg, global_cfg, writer, |config| {
            enable_mcp(config);
            with_servers_mut(config, |servers| {
                servers.insert(id.clone(), default_server(transport));
            });
        });
        self.list.set_rows(list_rows(&self.mcp, global_cfg));
        self.list.set_focus(&format!("{SERVER}{id}"));
        self.open(&id, global_cfg);
        if let Some((_, form)) = &mut self.form {
            form.set_focus(PRIMARY);
        }
        PanelAction::McpReloadWithMessage(format!("Added MCP server `{id}`."))
    }

    fn delete_server(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let Some((id, _)) = self.form.take() else {
            return PanelAction::None;
        };
        apply_mcp_config_change(cfg, global_cfg, writer, |config| {
            with_servers_mut(config, |servers| {
                servers.remove(&id);
            });
        });
        self.rebuild(global_cfg);
        PanelAction::McpReloadWithMessage(format!("Deleted MCP server `{id}`."))
    }

    /// Enter on a transport: switch the server to it.
    fn set_transport(
        &mut self,
        id: &str,
        next: &'static str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        if server_transport(global_cfg, id) == next {
            return PanelAction::None;
        }
        apply_mcp_config_change(cfg, global_cfg, writer, |config| {
            with_server_mut(config, id, |server| {
                server.insert("transport".to_string(), Value::String(next.to_string()));
                materialize_transport_defaults(server, next);
            });
        });
        PanelAction::McpReloadWithMessage(format!("MCP transport set to `{next}`."))
    }

    fn toggle_trusted(
        id: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let next = !server_bool(global_cfg, id, TRUSTED, false);
        apply_mcp_config_change(cfg, global_cfg, writer, |config| {
            with_server_mut(config, id, |server| {
                server.insert(TRUSTED.to_string(), Value::Bool(next));
            });
        });
        PanelAction::McpReloadWithMessage("Saved MCP `trusted`.".to_string())
    }

    /// Enter in the field editor: the field's new text, saved.
    fn save(
        &mut self,
        id: &str,
        row: &str,
        text: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let raw = text.trim().to_string();
        let http = server_transport(global_cfg, id) == "http";
        let (field, value) = match row {
            NAME => return self.rename(id, &raw, cfg, global_cfg, writer),
            PRIMARY => (if http { "url" } else { "command" }, Value::String(raw)),
            SECONDARY if http => (
                "bearer_token_env",
                if raw.is_empty() {
                    Value::Null
                } else {
                    Value::String(raw)
                },
            ),
            SECONDARY => (
                "args",
                Value::Array(
                    raw.split_whitespace()
                        .map(|arg| Value::String(arg.to_string()))
                        .collect(),
                ),
            ),
            MAP | MAP_FROM => {
                let field = match (row == MAP, http) {
                    (true, true) => "headers",
                    (true, false) => "env",
                    (false, true) => "headers_from",
                    (false, false) => "env_from",
                };
                let parsed =
                    parse_map_preserving_redacted(&raw, server_map_value(global_cfg, id, field));
                (field, Value::Object(parsed))
            }
            STARTUP => (
                "startup_timeout_secs",
                json!(parse_timeout(&raw, STARTUP_DEFAULT)),
            ),
            TOOL_TIMEOUT => (
                "tool_timeout_secs",
                json!(parse_timeout(&raw, TOOL_DEFAULT)),
            ),
            _ => return PanelAction::None,
        };
        apply_mcp_config_change(cfg, global_cfg, writer, |config| {
            with_server_mut(config, id, |server| {
                if value.is_null() {
                    server.remove(field);
                } else {
                    server.insert(field.to_string(), value.clone());
                }
            });
        });
        PanelAction::McpReloadWithMessage(format!("Saved MCP `{field}`."))
    }

    fn rename(
        &mut self,
        id: &str,
        raw: &str,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let new_id = sanitize_server_id(raw);
        if new_id.is_empty() {
            return PanelAction::Message("Server id cannot be empty.".to_string());
        }
        if new_id == id {
            return PanelAction::None;
        }
        if server_object(global_cfg, &new_id).is_some() {
            return PanelAction::Message(format!("Server `{new_id}` already exists."));
        }
        apply_mcp_config_change(cfg, global_cfg, writer, |config| {
            with_servers_mut(config, |servers| {
                if let Some(server) = servers.remove(id) {
                    servers.insert(new_id.clone(), server);
                }
            });
        });
        // The form follows the server under its new name, on the next row.
        let focus = self
            .form
            .as_ref()
            .and_then(|(_, form)| form.focused())
            .map(|row| row.id.clone());
        self.list.set_rows(list_rows(&self.mcp, global_cfg));
        self.list.set_focus(&format!("{SERVER}{new_id}"));
        self.open(&new_id, global_cfg);
        if let (Some((_, form)), Some(focus)) = (&mut self.form, focus) {
            form.set_focus(&focus);
        }
        PanelAction::McpReloadWithMessage(format!("Renamed MCP server to `{new_id}`."))
    }
}

/// How many servers the global config holds.
pub(crate) fn server_count(global_cfg: &Config) -> usize {
    server_ids(global_cfg).len()
}

/// Each server, a link to its form, then the actions.
fn list_rows(mcp: &capability_mcp::McpCapability, global_cfg: &Config) -> Vec<Row> {
    let statuses = mcp.server_statuses();
    let mut rows: Vec<Row> = server_ids(global_cfg)
        .into_iter()
        .map(|id| {
            let status = statuses.iter().find(|server| server.id == id);
            server_row(&id, status, global_cfg)
        })
        .collect();
    rows.extend([
        Row::action(ADD_STDIO, "Add stdio server", false)
            .detail("A server Lulu starts as a local program"),
        Row::action(ADD_HTTP, "Add HTTP server", false).detail("A server Lulu reaches at a URL"),
        Row::action(RELOAD, "Reload MCP config", false),
        Row::action(DISCONNECT, "Disconnect all MCP", false)
            .detail("Closes every session; the next MCP tool use reconnects."),
    ]);
    rows
}

/// Server `id`'s link: its transport and trust, and how it is doing as
/// `status` has it (`None`: not loaded yet). A server that failed says
/// `error` in `err`, the error on its detail line.
fn server_row(
    id: &str,
    status: Option<&capability_mcp::McpServerStatus>,
    global_cfg: &Config,
) -> Row {
    let transport = status.map_or_else(|| server_transport(global_cfg, id), |s| s.transport);
    let trusted = status.map_or_else(
        || server_bool(global_cfg, id, TRUSTED, false),
        |server| server.trusted,
    );
    let trust = if trusted { "trusted" } else { "untrusted" };
    let (state, detail, failed) = match status {
        None => (
            "not loaded",
            "Not loaded yet: reload MCP to start it.".to_string(),
            false,
        ),
        Some(server) if server.status.starts_with("error:") => {
            ("error", server.status.clone(), true)
        }
        Some(server) if server.connected => (
            "connected",
            server
                .implementation
                .clone()
                .unwrap_or_else(|| server.status.clone()),
            false,
        ),
        Some(server) => ("not connected", server.status.clone(), false),
    };
    let row = Row::link(&format!("{SERVER}{id}"), id, state)
        .describe(&format!("{transport}{FACT_SEPARATOR}{trust}"))
        .detail(&detail);
    if failed {
        row.failing()
    } else {
        row
    }
}

/// Server `id`'s form: every field of its transport.
fn form_rows(id: &str, global_cfg: &Config) -> Vec<Row> {
    let Some(server) = server_object(global_cfg, id) else {
        return Vec::new();
    };
    let http = server_str_value(server, "transport", "stdio") == "http";
    let text = |value: String| Some(value).filter(|value| !value.is_empty());
    let value = |id: &str, label: &str, stored: String| {
        Row::value(id, label, text(stored).as_deref(), Unset::NotSet)
    };
    let (primary, secondary, map, map_from) = if http {
        (
            value(
                PRIMARY,
                "URL",
                server_str_value(server, "url", "").to_string(),
            ),
            value(
                SECONDARY,
                "Bearer token env",
                server_str_value(server, "bearer_token_env", "").to_string(),
            )
            .detail("The environment variable that holds the bearer token."),
            value(MAP, "Headers", map_to_text(server.get("headers"))).detail(&format!(
                "NAME=value, comma-separated; a secret shows as {REDACTED_VALUE}, kept as saved."
            )),
            value(
                MAP_FROM,
                "Headers from",
                map_to_text(server.get("headers_from")),
            )
            .detail("NAME=VARIABLE, comma-separated: headers read from the environment."),
        )
    } else {
        (
            value(
                PRIMARY,
                "Command",
                server_str_value(server, "command", "").to_string(),
            ),
            value(SECONDARY, "Args", array_to_text(server.get("args")))
                .detail("Arguments, separated by spaces."),
            value(MAP, "Env", map_to_text(server.get("env"))).detail(&format!(
                "NAME=value, comma-separated; a secret shows as {REDACTED_VALUE}, kept as saved."
            )),
            value(MAP_FROM, "Env from", map_to_text(server.get("env_from")))
                .detail("NAME=VARIABLE, comma-separated: variables passed on from yours."),
        )
    };
    let seconds = |id: &str, label: &str, key: &str, default: u64| {
        let stored = server
            .get(key)
            .map(|_| server_u64_from_object(server, key, default).to_string());
        Row::value(
            id,
            label,
            stored.as_deref(),
            Unset::Default(Some(&format!("{default} seconds"))),
        )
        .unit("seconds")
    };
    vec![
        Row::value(NAME, "Name", Some(id), Unset::NotSet),
        Row::choice(STDIO, "stdio", !http).describe("A local program"),
        Row::choice(HTTP, "HTTP", http).describe("A URL"),
        primary,
        secondary,
        map,
        map_from,
        Row::toggle(TRUSTED, "Trusted", server_bool_from_object(server, TRUSTED, false))
            .detail("A trusted server's tools run without asking."),
        seconds(STARTUP, "Startup timeout", "startup_timeout_secs", STARTUP_DEFAULT)
            .detail(&format!(
                "Seconds to wait for the server to start. Leave it empty to use the default, {STARTUP_DEFAULT}."
            )),
        seconds(TOOL_TIMEOUT, "Tool timeout", "tool_timeout_secs", TOOL_DEFAULT).detail(&format!(
            "Seconds to wait for one tool call. Leave it empty to use the default, {TOOL_DEFAULT}."
        )),
        Row::action(DELETE, "Delete this server", true).asking(&format!("Delete MCP server {id}")),
    ]
}

impl SheetOwner for McpSheet {
    fn sheet(&self) -> &Sheet {
        self.form.as_ref().map_or(&self.list, |(_, form)| form)
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        match &mut self.form {
            Some((_, form)) => form,
            None => &mut self.list,
        }
    }

    fn refresh(&mut self, _cfg: &Config, global_cfg: &Config) {
        self.rebuild(global_cfg);
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let editing = self.form.as_ref().map(|(id, _)| id.clone());
        let action = match (event, editing) {
            (SheetEvent::Close, _) => return PanelAction::Close,
            (SheetEvent::Back, _) => {
                self.form = None;
                PanelAction::None
            }
            (SheetEvent::Open(row), None) => {
                if let Some(id) = row.strip_prefix(SERVER) {
                    self.open(id, global_cfg);
                }
                PanelAction::None
            }
            (SheetEvent::Run(row), _) => self.run(&row, cfg, global_cfg, writer),
            (SheetEvent::Choose(row), Some(id)) => {
                let next = if row == HTTP { "http" } else { "stdio" };
                self.set_transport(&id, next, cfg, global_cfg, writer)
            }
            (SheetEvent::Toggle(row), Some(id)) if row == TRUSTED => {
                Self::toggle_trusted(&id, cfg, global_cfg, writer)
            }
            (SheetEvent::Save { row, value }, Some(id)) => {
                self.save(&id, &row, &value, cfg, global_cfg, writer)
            }
            _ => PanelAction::None,
        };
        self.rebuild(global_cfg);
        action
    }
}

#[cfg(test)]
mod tests;
