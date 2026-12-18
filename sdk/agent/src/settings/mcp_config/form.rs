//! What a server's row in the MCP list and its form say: its state, its test and its fields.

use capabilities_core::McpServerStatus;
use config::Config;
use serde_json::{Map, Value};

use super::{
    array_to_text, map_to_text, server_bool_from_object, server_ids, server_object,
    server_str_value, server_transport, server_trusted, server_u64_from_object, ServerField, HTTP,
    NOT_LOADED_DETAIL, REDACTED_VALUE, SECONDS_UNIT, STARTUP_DEFAULT, STDIO, TOOL_DEFAULT,
};
use crate::present::FACT_SEPARATOR;

// -- what the list says ------------------------------------------------------

/// A server's row in the list: its transport and trust, and how it is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerState {
    pub transport: String,
    /// `trusted` or `untrusted`.
    pub trust: &'static str,
    /// `not loaded`, `error`, `connected` or `not connected`.
    pub state: &'static str,
    /// The detail line: the error of a server that failed.
    pub detail: String,
    pub failed: bool,
}

impl ServerState {
    /// The row's description: `stdio · trusted`.
    #[must_use]
    pub fn describe(&self) -> String {
        format!("{}{FACT_SEPARATOR}{}", self.transport, self.trust)
    }

    /// The status a server's form shows, in a word: `Error`, `Connected`,
    /// `Not connected` or `Not loaded`.
    #[must_use]
    pub fn status_word(&self) -> &'static str {
        match self.state {
            "error" => "Error",
            "connected" => "Connected",
            "not connected" => "Not connected",
            _ => "Not loaded",
        }
    }

    /// What a failed server was told, whole and as the server gave it (no
    /// `error:` in front); `None` for one that did not fail.
    #[must_use]
    pub fn raw_error(&self) -> Option<&str> {
        self.failed
            .then(|| self.detail.strip_prefix("error: ").unwrap_or(&self.detail))
    }
}

/// The form's status row, and the button beside it that connects to the
/// server on its own to see whether it works.
pub const STATUS_LABEL: &str = "Status";
pub const TEST_LABEL: &str = "Test";
pub const TESTING: &str = "Testing…";
/// The status of a server that failed, and what a test that failed says
/// beside it (the error itself is the status's to show).
pub const ERROR_WORD: &str = "Error";
pub const TEST_FAILED: &str = "Test failed.";

/// Where a server's test stands.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ServerTestStanding {
    /// No test was started, or it was forgotten.
    #[default]
    Idle,
    /// The server is being connected to.
    Testing,
    /// The server connected and listed its tools: what it says of them.
    Passed(String),
    /// The server did not connect or list: the error, whole.
    Failed(String),
}

/// What a test that passed says: the tools the server lists and who it is.
#[must_use]
pub fn test_passed(tools: usize, implementation: Option<&str>) -> String {
    let count = if tools == 1 {
        "1 tool".to_string()
    } else {
        format!("{tools} tools")
    };
    match implementation {
        Some(name) => format!("Test passed: {count} from {name}."),
        None => format!("Test passed: {count}."),
    }
}

/// Server `id`'s state: its transport and trust, and how it is doing as
/// `status` has it (`None`: not loaded yet). A server that failed says
/// `error`, the error on its detail line.
#[must_use]
pub fn server_state(
    id: &str,
    status: Option<&McpServerStatus>,
    global_cfg: &Config,
) -> ServerState {
    let transport = status.map_or_else(
        || server_transport(global_cfg, id).to_string(),
        |server_status| server_status.transport.to_string(),
    );
    let trusted = status.map_or_else(|| server_trusted(global_cfg, id), |server| server.trusted);
    let trust = if trusted { "trusted" } else { "untrusted" };
    let (state, detail, failed) = match status {
        None => ("not loaded", NOT_LOADED_DETAIL.to_string(), false),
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
    ServerState {
        transport,
        trust,
        state,
        detail,
        failed,
    }
}

// -- what a server's form says -------------------------------------------------

/// A server's form: every field of its transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerForm {
    pub id: String,
    /// `stdio` or `http`.
    pub transport: &'static str,
    pub fields: Vec<ServerFormField>,
}

/// One field of a server's form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerFormField {
    pub kind: ServerFormKind,
    pub label: String,
    /// What the file holds, as the form shows it; empty when unset (a
    /// secret shows as [`REDACTED_VALUE`]). A transport has none.
    pub value: String,
    /// The line under the field (a transport's description). May be empty.
    pub detail: String,
}

/// What a field of the form is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerFormKind {
    /// Typed text; saving it is [`save_field`](super::save_field) with `field`. A `secret` is
    /// masked while it is typed, and its `value` is [`REDACTED_VALUE`] when
    /// set.
    Text { field: ServerField, secret: bool },
    /// One of the two transports; choosing it is [`set_transport`](super::set_transport).
    Transport {
        transport: &'static str,
        chosen: bool,
    },
    /// The trust switch; flipping it is [`toggle_trusted`](super::toggle_trusted).
    Trusted { on: bool },
    /// A timeout in [`SECONDS_UNIT`]; an empty value is `default` seconds
    /// (`default_words`, `10 seconds`).
    Seconds {
        field: ServerField,
        default: u64,
        default_words: String,
    },
    /// Delete the server, after asking `asking`.
    Delete { asking: String },
}

/// The keys the servers in `cfg` declare (the `secrets` list of a stdio
/// server), which the credential store keeps: the key rows under Settings ›
/// Integrations › MCP servers ([`crate::bundle::server_keys`]). A server with none
/// that can be used is left out.
#[must_use]
pub fn server_secrets(cfg: &Config) -> Vec<capabilities_core::ServerSecrets> {
    server_ids(cfg)
        .into_iter()
        .filter(|id| server_transport(cfg, id) != HTTP)
        .filter_map(|id| {
            let server = server_object(cfg, &id)?;
            capabilities_core::ServerSecrets::of_config(&id, &Value::Object(server.clone()))
        })
        .collect()
}

/// Server `id`'s form, `None` when the config holds no such server.
#[must_use]
pub fn server_form(cfg: &Config, id: &str) -> Option<ServerForm> {
    let server = server_object(cfg, id)?;
    let http = server_str_value(server, "transport", STDIO) == HTTP;
    let transport = |name: &'static str, label: &str, detail: &str| ServerFormField {
        kind: ServerFormKind::Transport {
            transport: name,
            chosen: (name == HTTP) == http,
        },
        label: label.to_string(),
        value: String::new(),
        detail: detail.to_string(),
    };
    let mut fields = vec![
        text_field(ServerField::Name, "Name", id.to_string(), ""),
        transport(STDIO, "stdio", "A local program"),
        transport(HTTP, "HTTP", "A URL"),
    ];
    fields.extend(if http {
        http_fields(server)
    } else {
        stdio_fields(server)
    });
    fields.extend(after_transport(server, id));
    Some(ServerForm {
        id: id.to_string(),
        transport: if http { HTTP } else { STDIO },
        fields,
    })
}

/// A field of text in a server's form: the bearer token's is a secret.
fn text_field(field: ServerField, label: &str, value: String, detail: &str) -> ServerFormField {
    ServerFormField {
        kind: ServerFormKind::Text {
            field,
            secret: field == ServerField::BearerToken,
        },
        label: label.to_string(),
        value,
        detail: detail.to_string(),
    }
}

/// What a `NAME=value` map field says of itself.
fn map_detail() -> String {
    format!("NAME=value, comma-separated; a secret shows as {REDACTED_VALUE}, kept as saved.")
}

/// A `NAME=VARIABLE` map as text, sorted. A variable's name is no secret: it
/// is drawn whole, whatever its entry is called.
fn variables_to_text(value: Option<&Value>) -> String {
    let mut entries: Vec<String> = value
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(name, variable)| {
            variable
                .as_str()
                .map(|variable| format!("{name}={variable}"))
        })
        .collect();
    entries.sort();
    entries.join(", ")
}

/// An HTTP server's fields: the URL, the bearer token, the token's
/// variable, the headers and the headers' variables.
fn http_fields(server: &Map<String, Value>) -> Vec<ServerFormField> {
    let token = server_str_value(server, "bearer_token", "");
    vec![
        text_field(
            ServerField::Primary,
            "URL",
            server_str_value(server, "url", "").to_string(),
            "",
        ),
        text_field(
            ServerField::BearerToken,
            "Bearer token",
            if token.is_empty() {
                String::new()
            } else {
                REDACTED_VALUE.to_string()
            },
            &format!(
                "The token itself, without Bearer. Shows as {REDACTED_VALUE}, kept as saved; empty removes it."
            ),
        ),
        text_field(
            ServerField::Secondary,
            "Bearer token from env",
            server_str_value(server, "bearer_token_env", "").to_string(),
            "Name of an environment variable that holds the token. Set it before starting lulu from a terminal.",
        ),
        text_field(
            ServerField::Map,
            "Headers",
            map_to_text(server.get("headers")),
            &map_detail(),
        ),
        text_field(
            ServerField::MapFrom,
            "Headers from",
            variables_to_text(server.get("headers_from")),
            "NAME=VARIABLE, comma-separated: headers read from the environment.",
        ),
    ]
}

/// A stdio server's fields: the command, the arguments, the environment and
/// its variables.
fn stdio_fields(server: &Map<String, Value>) -> Vec<ServerFormField> {
    vec![
        text_field(
            ServerField::Primary,
            "Command",
            server_str_value(server, "command", "").to_string(),
            "",
        ),
        text_field(
            ServerField::Secondary,
            "Args",
            array_to_text(server.get("args")),
            "Arguments, separated by spaces.",
        ),
        text_field(
            ServerField::Map,
            "Env",
            map_to_text(server.get("env")),
            &map_detail(),
        ),
        text_field(
            ServerField::MapFrom,
            "Env from",
            variables_to_text(server.get("env_from")),
            "NAME=VARIABLE, comma-separated: variables passed on from yours.",
        ),
    ]
}

/// The fields after a server's transport's own, whatever its transport:
/// trusted, the two timeouts, and delete.
fn after_transport(server: &Map<String, Value>, id: &str) -> [ServerFormField; 4] {
    [
        ServerFormField {
            kind: ServerFormKind::Trusted {
                on: server_bool_from_object(server, "trusted", false),
            },
            label: "Trusted".to_string(),
            value: String::new(),
            detail: "A trusted server's tools run without asking.".to_string(),
        },
        seconds(
            server,
            ServerField::StartupTimeout,
            "Startup timeout",
            "startup_timeout_secs",
            STARTUP_DEFAULT,
            format!(
                "Seconds to wait for the server to start. Leave it empty to use the default, {STARTUP_DEFAULT}."
            ),
        ),
        seconds(
            server,
            ServerField::ToolTimeout,
            "Tool timeout",
            "tool_timeout_secs",
            TOOL_DEFAULT,
            format!(
                "Seconds to wait for one tool call. Leave it empty to use the default, {TOOL_DEFAULT}."
            ),
        ),
        ServerFormField {
            kind: ServerFormKind::Delete {
                asking: format!("Delete MCP server {id}"),
            },
            label: "Delete this server".to_string(),
            value: String::new(),
            detail: String::new(),
        },
    ]
}

/// A field of seconds, read from `server`'s `key`: empty when the server
/// does not set it, and `default` is used.
fn seconds(
    server: &Map<String, Value>,
    field: ServerField,
    label: &str,
    key: &str,
    default: u64,
    detail: String,
) -> ServerFormField {
    ServerFormField {
        kind: ServerFormKind::Seconds {
            field,
            default,
            default_words: format!("{default} {SECONDS_UNIT}"),
        },
        label: label.to_string(),
        value: server
            .get(key)
            .map(|_| server_u64_from_object(server, key, default).to_string())
            .unwrap_or_default(),
        detail,
    }
}

#[cfg(test)]
mod tests;
