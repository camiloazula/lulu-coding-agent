//! `McpPanel`: configure and operate Model Context Protocol servers.

use std::sync::Arc;

use crate::config_writer::ConfigWriter;
use crate::runtime::terminal::Frame;
use config::{
    schema::{is_secret_key, CapabilityEntry},
    Config,
};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
};
use serde_json::{json, Map, Value};

use super::{
    apply_config_change, bool_display, edit_field_line, handle_arrow_navigation, pad, render_hints,
    render_table_list, split_panel, text_value, PanelAction, DIM_COLOR, PRIMARY, SECONDARY, THIRD,
};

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
}

impl McpPanel {
    pub(crate) fn new() -> Self {
        Self {
            idx: 0,
            mode: Mode::List,
            edit_buffer: None,
        }
    }

    pub(crate) fn is_editing(&self) -> bool {
        // True while a field edit is active OR while drilled into a server's
        // editor — the same trick ModelPanel uses (`drill.is_some()`): it
        // routes esc/← to this panel (back to the list) instead of letting
        // the universal close shim in `panels/mod.rs` shut the whole panel.
        self.edit_buffer.is_some() || matches!(self.mode, Mode::Edit { .. })
    }

    pub(crate) fn paste(&mut self, s: &str) {
        if let Some(buf) = self.edit_buffer.as_mut() {
            super::paste_into_buffer(buf, s);
        }
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config) {
        match &self.mode {
            Mode::List => self.render_list(frame, area, cfg),
            Mode::Edit { server_id } => self.render_editor(frame, area, cfg, server_id),
        }
    }

    fn render_list(&self, frame: &mut Frame, area: Rect, cfg: &Config) {
        let (body, footer) = split_panel(area);
        let servers = capability_mcp::server_statuses();
        let ids = server_ids(cfg);
        let count = ids.len() + LIST_ACTION_COUNT;
        let selected = self.idx.min(count.saturating_sub(1));
        render_table_list(frame, body, count, selected, |i, is_sel| {
            if let Some(id) = ids.get(i) {
                let status = servers.iter().find(|server| server.id == *id);
                let connected =
                    status.map_or("new", |server| if server.connected { "on " } else { "off" });
                let transport =
                    status.map_or_else(|| server_transport(cfg, id), |server| server.transport);
                let trusted = status.map_or_else(
                    || server_bool(cfg, id, "trusted", false),
                    |server| server.trusted,
                );
                let state = status.map_or_else(
                    || "not loaded".to_string(),
                    |server| {
                        if server.connected {
                            server
                                .implementation
                                .as_deref()
                                .unwrap_or(server.status.as_str())
                                .to_string()
                        } else {
                            server.status.clone()
                        }
                    },
                );
                let trust = if trusted { "trusted" } else { "untrusted" };
                return Line::from(vec![
                    super::prefix_span(is_sel),
                    Span::styled(format!("{connected} "), Style::default().fg(PRIMARY)),
                    Span::styled(
                        pad(id, 18),
                        Style::default()
                            .fg(if is_sel { PRIMARY } else { SECONDARY })
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(pad(transport, 8), Style::default().fg(THIRD)),
                    Span::styled(pad(trust, 10), Style::default().fg(DIM_COLOR)),
                    Span::styled(state, Style::default().fg(DIM_COLOR)),
                ]);
            }

            let action = i - ids.len();
            let label = match action {
                LIST_ADD_STDIO => "Add stdio server",
                LIST_ADD_HTTP => "Add HTTP server",
                LIST_RELOAD => "Reload MCP config",
                LIST_DISCONNECT => "Disconnect all MCP",
                _ => "",
            };
            Line::from(vec![
                super::prefix_span(is_sel),
                Span::styled(
                    label.to_string(),
                    Style::default()
                        .fg(if is_sel { PRIMARY } else { SECONDARY })
                        .add_modifier(Modifier::BOLD),
                ),
            ])
        });

        render_hints(
            frame,
            footer,
            &[
                ("↑↓", "navigate"),
                ("↵", "edit / run"),
                ("→", "edit"),
                ("a", "add stdio"),
                ("h", "add http"),
                ("r", "reload"),
                ("d", "disconnect"),
                ("esc", "close"),
            ],
        );
    }

    fn render_editor(&self, frame: &mut Frame, area: Rect, cfg: &Config, server_id: &str) {
        let (body, footer) = split_panel(area);
        let Some(server) = server_object(cfg, server_id) else {
            frame.render_widget(
                ratatui::widgets::Paragraph::new(Line::from(vec![
                    Span::raw("  "),
                    Span::styled("Server was removed.", Style::default().fg(DIM_COLOR)),
                ])),
                body,
            );
            render_hints(frame, footer, &[("esc", "back")]);
            return;
        };
        let transport = server_str_value(server, "transport", "stdio");
        let is_http = transport == "http";
        let selected = self.idx.min(EDIT_ROW_COUNT - 1);
        render_table_list(
            frame,
            body,
            EDIT_ROW_COUNT,
            selected,
            |row, is_sel| match row {
                EDIT_BACK => action_line("Back to MCP servers", is_sel),
                EDIT_ID => self.field_line("Server id", server_id, is_sel),
                EDIT_TRANSPORT => self.field_line("Transport", transport, is_sel),
                EDIT_PRIMARY => {
                    if is_http {
                        self.field_line("URL", server_str_value(server, "url", ""), is_sel)
                    } else {
                        self.field_line("Command", server_str_value(server, "command", ""), is_sel)
                    }
                }
                EDIT_SECONDARY => {
                    if is_http {
                        self.field_line(
                            "Bearer env",
                            server_str_value(server, "bearer_token_env", ""),
                            is_sel,
                        )
                    } else {
                        self.field_line("Args", &array_to_text(server.get("args")), is_sel)
                    }
                }
                EDIT_MAP => {
                    if is_http {
                        self.field_line("Headers", &map_to_text(server.get("headers")), is_sel)
                    } else {
                        self.field_line("Env", &map_to_text(server.get("env")), is_sel)
                    }
                }
                EDIT_MAP_FROM => {
                    if is_http {
                        self.field_line(
                            "Headers from",
                            &map_to_text(server.get("headers_from")),
                            is_sel,
                        )
                    } else {
                        self.field_line("Env from", &map_to_text(server.get("env_from")), is_sel)
                    }
                }
                EDIT_TRUSTED => {
                    let (value, color) =
                        bool_display(server_bool_from_object(server, "trusted", false));
                    edit_field_line("Trusted", LABEL_W, is_sel, value, color)
                }
                EDIT_STARTUP => self.field_line(
                    "Startup sec",
                    &server_u64_from_object(server, "startup_timeout_secs", 10).to_string(),
                    is_sel,
                ),
                EDIT_TOOL_TIMEOUT => self.field_line(
                    "Tool sec",
                    &server_u64_from_object(server, "tool_timeout_secs", 30).to_string(),
                    is_sel,
                ),
                EDIT_DELETE => action_line("Delete server", is_sel),
                _ => Line::default(),
            },
        );

        if let Some(buf) = &self.edit_buffer {
            super::set_cursor_at_field_end(frame, body, self.idx, buf.chars().count(), LABEL_W);
        }

        if self.edit_buffer.is_some() {
            render_hints(frame, footer, &[("↵", "save"), ("esc", "cancel edit")]);
        } else {
            render_hints(
                frame,
                footer,
                &[
                    ("↑↓", "navigate"),
                    ("↵/space", "edit / toggle"),
                    ("del", "delete"),
                    ("esc/←", "back"),
                ],
            );
        }
    }

    fn field_line(&self, label: &str, stored: &str, is_sel: bool) -> Line<'static> {
        let buf = self.edit_buffer.as_ref().filter(|_| is_sel);
        let (value, color) = text_value(stored, buf, "(unset)");
        edit_field_line(label, LABEL_W, is_sel, value, color)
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

fn action_line(label: &str, is_sel: bool) -> Line<'static> {
    Line::from(vec![
        super::prefix_span(is_sel),
        Span::styled(
            label.to_string(),
            Style::default()
                .fg(if is_sel { PRIMARY } else { SECONDARY })
                .add_modifier(Modifier::BOLD),
        ),
    ])
}

fn apply_mcp_config_change(
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
    mutate: impl Fn(&mut Config),
) {
    apply_config_change(cfg, global_cfg, writer, mutate);
    if let Err(error) = writer.flush() {
        tracing::warn!(%error, "failed to flush MCP config change before reload");
    }
}

fn server_ids(cfg: &Config) -> Vec<String> {
    servers_object(cfg)
        .map(|servers| {
            let mut ids: Vec<String> = servers.keys().cloned().collect();
            ids.sort();
            ids
        })
        .unwrap_or_default()
}

fn servers_object(cfg: &Config) -> Option<&Map<String, Value>> {
    cfg.capabilities
        .get(MCP_CAPABILITY)
        .and_then(|entry| entry.configurations.get(CONFIG_SERVERS))
        .and_then(Value::as_object)
}

fn server_object<'a>(cfg: &'a Config, id: &str) -> Option<&'a Map<String, Value>> {
    servers_object(cfg)?.get(id)?.as_object()
}

fn server_map_value<'a>(cfg: &'a Config, id: &str, field: &str) -> Option<&'a Map<String, Value>> {
    server_object(cfg, id)?.get(field)?.as_object()
}

fn with_servers_mut(cfg: &mut Config, mutate: impl FnOnce(&mut Map<String, Value>)) {
    let entry = cfg
        .capabilities
        .entry(MCP_CAPABILITY.to_string())
        .or_insert_with(|| CapabilityEntry {
            enabled: true,
            configurations: std::collections::HashMap::new(),
        });
    // Deliberately do NOT force `entry.enabled = true` here: edits, toggles, and
    // deletes must not silently re-enable a disabled MCP capability. Only
    // `add_server` opts the capability back on (via `enable_mcp`).
    let value = entry
        .configurations
        .entry(CONFIG_SERVERS.to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !value.is_object() {
        *value = Value::Object(Map::new());
    }
    if let Value::Object(servers) = value {
        mutate(servers);
    }
}

/// Enable the MCP capability, materializing its config entry if absent. Adding
/// a server is an explicit opt-in to MCP, so this is the one mutation that turns
/// the capability on.
fn enable_mcp(cfg: &mut Config) {
    cfg.capabilities
        .entry(MCP_CAPABILITY.to_string())
        .or_insert_with(|| CapabilityEntry {
            enabled: true,
            configurations: std::collections::HashMap::new(),
        })
        .enabled = true;
}

fn with_server_mut(cfg: &mut Config, id: &str, mutate: impl FnOnce(&mut Map<String, Value>)) {
    with_servers_mut(cfg, |servers| {
        if let Some(Value::Object(server)) = servers.get_mut(id) {
            mutate(server);
        }
    });
}

fn default_server(transport: &str) -> Value {
    let mut server = Map::new();
    server.insert(
        "transport".to_string(),
        Value::String(transport.to_string()),
    );
    server.insert("trusted".to_string(), Value::Bool(false));
    server.insert("startup_timeout_secs".to_string(), json!(10));
    server.insert("tool_timeout_secs".to_string(), json!(30));
    materialize_transport_defaults(&mut server, transport);
    Value::Object(server)
}

fn materialize_transport_defaults(server: &mut Map<String, Value>, transport: &str) {
    if transport == "http" {
        server
            .entry("url".to_string())
            .or_insert_with(|| Value::String(String::new()));
        server
            .entry("headers".to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        server
            .entry("headers_from".to_string())
            .or_insert_with(|| Value::Object(Map::new()));
    } else {
        server
            .entry("command".to_string())
            .or_insert_with(|| Value::String(String::new()));
        server
            .entry("args".to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
        server
            .entry("env".to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        server
            .entry("env_from".to_string())
            .or_insert_with(|| Value::Object(Map::new()));
    }
}

fn unique_server_id(cfg: &Config, transport: &str) -> String {
    let base = if transport == "http" {
        "http-server"
    } else {
        "stdio-server"
    };
    let ids = server_ids(cfg);
    if !ids.iter().any(|id| id == base) {
        return base.to_string();
    }
    for i in 2.. {
        let candidate = format!("{base}-{i}");
        if !ids.iter().any(|id| id == &candidate) {
            return candidate;
        }
    }
    base.to_string()
}

fn server_transport<'a>(cfg: &'a Config, id: &str) -> &'a str {
    server_object(cfg, id).map_or("stdio", |server| {
        server_str_value(server, "transport", "stdio")
    })
}

fn server_str_value<'a>(server: &'a Map<String, Value>, field: &str, fallback: &'a str) -> &'a str {
    server
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or(fallback)
}

fn server_bool(cfg: &Config, id: &str, field: &str, fallback: bool) -> bool {
    server_object(cfg, id).map_or(fallback, |server| {
        server_bool_from_object(server, field, fallback)
    })
}

fn server_bool_from_object(server: &Map<String, Value>, field: &str, fallback: bool) -> bool {
    server
        .get(field)
        .and_then(Value::as_bool)
        .unwrap_or(fallback)
}

fn server_u64_from_object(server: &Map<String, Value>, field: &str, fallback: u64) -> u64 {
    server
        .get(field)
        .and_then(Value::as_u64)
        .unwrap_or(fallback)
}

fn array_to_text(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

fn map_to_text(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_object)
        .map(|map| {
            let mut entries: Vec<String> = map
                .iter()
                .filter_map(|(key, value)| {
                    value.as_str().map(|value| {
                        let shown = if is_secret_key(key) {
                            REDACTED_VALUE
                        } else {
                            value
                        };
                        format!("{key}={shown}")
                    })
                })
                .collect();
            entries.sort();
            entries.join(", ")
        })
        .unwrap_or_default()
}

#[cfg(test)]
fn parse_map(raw: &str) -> Map<String, Value> {
    parse_map_preserving_redacted(raw, None)
}

fn parse_map_preserving_redacted(
    raw: &str,
    existing: Option<&Map<String, Value>>,
) -> Map<String, Value> {
    raw.split(',')
        .filter_map(|entry| {
            let (key, value) = entry.trim().split_once('=')?;
            let key = key.trim();
            if key.is_empty() {
                return None;
            }
            let value = value.trim();
            let parsed = if value == REDACTED_VALUE && is_secret_key(key) {
                existing
                    .and_then(|map| map.get(key))
                    .cloned()
                    .unwrap_or_else(|| Value::String(value.to_string()))
            } else {
                Value::String(value.to_string())
            };
            Some((key.to_string(), parsed))
        })
        .collect()
}

fn parse_timeout(raw: &str, fallback: u64) -> u64 {
    raw.trim()
        .parse::<u64>()
        .map_or(fallback, |value| value.max(1))
}

fn sanitize_server_id(raw: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.') {
            out.push(ch);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    out.trim_matches('-').chars().take(64).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_map_accepts_comma_separated_pairs() {
        let parsed = parse_map("A=one, B = two, nope, =skip");
        assert_eq!(parsed.get("A").and_then(Value::as_str), Some("one"));
        assert_eq!(parsed.get("B").and_then(Value::as_str), Some("two"));
        assert!(!parsed.contains_key(""));
    }

    #[test]
    fn map_to_text_redacts_secret_like_keys() {
        let value = json!({
            "Authorization": "Bearer real-token",
            "X-Client": "lulu",
        });

        assert_eq!(
            map_to_text(Some(&value)),
            "Authorization=(set), X-Client=lulu"
        );
    }

    #[test]
    fn parse_map_preserves_existing_redacted_secret_values() {
        let mut existing = Map::new();
        existing.insert(
            "Authorization".to_string(),
            Value::String("Bearer real-token".to_string()),
        );

        let parsed =
            parse_map_preserving_redacted("Authorization=(set), X-Client=lulu", Some(&existing));

        assert_eq!(
            parsed.get("Authorization").and_then(Value::as_str),
            Some("Bearer real-token")
        );
        assert_eq!(parsed.get("X-Client").and_then(Value::as_str), Some("lulu"));
    }

    #[test]
    fn sanitize_server_id_keeps_safe_tool_name_chars() {
        assert_eq!(sanitize_server_id(" Slack Search! "), "Slack-Search");
        assert_eq!(sanitize_server_id("///"), "");
    }

    #[test]
    fn with_servers_mut_materializes_global_mcp_slot() {
        let mut cfg = Config::default();
        with_servers_mut(&mut cfg, |servers| {
            servers.insert("fs".to_string(), default_server("stdio"));
        });
        assert!(server_object(&cfg, "fs").is_some());
        assert_eq!(server_transport(&cfg, "fs"), "stdio");
    }
}
