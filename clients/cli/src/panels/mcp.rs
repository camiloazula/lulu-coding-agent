//! `McpPanel`: configure and operate Model Context Protocol servers.

use std::sync::Arc;

use crate::config_writer::ConfigWriter;
use agent::Config;
use crossterm::event::{KeyCode, KeyEvent};
use serde_json::{json, Value};

use super::{
    bool_display, edit_field_line, handle_arrow_navigation, pad, render_table_list, split_panel,
    text_value, PanelAction, BACK, CLOSE, MOVE, USE_ROW,
};
use crate::keymap::{Action, Binding, Key, Keymap};

mod config_edit;
mod render;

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
const LABEL_W: usize = 16;
const REDACTED_VALUE: &str = "(set)";

const LIST_ADD_STDIO: usize = 0;
const LIST_ADD_HTTP: usize = 1;
const LIST_RELOAD: usize = 2;
const LIST_DISCONNECT: usize = 3;
const LIST_ACTION_COUNT: usize = 4;

const EDIT_BACK: usize = 0;
const EDIT_ID: usize = 1;
const EDIT_TRANSPORT: usize = 2;
const EDIT_PRIMARY: usize = 3;
const EDIT_SECONDARY: usize = 4;
const EDIT_MAP: usize = 5;
const EDIT_MAP_FROM: usize = 6;
const EDIT_TRUSTED: usize = 7;
const EDIT_STARTUP: usize = 8;
const EDIT_TOOL_TIMEOUT: usize = 9;
const EDIT_DELETE: usize = 10;
const EDIT_ROW_COUNT: usize = 11;

#[derive(Debug, Clone)]
enum Mode {
    List,
    Edit { server_id: String },
}

#[derive(Debug)]
pub(crate) struct McpPanel {
    idx: usize,
    mode: Mode,
    edit_buffer: Option<String>,
    mcp: Arc<capability_mcp::McpCapability>,
}

impl McpPanel {
    pub(crate) fn new(mcp: Arc<capability_mcp::McpCapability>) -> Self {
        Self {
            idx: 0,
            mode: Mode::List,
            edit_buffer: None,
            mcp,
        }
    }

    pub(crate) fn is_editing(&self) -> bool {
        // True while a field edit is active OR while drilled into a server's
        // editor — the same trick ModelPanel uses (`drill.is_some()`): it
        // routes esc/← to this panel (back to the list) instead of letting
        // the universal close shim in `panels/mod.rs` shut the whole panel.
        self.edit_buffer.is_some() || matches!(self.mode, Mode::Edit { .. })
    }

    /// The server list; a server's editor (a sub-screen: `esc` or `←` goes
    /// back to the list); or a field of it being edited.
    pub(crate) fn keymap(&self) -> Keymap {
        if !self.is_editing() {
            return Keymap::sheet(vec![
                MOVE,
                Binding::new(USE_ROW, Action::EditOrRun),
                Binding::new(&[Key::RIGHT], Action::Edit),
                Binding::new(const { &[Key::char('a')] }, Action::AddStdio),
                Binding::new(const { &[Key::char('h')] }, Action::AddHttp),
                Binding::new(const { &[Key::char('r')] }, Action::Reload),
                Binding::new(const { &[Key::char('d')] }, Action::Disconnect),
                CLOSE,
            ]);
        }
        if self.edit_buffer.is_some() {
            return Keymap::field();
        }
        Keymap::sheet(vec![
            MOVE,
            Binding::new(USE_ROW, Action::EditOrToggle),
            Binding::new(&[Key::DELETE], Action::Delete),
            BACK,
        ])
    }

    pub(crate) fn paste(&mut self, s: &str) {
        if let Some(buf) = self.edit_buffer.as_mut() {
            super::paste_into_buffer(buf, s);
        }
    }

    pub(crate) fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        match self.mode.clone() {
            Mode::List => self.handle_list_key(key, cfg, global_cfg, writer),
            Mode::Edit { server_id } => {
                self.handle_editor_key(key, cfg, global_cfg, writer, server_id)
            }
        }
    }

    fn handle_list_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let ids = server_ids(global_cfg);
        let count = ids.len() + LIST_ACTION_COUNT;
        if handle_arrow_navigation(key, &mut self.idx, count) {
            return PanelAction::None;
        }
        match key.code {
            KeyCode::Char('a') => self.add_server(cfg, global_cfg, writer, "stdio"),
            KeyCode::Char('h') => self.add_server(cfg, global_cfg, writer, "http"),
            KeyCode::Char('r') => PanelAction::McpReload,
            KeyCode::Char('d') => PanelAction::McpDisconnect,
            KeyCode::Enter | KeyCode::Char(' ') => {
                if let Some(id) = ids.get(self.idx) {
                    self.mode = Mode::Edit {
                        server_id: id.clone(),
                    };
                    self.idx = 0;
                    return PanelAction::None;
                }
                match self.idx - ids.len() {
                    LIST_ADD_STDIO => self.add_server(cfg, global_cfg, writer, "stdio"),
                    LIST_ADD_HTTP => self.add_server(cfg, global_cfg, writer, "http"),
                    LIST_RELOAD => PanelAction::McpReload,
                    LIST_DISCONNECT => PanelAction::McpDisconnect,
                    _ => PanelAction::None,
                }
            }
            // → drills into a server's editor (the /model idiom: → = edit a
            // deeper level, ← backs out). Action rows have no deeper level, so
            // → is inert on them — enter runs those.
            KeyCode::Right => {
                if let Some(id) = ids.get(self.idx) {
                    self.mode = Mode::Edit {
                        server_id: id.clone(),
                    };
                    self.idx = 0;
                }
                PanelAction::None
            }
            _ => PanelAction::None,
        }
    }

    fn handle_editor_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
        server_id: String,
    ) -> PanelAction {
        if let Some(buf) = self.edit_buffer.as_mut() {
            match key.code {
                KeyCode::Enter => {
                    let raw = std::mem::take(buf).trim().to_string();
                    self.edit_buffer = None;
                    return self.save_editor_field(cfg, global_cfg, writer, &server_id, raw);
                }
                KeyCode::Esc => self.edit_buffer = None,
                _ => {
                    super::handle_text_edit_input(key, buf);
                }
            }
            return PanelAction::None;
        }

        // Esc or ← → back to the server list (← pairs with the → that drilled
        // in; this branch runs only when no field edit is active, so a cursor
        // habit can't abandon an in-progress edit).
        if key.code == KeyCode::Esc || key.code == KeyCode::Left {
            self.mode = Mode::List;
            self.idx = 0;
            return PanelAction::None;
        }
        if handle_arrow_navigation(key, &mut self.idx, EDIT_ROW_COUNT) {
            return PanelAction::None;
        }
        // Delete only ever deletes the server, and only from the Delete row —
        // it must not fall through to the Enter/space handlers below (which
        // would toggle Transport/Trusted when Del is pressed on those rows).
        if key.code == KeyCode::Delete {
            return if self.idx == EDIT_DELETE {
                self.delete_server(cfg, global_cfg, writer, &server_id)
            } else {
                PanelAction::None
            };
        }
        if key.code != KeyCode::Enter && key.code != KeyCode::Char(' ') {
            return PanelAction::None;
        }
        match self.idx {
            EDIT_BACK => {
                self.mode = Mode::List;
                self.idx = 0;
                PanelAction::None
            }
            EDIT_TRANSPORT => self.toggle_transport(cfg, global_cfg, writer, &server_id),
            EDIT_TRUSTED => self.toggle_bool(cfg, global_cfg, writer, &server_id, "trusted"),
            EDIT_DELETE => self.delete_server(cfg, global_cfg, writer, &server_id),
            _ => {
                self.edit_buffer = Some(self.initial_editor_value(global_cfg, &server_id));
                PanelAction::None
            }
        }
    }

    fn initial_editor_value(&self, cfg: &Config, server_id: &str) -> String {
        if self.idx == EDIT_ID {
            return server_id.to_string();
        }
        let Some(server) = server_object(cfg, server_id) else {
            return String::new();
        };
        let is_http = server_str_value(server, "transport", "stdio") == "http";
        match self.idx {
            EDIT_PRIMARY if is_http => server_str_value(server, "url", "").to_string(),
            EDIT_PRIMARY => server_str_value(server, "command", "").to_string(),
            EDIT_SECONDARY if is_http => {
                server_str_value(server, "bearer_token_env", "").to_string()
            }
            EDIT_SECONDARY => array_to_text(server.get("args")),
            EDIT_MAP if is_http => map_to_text(server.get("headers")),
            EDIT_MAP => map_to_text(server.get("env")),
            EDIT_MAP_FROM if is_http => map_to_text(server.get("headers_from")),
            EDIT_MAP_FROM => map_to_text(server.get("env_from")),
            EDIT_STARTUP => server_u64_from_object(server, "startup_timeout_secs", 10).to_string(),
            EDIT_TOOL_TIMEOUT => {
                server_u64_from_object(server, "tool_timeout_secs", 30).to_string()
            }
            _ => String::new(),
        }
    }

    fn save_editor_field(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
        server_id: &str,
        raw: String,
    ) -> PanelAction {
        match self.idx {
            EDIT_ID => {
                let new_id = sanitize_server_id(&raw);
                if new_id.is_empty() {
                    return PanelAction::Message("Server id cannot be empty.".to_string());
                }
                if new_id != server_id && server_object(global_cfg, &new_id).is_some() {
                    return PanelAction::Message(format!("Server `{new_id}` already exists."));
                }
                apply_mcp_config_change(cfg, global_cfg, writer, |config| {
                    with_servers_mut(config, |servers| {
                        if let Some(server) = servers.remove(server_id) {
                            servers.insert(new_id.clone(), server);
                        }
                    });
                });
                self.mode = Mode::Edit {
                    server_id: new_id.clone(),
                };
                PanelAction::McpReloadWithMessage(format!("Renamed MCP server to `{new_id}`."))
            }
            EDIT_PRIMARY => {
                let field = if server_transport(global_cfg, server_id) == "http" {
                    "url"
                } else {
                    "command"
                };
                self.set_server_value(
                    cfg,
                    global_cfg,
                    writer,
                    server_id,
                    field,
                    Value::String(raw),
                )
            }
            EDIT_SECONDARY => {
                if server_transport(global_cfg, server_id) == "http" {
                    let value = if raw.is_empty() {
                        Value::Null
                    } else {
                        Value::String(raw)
                    };
                    self.set_server_value(
                        cfg,
                        global_cfg,
                        writer,
                        server_id,
                        "bearer_token_env",
                        value,
                    )
                } else {
                    self.set_server_value(
                        cfg,
                        global_cfg,
                        writer,
                        server_id,
                        "args",
                        Value::Array(
                            raw.split_whitespace()
                                .map(|arg| Value::String(arg.to_string()))
                                .collect(),
                        ),
                    )
                }
            }
            EDIT_MAP => {
                let field = if server_transport(global_cfg, server_id) == "http" {
                    "headers"
                } else {
                    "env"
                };
                let parsed = parse_map_preserving_redacted(
                    &raw,
                    server_map_value(global_cfg, server_id, field),
                );
                self.set_server_value(
                    cfg,
                    global_cfg,
                    writer,
                    server_id,
                    field,
                    Value::Object(parsed),
                )
            }
            EDIT_MAP_FROM => {
                let field = if server_transport(global_cfg, server_id) == "http" {
                    "headers_from"
                } else {
                    "env_from"
                };
                let parsed = parse_map_preserving_redacted(
                    &raw,
                    server_map_value(global_cfg, server_id, field),
                );
                self.set_server_value(
                    cfg,
                    global_cfg,
                    writer,
                    server_id,
                    field,
                    Value::Object(parsed),
                )
            }
            EDIT_STARTUP => self.set_server_value(
                cfg,
                global_cfg,
                writer,
                server_id,
                "startup_timeout_secs",
                json!(parse_timeout(&raw, 10)),
            ),
            EDIT_TOOL_TIMEOUT => self.set_server_value(
                cfg,
                global_cfg,
                writer,
                server_id,
                "tool_timeout_secs",
                json!(parse_timeout(&raw, 30)),
            ),
            _ => PanelAction::None,
        }
    }

    fn set_server_value(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
        server_id: &str,
        field: &'static str,
        value: Value,
    ) -> PanelAction {
        apply_mcp_config_change(cfg, global_cfg, writer, |config| {
            with_server_mut(config, server_id, |server| {
                if value.is_null() {
                    server.remove(field);
                } else {
                    server.insert(field.to_string(), value.clone());
                }
            });
        });
        PanelAction::McpReloadWithMessage(format!("Saved MCP `{field}`."))
    }

    fn toggle_transport(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
        server_id: &str,
    ) -> PanelAction {
        let next = if server_transport(global_cfg, server_id) == "http" {
            "stdio"
        } else {
            "http"
        };
        apply_mcp_config_change(cfg, global_cfg, writer, |config| {
            with_server_mut(config, server_id, |server| {
                server.insert("transport".to_string(), Value::String(next.to_string()));
                materialize_transport_defaults(server, next);
            });
        });
        PanelAction::McpReloadWithMessage(format!("MCP transport set to `{next}`."))
    }

    fn toggle_bool(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
        server_id: &str,
        field: &'static str,
    ) -> PanelAction {
        let next = !server_bool(global_cfg, server_id, field, false);
        apply_mcp_config_change(cfg, global_cfg, writer, |config| {
            with_server_mut(config, server_id, |server| {
                server.insert(field.to_string(), Value::Bool(next));
            });
        });
        PanelAction::McpReloadWithMessage(format!("Saved MCP `{field}`."))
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
        self.mode = Mode::Edit {
            server_id: id.clone(),
        };
        self.idx = EDIT_PRIMARY;
        PanelAction::McpReloadWithMessage(format!("Added MCP server `{id}`."))
    }

    fn delete_server(
        &mut self,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
        server_id: &str,
    ) -> PanelAction {
        apply_mcp_config_change(cfg, global_cfg, writer, |config| {
            with_servers_mut(config, |servers| {
                servers.remove(server_id);
            });
        });
        self.mode = Mode::List;
        self.idx = 0;
        PanelAction::McpReloadWithMessage(format!("Deleted MCP server `{server_id}`."))
    }
}

#[cfg(test)]
mod tests;
