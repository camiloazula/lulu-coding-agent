//! The MCP servers in the global config (design spec §9.12, Settings ›
//! Integrations › MCP servers): how they are read, how they are changed, and
//! what the list and a server's form say, for the terminal's sheet and the
//! app's window alike.
//!
//! The servers live in `capabilities.mcp.configurations.servers` of the
//! global config as plain JSON, so that is read and written here as such;
//! this crate does not depend on the MCP capability. A client reads how the
//! servers are doing from the capability (a [`McpServerStatus`], the one type
//! the capability and every frontend share) and hands it to [`server_state`].
//!
//! Every change goes through [`apply_mcp_config_change`] (saved and flushed
//! before the reload that follows, so the reload reads what was written) and
//! the frontend reloads MCP after it, with the notice the function names.

mod form;

use std::sync::Arc;

use capabilities_core::McpServerStatus;
use config::schema::{is_secret_key, is_variable_name, CapabilityEntry};
use config::Config;
use serde_json::{json, Map, Value};

use crate::present::SECRET_MASK;
use crate::settings::config_writer::{apply_config_change, ConfigWriter};

pub use form::{
    server_form, server_secrets, server_state, test_passed, ServerForm, ServerFormField,
    ServerFormKind, ServerState, ServerTestStanding, ERROR_WORD, STATUS_LABEL, TESTING,
    TEST_FAILED, TEST_LABEL,
};

/// The capability the servers belong to.
pub const MCP_CAPABILITY: &str = "mcp";
/// The key of the servers in its configuration.
pub const CONFIG_SERVERS: &str = "servers";
/// How a secret in an environment or headers map shows (§8): its value is
/// never drawn, and saving the mask back keeps it.
pub const REDACTED_VALUE: &str = SECRET_MASK;

/// The two transports.
pub const STDIO: &str = "stdio";
pub const HTTP: &str = "http";

/// The timeouts' defaults, in seconds.
pub const STARTUP_DEFAULT: u64 = 10;
pub const TOOL_DEFAULT: u64 = 30;
/// The unit the timeouts are given in.
pub const SECONDS_UNIT: &str = "seconds";

/// The server list's title and note.
pub const LIST_TITLE: &str = "MCP servers";
pub const LIST_NOTE: &str =
    "Each change is saved and reloads MCP; untrusted tools ask before they run.";

/// The list's actions, each its label and, where it has one, its detail.
pub const ADD_STDIO_LABEL: &str = "Add stdio server";
pub const ADD_STDIO_DETAIL: &str = "A server Lulu starts as a local program";
pub const ADD_HTTP_LABEL: &str = "Add HTTP server";
pub const ADD_HTTP_DETAIL: &str = "A server Lulu reaches at a URL";
pub const RELOAD_LABEL: &str = "Reload MCP config";
pub const DISCONNECT_LABEL: &str = "Disconnect all MCP";
pub const DISCONNECT_DETAIL: &str = "Closes every session; the next MCP tool use reconnects.";

/// What a not-loaded server's detail line says.
pub const NOT_LOADED_DETAIL: &str = "Not loaded yet: reload MCP to start it.";

/// The title of the form of the server called `name` ([`server_name`]).
#[must_use]
pub fn form_title(name: &str) -> String {
    format!("MCP server {name}")
}

/// The name people read for server `id`, the name the model is shown and
/// `/status` prints. `plugin` is the plugin that declared the server (`None`
/// for one the user configured).
///
/// A server that is loaded says its own name (`status`): it is the name the
/// capability gave it, so it keeps it while the config changes under it, until
/// MCP reloads. One that is not loaded gets the name the capability would give
/// it: a plugin's main server (`<plugin>/<plugin>`) goes by the plugin's name
/// alone, unless a server the user configured and the capability runs
/// ([`usable_server_ids`]) has the plugin's name, which keeps it.
///
/// What is keyed by the server (its config entry, its key accounts, a test)
/// keeps using the id: a name only labels.
#[must_use]
pub fn server_name(
    id: &str,
    plugin: Option<&str>,
    status: Option<&McpServerStatus>,
    global_cfg: &Config,
) -> String {
    match status {
        Some(status) => status.name.clone(),
        None => capabilities_core::mcp_server_name(id, plugin, usable_server_ids(global_cfg)),
    }
}

/// The ids of the servers in `cfg` the MCP capability runs: a name that can be
/// a part of a tool's name, an entry it can read (the rule the capability
/// applies, [`capabilities_core::mcp_user_server_usable`]). A server that
/// fails either is listed but never displaces another's name.
#[must_use]
pub fn usable_server_ids(cfg: &Config) -> Vec<String> {
    servers_object(cfg)
        .map(|servers| {
            let mut ids: Vec<String> = servers
                .iter()
                .filter(|(id, entry)| capabilities_core::mcp_user_server_usable(id, entry))
                .map(|(id, _)| id.clone())
                .collect();
            ids.sort();
            ids
        })
        .unwrap_or_default()
}

/// Save a change to the MCP configuration and flush it, so the reload that
/// follows reads what was written. `mutate` runs on both the session's and
/// the global config.
pub fn apply_mcp_config_change(
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
    mutate: impl Fn(&mut Config),
) {
    apply_config_change(cfg, global_cfg, writer, mutate);
    match writer.flush() {
        Ok(()) => writer.settle_documents(global_cfg, cfg),
        Err(error) => {
            tracing::warn!(%error, "failed to flush MCP config change before reload");
            writer.abandon_claims(global_cfg, cfg);
        }
    }
}

/// The ids of the servers in `cfg`, sorted.
#[must_use]
pub fn server_ids(cfg: &Config) -> Vec<String> {
    servers_object(cfg)
        .map(|servers| {
            let mut ids: Vec<String> = servers.keys().cloned().collect();
            ids.sort();
            ids
        })
        .unwrap_or_default()
}

/// How many servers the global config holds.
#[must_use]
pub fn server_count(global_cfg: &Config) -> usize {
    server_ids(global_cfg).len()
}

fn servers_object(cfg: &Config) -> Option<&Map<String, Value>> {
    cfg.capabilities
        .get(MCP_CAPABILITY)
        .and_then(|entry| entry.configurations.get(CONFIG_SERVERS))
        .and_then(Value::as_object)
}

/// Server `id` as the config holds it.
#[must_use]
pub fn server_object<'a>(cfg: &'a Config, id: &str) -> Option<&'a Map<String, Value>> {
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
    server.insert("startup_timeout_secs".to_string(), json!(STARTUP_DEFAULT));
    server.insert("tool_timeout_secs".to_string(), json!(TOOL_DEFAULT));
    materialize_transport_defaults(&mut server, transport);
    Value::Object(server)
}

fn materialize_transport_defaults(server: &mut Map<String, Value>, transport: &str) {
    if transport == HTTP {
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
    let base = if transport == HTTP {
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

/// Server `id`'s transport; `stdio` for one the config does not hold.
#[must_use]
pub fn server_transport<'a>(cfg: &'a Config, id: &str) -> &'a str {
    server_object(cfg, id).map_or(STDIO, |server| server_str_value(server, "transport", STDIO))
}

fn server_str_value<'a>(server: &'a Map<String, Value>, field: &str, fallback: &'a str) -> &'a str {
    server
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or(fallback)
}

/// Whether server `id` is trusted (its tools run without asking).
#[must_use]
pub fn server_trusted(cfg: &Config, id: &str) -> bool {
    server_object(cfg, id).is_some_and(|server| server_bool_from_object(server, "trusted", false))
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

/// A server name the tools' names can carry
/// (`capabilities_core::server_name_problem`): letters, digits, `_` and `-`,
/// starting and ending with a letter or digit, no `__`, at most 64
/// characters. Anything else becomes a dash, and runs of `_` one `_`.
#[must_use]
pub fn sanitize_server_id(raw: &str) -> String {
    let edge = |ch: char| !ch.is_ascii_alphanumeric();
    let mut out = String::new();
    for ch in raw.trim().chars() {
        let next = if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
            ch
        } else {
            '-'
        };
        let repeats = match next {
            '_' => out.ends_with('_'),
            '-' => out.ends_with('-'),
            _ => false,
        };
        if !repeats {
            out.push(next);
        }
    }
    let cut: String = out
        .trim_matches(edge)
        .chars()
        .take(capabilities_core::MAX_SERVER_NAME)
        .collect();
    cut.trim_matches(edge).to_owned()
}

// -- changes ---------------------------------------------------------------

/// The notice for a server added.
#[must_use]
pub fn added_notice(id: &str) -> String {
    format!("Added MCP server `{id}`.")
}

/// The notice for a server deleted.
#[must_use]
pub fn deleted_notice(id: &str) -> String {
    format!("Deleted MCP server `{id}`.")
}

/// The notice for a server switched to transport `next`.
#[must_use]
pub fn transport_notice(next: &str) -> String {
    format!("MCP transport set to `{next}`.")
}

/// The notice for a server's trust changed.
pub const TRUSTED_NOTICE: &str = "Saved MCP `trusted`.";

/// Add a server of `transport` (`stdio` or `http`) with a fresh id, and
/// enable MCP. The new id.
pub fn add_server(
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
    transport: &'static str,
) -> String {
    let id = unique_server_id(global_cfg, transport);
    apply_mcp_config_change(cfg, global_cfg, writer, |config| {
        enable_mcp(config);
        with_servers_mut(config, |servers| {
            servers.insert(id.clone(), default_server(transport));
        });
    });
    id
}

/// Delete server `id`. The notice to show ([`deleted_notice`]).
pub fn delete_server(
    id: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> String {
    apply_mcp_config_change(cfg, global_cfg, writer, |config| {
        with_servers_mut(config, |servers| {
            servers.remove(id);
        });
    });
    deleted_notice(id)
}

/// Switch server `id` to transport `next`, keeping what both share. Whether
/// anything changed: none does for the transport it already has. The notice
/// is [`transport_notice`].
pub fn set_transport(
    id: &str,
    next: &'static str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> bool {
    if server_transport(global_cfg, id) == next {
        return false;
    }
    apply_mcp_config_change(cfg, global_cfg, writer, |config| {
        with_server_mut(config, id, |server| {
            server.insert("transport".to_string(), Value::String(next.to_string()));
            materialize_transport_defaults(server, next);
        });
    });
    true
}

/// Flip server `id`'s trust. The notice to show ([`TRUSTED_NOTICE`]).
pub fn toggle_trusted(
    id: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> String {
    let next = !server_trusted(global_cfg, id);
    apply_mcp_config_change(cfg, global_cfg, writer, |config| {
        with_server_mut(config, id, |server| {
            server.insert("trusted".to_string(), Value::Bool(next));
        });
    });
    TRUSTED_NOTICE.to_string()
}

/// A field of a server's form that is typed: what [`save_field`] saves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerField {
    /// The server's id: saving renames it.
    Name,
    /// The command (stdio) or the URL (HTTP).
    Primary,
    /// The arguments (stdio) or the bearer token's variable (HTTP).
    Secondary,
    /// The bearer token itself (HTTP only; a stdio server has none).
    BearerToken,
    /// The environment (stdio) or the headers (HTTP).
    Map,
    /// Where the environment (stdio) or the headers (HTTP) come from.
    MapFrom,
    StartupTimeout,
    ToolTimeout,
}

/// What a bearer token's variable that is not a variable name is refused
/// with. It never repeats the text: that may be the token.
pub const NOT_A_VARIABLE: &str =
    "That is not an environment variable name. To use the token itself, put it in Bearer token.";

/// What a bearer token with a space in it is refused with.
pub const NOT_A_TOKEN: &str =
    "A bearer token has no spaces. Paste only the token, without `Bearer `.";

/// A field saved: the notice to show, and the new id when the server was
/// renamed (the form follows it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedField {
    pub message: String,
    pub renamed_to: Option<String>,
}

/// Save `raw`, the field's new text, into server `id`. `Ok(None)` when there
/// is nothing to do (a rename to the name it has), `Err` the refusal to show
/// (a name that is empty or taken).
///
/// # Errors
///
/// The words of the refusal: `Server id cannot be empty.`, ``Server `x`
/// already exists.``, [`NOT_A_VARIABLE`] or [`NOT_A_TOKEN`].
pub fn save_field(
    id: &str,
    field: ServerField,
    raw: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Result<Option<SavedField>, String> {
    let raw = raw.trim().to_string();
    let http = server_transport(global_cfg, id) == HTTP;
    let (key, value) = match field {
        ServerField::Name => return rename(id, &raw, cfg, global_cfg, writer),
        ServerField::Primary => (if http { "url" } else { "command" }, Value::String(raw)),
        // The mask means "as saved"; so does a token field on a transport
        // that has none. Typing after the mask replaces the token.
        ServerField::BearerToken if !http || raw == REDACTED_VALUE => return Ok(None),
        ServerField::BearerToken => {
            let token = raw.strip_prefix(REDACTED_VALUE).unwrap_or(&raw).trim();
            if token.contains(char::is_whitespace) {
                return Err(NOT_A_TOKEN.to_string());
            }
            ("bearer_token", non_empty(token.to_string()))
        }
        ServerField::Secondary if http => {
            if !raw.is_empty() && !is_variable_name(&raw) {
                return Err(NOT_A_VARIABLE.to_string());
            }
            ("bearer_token_env", non_empty(raw))
        }
        ServerField::Secondary => (
            "args",
            Value::Array(
                raw.split_whitespace()
                    .map(|arg| Value::String(arg.to_string()))
                    .collect(),
            ),
        ),
        ServerField::Map | ServerField::MapFrom => {
            let key = match (field == ServerField::Map, http) {
                (true, true) => "headers",
                (true, false) => "env",
                (false, true) => "headers_from",
                (false, false) => "env_from",
            };
            let parsed = parse_map_preserving_redacted(&raw, server_map_value(global_cfg, id, key));
            (key, Value::Object(parsed))
        }
        ServerField::StartupTimeout => (
            "startup_timeout_secs",
            json!(parse_timeout(&raw, STARTUP_DEFAULT)),
        ),
        ServerField::ToolTimeout => (
            "tool_timeout_secs",
            json!(parse_timeout(&raw, TOOL_DEFAULT)),
        ),
    };
    apply_mcp_config_change(cfg, global_cfg, writer, |config| {
        with_server_mut(config, id, |server| {
            if value.is_null() {
                server.remove(key);
            } else {
                server.insert(key.to_string(), value.clone());
            }
        });
    });
    Ok(Some(SavedField {
        message: format!("Saved MCP `{key}`."),
        renamed_to: None,
    }))
}

/// `raw` as a value, `null` (the key is removed) when it is empty.
fn non_empty(raw: String) -> Value {
    if raw.is_empty() {
        Value::Null
    } else {
        Value::String(raw)
    }
}

fn rename(
    id: &str,
    raw: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Result<Option<SavedField>, String> {
    let new_id = sanitize_server_id(raw);
    if new_id.is_empty() {
        return Err("Server id cannot be empty.".to_string());
    }
    if new_id == id {
        return Ok(None);
    }
    if server_object(global_cfg, &new_id).is_some() {
        return Err(format!("Server `{new_id}` already exists."));
    }
    apply_mcp_config_change(cfg, global_cfg, writer, |config| {
        with_servers_mut(config, |servers| {
            if let Some(server) = servers.remove(id) {
                servers.insert(new_id.clone(), server);
            }
        });
    });
    Ok(Some(SavedField {
        message: format!("Renamed MCP server to `{new_id}`."),
        renamed_to: Some(new_id),
    }))
}

/// What disconnecting every server that worked says.
pub const DISCONNECTED: &str = "MCP sessions disconnected.";

/// What a disconnect that failed says.
#[must_use]
pub fn disconnect_failed(error: &str) -> String {
    format!("MCP disconnect failed: {error}")
}

/// What a reload that worked says: how many servers it found.
#[must_use]
pub fn reloaded_notice(servers: usize) -> String {
    format!("MCP reloaded: {servers} server(s).")
}

#[cfg(test)]
mod tests;
