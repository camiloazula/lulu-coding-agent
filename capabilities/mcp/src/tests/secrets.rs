//! A server the user configured with `secrets` gets each value from the
//! credential store as it spawns, through the real stdio transport; a missing
//! one refuses the server's tool calls before they reach it.

use std::sync::Arc;

use capabilities_core::{Capability, CapabilityContext, Lifecycle};
use config::credentials::{CredentialStore, MemoryStore, SecretString};
use serde_json::{json, Value};

use super::{fixture_config, scratch_folder, wait_for_refresh, FIXTURE_TOOL};
use crate::manager::configure_mcp_state;
use crate::server_config::parse_server_configs;
use crate::McpCapability;

pub(super) const ACCOUNT: &str = "mcp:fixture:FIXTURE_TOKEN";

/// The fixture server with `secrets` (and any other fields) added.
pub(super) fn keyed_config(extra: &Value) -> config::Config {
    let mut value = serde_json::to_value(fixture_config()).unwrap();
    let server = &mut value["capabilities"]["mcp"]["configurations"]["servers"]["fixture"];
    for (key, field) in extra.as_object().unwrap() {
        server[key] = field.clone();
    }
    serde_json::from_value(value).unwrap()
}

pub(super) fn token_secret() -> Value {
    json!([{"env": "FIXTURE_TOKEN", "label": "Fixture token", "url": "https://example.com/keys"}])
}

pub(super) async fn capability_with(
    store: Arc<dyn CredentialStore>,
    cfg: &config::Config,
) -> McpCapability {
    capability_in(store, cfg, None, None).await
}

/// [`capability_with`] where lulu's environment is `environment` (the
/// process's own when `None`) and `plugins` add servers.
pub(super) async fn capability_in(
    store: Arc<dyn CredentialStore>,
    cfg: &config::Config,
    environment: Option<crate::secrets::Environment>,
    plugins: Option<Arc<dyn capabilities_core::PluginMcpServers>>,
) -> McpCapability {
    let capability = McpCapability::default();
    let folder = scratch_folder("secrets");
    capability.manager.set_workspace_dirs(Arc::from([folder]));
    capability.manager.keys.set_store(Some(store));
    if let Some(environment) = environment {
        capability.manager.keys.set_environment(environment);
    }
    capability.manager.set_plugin_servers(plugins);
    configure_mcp_state(
        cfg,
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    wait_for_refresh(&capability.state).await;
    capability
}

pub(super) async fn echo(capability: &McpCapability, message: &str) -> Result<String, String> {
    let tools = capability.tools();
    let call_tool = tools
        .iter()
        .find(|tool| tool.def.name == "mcp_call_tool")
        .unwrap();
    (call_tool.handler)(
        CapabilityContext::detached(),
        json!({"server": "fixture", "tool": FIXTURE_TOOL, "arguments": {"message": message}}),
    )
    .await
}

/// The value kept under `mcp:fixture:FIXTURE_TOKEN` reaches the server in
/// `FIXTURE_TOKEN`; `/status` says the key is set, and never the value.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_user_server_with_secrets_gets_the_value_from_the_store() {
    let store = Arc::new(MemoryStore::new());
    let value = "fixture-token-0123456789";
    store
        .set(ACCOUNT, &SecretString::from(value.to_owned()))
        .unwrap();
    let capability =
        capability_with(store, &keyed_config(&json!({"secrets": token_secret()}))).await;

    let said = echo(&capability, "env:FIXTURE_TOKEN").await.unwrap();
    assert!(said.contains(&format!("FIXTURE_TOKEN={value}")), "{said}");
    let statuses = capability.server_statuses();
    assert_eq!(statuses[0].keys, ["key set: Fixture token"]);
    let rows = capability.status_rows(&CapabilityContext::detached());
    assert_eq!(
        rows.len(),
        1,
        "a user server that declares a secret has a row"
    );
    assert_eq!(rows[0].field, "mcp fixture");
    assert_eq!(rows[0].value, "stdio · ok · key set: Fixture token");
    assert!(!format!("{statuses:?}{rows:?}").contains(value));
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// With nothing kept, the server still starts and lists its tools; its row
/// says the key is missing, and a call is refused with the label and where to
/// set it, before it reaches the server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_user_server_whose_key_is_missing_refuses_its_calls() {
    let capability = capability_with(
        Arc::new(MemoryStore::new()),
        &keyed_config(&json!({"secrets": token_secret()})),
    )
    .await;
    assert_eq!(capability.server_statuses()[0].status, "ok");
    assert_eq!(
        capability.server_statuses()[0].keys,
        ["key missing: Fixture token"]
    );
    let refused = echo(&capability, "env:FIXTURE_TOKEN").await.unwrap_err();
    assert_eq!(
        refused,
        "Fixture token is not set, so lulu did not call `echo` on the MCP server `fixture`: \
         set it in Settings › Integrations › fixture, or run \
         `lulu keys set \"mcp:fixture:FIXTURE_TOKEN\"` (get the Fixture token at \
         https://example.com/keys)."
    );
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// What a test connection found never stands for the running server: with
/// the key set after the server started without it, a test connection (which
/// spawns a server of its own, with the key) does not let the next call
/// through to the running server that lacks it. The call starts the server
/// again with the key instead, and the row follows the running server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_test_connection_never_lets_a_call_reach_a_server_started_without_its_key() {
    let store = Arc::new(MemoryStore::new());
    let cfg = keyed_config(&json!({"secrets": token_secret()}));
    let capability = capability_with(store.clone(), &cfg).await;
    assert!(echo(&capability, "env:FIXTURE_TOKEN").await.is_err());

    let value = "fixture-token-after-0123456789";
    store
        .set(ACCOUNT, &SecretString::from(value.to_owned()))
        .unwrap();
    capability.test_server(&cfg, "fixture").await.unwrap();
    assert_eq!(
        capability.server_statuses()[0].keys,
        ["key missing: Fixture token"],
        "the row is the running server's"
    );
    let said = echo(&capability, "env:FIXTURE_TOKEN").await.unwrap();
    assert!(said.contains(&format!("FIXTURE_TOKEN={value}")), "{said}");
    assert_eq!(
        capability.server_statuses()[0].keys,
        ["key set: Fixture token"]
    );
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A server whose key is missing gets no resource read and no prompt either:
/// either could reach the vendor with no key, as a tool call would.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_whose_key_is_missing_gets_no_resource_read_or_prompt() {
    let capability = capability_with(
        Arc::new(MemoryStore::new()),
        &keyed_config(&json!({"secrets": token_secret()})),
    )
    .await;
    let tools = capability.tools();
    for (tool, args) in [
        (
            "mcp_read_resource",
            json!({"server": "fixture", "uri": "file:///nothing"}),
        ),
        (
            "mcp_get_prompt",
            json!({"server": "fixture", "prompt": "anything"}),
        ),
    ] {
        let Some(found) = tools.iter().find(|candidate| candidate.def.name == tool) else {
            panic!("no tool {tool}");
        };
        let refused = (found.handler)(CapabilityContext::detached(), args)
            .await
            .unwrap_err();
        assert!(
            refused.contains("Fixture token is not set"),
            "{tool}: {refused}"
        );
    }
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A store that cannot be read (no keyring) leaves the key missing, as an
/// empty one does: the server starts and says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_store_that_cannot_be_read_leaves_the_key_missing() {
    let capability = capability_with(
        Arc::new(MemoryStore::unavailable()),
        &keyed_config(&json!({"secrets": token_secret()})),
    )
    .await;
    assert_eq!(capability.server_statuses()[0].status, "ok");
    assert_eq!(
        capability.server_statuses()[0].keys,
        ["key missing: Fixture token"]
    );
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A `secrets` list the rules refuse, or one naming a variable the server's
/// literal `env` sets, makes the server's config invalid: it is not started
/// with a key it cannot be given.
#[test]
fn a_secrets_list_the_rules_refuse_drops_the_server() {
    for bad in [
        json!([{"env": "lower", "label": "Token"}]),
        json!([{"env": "PLUGIN_DATA", "label": "Token"}]),
        json!([{"env": "TOKEN", "label": "Token", "url": "http://example.com"}]),
        json!([{"env": "TOKEN", "label": "Token"}, {"env": "TOKEN", "label": "Again"}]),
        json!([{"env": "LULU_MCP_TEST_FIXTURE", "label": "Clash with env"}]),
        json!([{"env": "TOKEN", "label": "Token", "value": "sk-1"}]),
    ] {
        let servers = parse_server_configs(&keyed_config(&json!({"secrets": bad})));
        assert!(servers.is_empty(), "{bad}");
    }
    let good = parse_server_configs(&keyed_config(&json!({"secrets": token_secret()})));
    assert_eq!(good.len(), 1);
}

/// An HTTP server's `bearer_token_env` is answered by the store first: the
/// value kept for the server's variable, learned by the redaction engine.
#[tokio::test]
async fn a_bearer_token_variable_is_read_from_the_store_first() {
    let keys = crate::secrets::ServerKeys::default();
    let store = Arc::new(MemoryStore::new());
    let token = "gateway-token-9876543210";
    store
        .set(
            "mcp:gateway:GATEWAY_TOKEN",
            &SecretString::from(token.to_owned()),
        )
        .unwrap();
    keys.set_store(Some(store));
    let found = keys.value("gateway", "GATEWAY_TOKEN").await.0.unwrap();
    assert_eq!(
        config::credentials::ExposeSecret::expose_secret(&found),
        token
    );
    assert!(keys.value("gateway", "OTHER").await.0.is_none());
    let mut echoed = format!("401 for {token}");
    redaction::scrub_text(&mut echoed);
    assert_eq!(echoed, "401 for [redacted:stored_secret]");
}

pub(super) const FIRST: &str = "fixture-token-first-0123456789";
pub(super) const SECOND: &str = "fixture-token-second-9876543210";

pub(super) fn keep(store: &dyn CredentialStore, value: &str) {
    store
        .set(ACCOUNT, &SecretString::from(value.to_owned()))
        .unwrap();
}

/// The fixture server with `secrets`, adding a line to a file of its own
/// each time it starts: the config, and that file.
pub(super) fn counted_config(name: &str, secrets: &Value) -> (config::Config, std::path::PathBuf) {
    let starts = scratch_folder(&format!("starts-{name}")).join("starts");
    let _ = std::fs::remove_file(&starts);
    let cfg = keyed_config(&json!({
        "secrets": secrets,
        "env": {(super::FIXTURE_ENV): "1", (super::FIXTURE_STARTS_ENV): starts},
    }));
    (cfg, starts)
}

pub(super) fn starts(file: &std::path::Path) -> usize {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .count()
}

/// What the server holds in `FIXTURE_TOKEN`, from a call that reached it.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Token {
    Unset,
    First,
    Second,
    Other,
}

/// Ask the server for `FIXTURE_TOKEN`: what it holds, said as which of the
/// test values it is, so no value is ever printed.
pub(super) async fn token(capability: &McpCapability) -> Result<Token, String> {
    let said = echo(capability, "env:FIXTURE_TOKEN").await?;
    let reply: Value = serde_json::from_str(&said).unwrap();
    let mut texts = Vec::new();
    collect_texts(&reply, &mut texts);
    let Some(text) = texts
        .into_iter()
        .find_map(|text| text.strip_prefix("FIXTURE_TOKEN=").map(str::to_owned))
    else {
        return Ok(Token::Other);
    };
    Ok(match text.as_str() {
        "<unset>" => Token::Unset,
        FIRST => Token::First,
        SECOND => Token::Second,
        _ => Token::Other,
    })
}

pub(super) fn collect_texts(value: &Value, texts: &mut Vec<String>) {
    match value {
        Value::String(text) => texts.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| collect_texts(item, texts)),
        Value::Object(fields) => fields.values().for_each(|item| collect_texts(item, texts)),
        _ => {}
    }
}
