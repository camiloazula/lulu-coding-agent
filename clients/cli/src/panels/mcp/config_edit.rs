use std::sync::Arc;

use agent::config::{
    schema::{is_secret_key, CapabilityEntry},
    Config,
};
use serde_json::{json, Map, Value};

use agent::config_writer::ConfigWriter;

use super::{CONFIG_SERVERS, MCP_CAPABILITY, REDACTED_VALUE};
use agent::config_writer::apply_config_change;

pub(super) fn apply_mcp_config_change(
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

pub(super) fn server_ids(cfg: &Config) -> Vec<String> {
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

pub(super) fn server_object<'a>(cfg: &'a Config, id: &str) -> Option<&'a Map<String, Value>> {
    servers_object(cfg)?.get(id)?.as_object()
}

pub(super) fn server_map_value<'a>(
    cfg: &'a Config,
    id: &str,
    field: &str,
) -> Option<&'a Map<String, Value>> {
    server_object(cfg, id)?.get(field)?.as_object()
}

pub(super) fn with_servers_mut(cfg: &mut Config, mutate: impl FnOnce(&mut Map<String, Value>)) {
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
pub(super) fn enable_mcp(cfg: &mut Config) {
    cfg.capabilities
        .entry(MCP_CAPABILITY.to_string())
        .or_insert_with(|| CapabilityEntry {
            enabled: true,
            configurations: std::collections::HashMap::new(),
        })
        .enabled = true;
}

pub(super) fn with_server_mut(
    cfg: &mut Config,
    id: &str,
    mutate: impl FnOnce(&mut Map<String, Value>),
) {
    with_servers_mut(cfg, |servers| {
        if let Some(Value::Object(server)) = servers.get_mut(id) {
            mutate(server);
        }
    });
}

pub(super) fn default_server(transport: &str) -> Value {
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

pub(super) fn materialize_transport_defaults(server: &mut Map<String, Value>, transport: &str) {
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

pub(super) fn unique_server_id(cfg: &Config, transport: &str) -> String {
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

pub(super) fn server_transport<'a>(cfg: &'a Config, id: &str) -> &'a str {
    server_object(cfg, id).map_or("stdio", |server| {
        server_str_value(server, "transport", "stdio")
    })
}

pub(super) fn server_str_value<'a>(
    server: &'a Map<String, Value>,
    field: &str,
    fallback: &'a str,
) -> &'a str {
    server
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or(fallback)
}

pub(super) fn server_bool(cfg: &Config, id: &str, field: &str, fallback: bool) -> bool {
    server_object(cfg, id).map_or(fallback, |server| {
        server_bool_from_object(server, field, fallback)
    })
}

pub(super) fn server_bool_from_object(
    server: &Map<String, Value>,
    field: &str,
    fallback: bool,
) -> bool {
    server
        .get(field)
        .and_then(Value::as_bool)
        .unwrap_or(fallback)
}

pub(super) fn server_u64_from_object(
    server: &Map<String, Value>,
    field: &str,
    fallback: u64,
) -> u64 {
    server
        .get(field)
        .and_then(Value::as_u64)
        .unwrap_or(fallback)
}

pub(super) fn array_to_text(value: Option<&Value>) -> String {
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

pub(super) fn map_to_text(value: Option<&Value>) -> String {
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
pub(super) fn parse_map(raw: &str) -> Map<String, Value> {
    parse_map_preserving_redacted(raw, None)
}

pub(super) fn parse_map_preserving_redacted(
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

pub(super) fn parse_timeout(raw: &str, fallback: u64) -> u64 {
    raw.trim()
        .parse::<u64>()
        .map_or(fallback, |value| value.max(1))
}

pub(super) fn sanitize_server_id(raw: &str) -> String {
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
mod settle_tests {
    use super::*;
    use agent::ProviderName;

    /// The change is flushed before the reload, so the documents take what the
    /// write put on disk, and the claims the write acted on end.
    #[test]
    fn a_flushed_change_ends_the_claims_it_acted_on() {
        let path = std::env::temp_dir().join(format!(
            "lulu-mcp-settle-{}-{}.yaml",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let writer = ConfigWriter::new(path.clone());
        let mut seed = Config::default();
        seed.add_provider(
            ProviderName::openai(),
            agent::config::schema::ProviderConfig::default(),
        );
        let mut global = Arc::new(seed.clone());
        let mut cfg = Arc::new(seed);
        apply_mcp_config_change(&mut cfg, &mut global, &writer, |config| {
            config.claim_key_mark(&ProviderName::openai());
        });
        assert_eq!(
            global.changed_this_session,
            agent::config::schema::SessionChanges::default()
        );
        assert_eq!(
            cfg.changed_this_session,
            agent::config::schema::SessionChanges::default()
        );
        drop(writer);
        std::fs::remove_file(path).ok();
    }
}
