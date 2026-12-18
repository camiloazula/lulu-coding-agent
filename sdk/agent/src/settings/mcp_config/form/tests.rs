//! A server's form whole: every field of each transport, with its kind,
//! label, value and detail.

use serde_json::json;

use super::super::with_servers_mut;
use super::*;

/// A config holding server `id` as `server`.
fn holding(id: &str, server: Value) -> Config {
    let mut cfg = Config::default();
    with_servers_mut(&mut cfg, |servers| {
        servers.insert(id.to_string(), server);
    });
    cfg
}

/// A field of typed text.
fn text(field: ServerField, label: &str, value: &str, detail: &str) -> ServerFormField {
    ServerFormField {
        kind: ServerFormKind::Text {
            field,
            secret: field == ServerField::BearerToken,
        },
        label: label.to_string(),
        value: value.to_string(),
        detail: detail.to_string(),
    }
}

/// The two transports, `http` chosen or not.
fn transports(http: bool) -> [ServerFormField; 2] {
    let transport = |name: &'static str, label: &str, detail: &str| ServerFormField {
        kind: ServerFormKind::Transport {
            transport: name,
            chosen: (name == HTTP) == http,
        },
        label: label.to_string(),
        value: String::new(),
        detail: detail.to_string(),
    };
    [
        transport(STDIO, "stdio", "A local program"),
        transport(HTTP, "HTTP", "A URL"),
    ]
}

/// The fields after the transport's: trust, the two timeouts as the file
/// holds them, and delete.
fn after_transport(id: &str, trusted: bool, startup: &str, tool: &str) -> [ServerFormField; 4] {
    let seconds = |field, label: &str, value: &str, default: u64, detail: &str| ServerFormField {
        kind: ServerFormKind::Seconds {
            field,
            default,
            default_words: format!("{default} seconds"),
        },
        label: label.to_string(),
        value: value.to_string(),
        detail: detail.to_string(),
    };
    [
        ServerFormField {
            kind: ServerFormKind::Trusted { on: trusted },
            label: "Trusted".to_string(),
            value: String::new(),
            detail: "A trusted server's tools run without asking.".to_string(),
        },
        seconds(
            ServerField::StartupTimeout,
            "Startup timeout",
            startup,
            10,
            "Seconds to wait for the server to start. Leave it empty to use the default, 10.",
        ),
        seconds(
            ServerField::ToolTimeout,
            "Tool timeout",
            tool,
            30,
            "Seconds to wait for one tool call. Leave it empty to use the default, 30.",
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

/// The detail of the two maps of names and values.
fn map_detail() -> String {
    format!("NAME=value, comma-separated; a secret shows as {REDACTED_VALUE}, kept as saved.")
}

#[test]
fn a_stdio_servers_form_whole() {
    let cfg = holding(
        "fs",
        json!({
            "transport": "stdio",
            "command": "npx",
            "args": ["-y", "server-fs", "/work"],
            "env": {"HOME": "/home/me", "API_KEY": "hidden"},
            "env_from": {"TOKEN": "MY_TOKEN"},
            "trusted": true,
            "startup_timeout_secs": 20,
        }),
    );
    let mut fields = vec![text(ServerField::Name, "Name", "fs", "")];
    fields.extend(transports(false));
    fields.extend([
        text(ServerField::Primary, "Command", "npx", ""),
        text(
            ServerField::Secondary,
            "Args",
            "-y server-fs /work",
            "Arguments, separated by spaces.",
        ),
        text(
            ServerField::Map,
            "Env",
            &format!("API_KEY={REDACTED_VALUE}, HOME=/home/me"),
            &map_detail(),
        ),
        text(
            ServerField::MapFrom,
            "Env from",
            &format!("TOKEN={REDACTED_VALUE}"),
            "NAME=VARIABLE, comma-separated: variables passed on from yours.",
        ),
    ]);
    fields.extend(after_transport("fs", true, "20", ""));
    assert_eq!(fields.len(), 11);
    assert_eq!(
        server_form(&cfg, "fs"),
        Some(ServerForm {
            id: "fs".to_string(),
            transport: STDIO,
            fields,
        })
    );
}

#[test]
fn an_http_servers_form_whole() {
    let cfg = holding(
        "web",
        json!({
            "transport": "http",
            "url": "https://example.test/mcp",
            "bearer_token": "secret-token",
            "bearer_token_env": "WEB_TOKEN",
            "headers": {"X-Client": "lulu", "Authorization": "Bearer t"},
            "headers_from": {"X-Key": "KEY_VAR"},
            "trusted": false,
            "tool_timeout_secs": 45,
        }),
    );
    let mut fields = vec![text(ServerField::Name, "Name", "web", "")];
    fields.extend(transports(true));
    fields.extend([
        text(ServerField::Primary, "URL", "https://example.test/mcp", ""),
        text(
            ServerField::BearerToken,
            "Bearer token",
            REDACTED_VALUE,
            &format!(
                "The token itself, without Bearer. Shows as {REDACTED_VALUE}, kept as saved; \
                 empty removes it."
            ),
        ),
        text(
            ServerField::Secondary,
            "Bearer token from env",
            "WEB_TOKEN",
            "Name of an environment variable that holds the token. Set it before starting \
             lulu from a terminal.",
        ),
        text(
            ServerField::Map,
            "Headers",
            &format!("Authorization={REDACTED_VALUE}, X-Client=lulu"),
            &map_detail(),
        ),
        text(
            ServerField::MapFrom,
            "Headers from",
            "X-Key=KEY_VAR",
            "NAME=VARIABLE, comma-separated: headers read from the environment.",
        ),
    ]);
    fields.extend(after_transport("web", false, "", "45"));
    assert_eq!(fields.len(), 12);
    assert_eq!(
        server_form(&cfg, "web"),
        Some(ServerForm {
            id: "web".to_string(),
            transport: HTTP,
            fields,
        })
    );
}
