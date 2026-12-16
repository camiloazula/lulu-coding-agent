//! A user's MCP server entry: what is usable, defaults, refusals, and a debug with no secret.

use serde_json::{json, Value};

use super::{
    mcp_user_server_usable, read_mcp_user_server, McpUserServer, DEFAULT_MCP_STARTUP_TIMEOUT_SECS,
    DEFAULT_MCP_TOOL_TIMEOUT_SECS,
};

fn stdio(extra: Value) -> Value {
    let mut entry = json!({"transport": "stdio", "command": "x"});
    entry
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    entry
}

fn http(extra: Value) -> Value {
    let mut entry = json!({"transport": "http", "url": "https://example.com/mcp"});
    entry
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    entry
}

#[test]
fn an_entry_with_a_transport_and_its_required_field_is_usable() {
    assert!(mcp_user_server_usable("fs", &stdio(json!({}))));
    assert!(mcp_user_server_usable("remote", &http(json!({}))));
}

#[test]
fn an_entry_that_gives_no_timeout_gets_the_defaults() {
    let Ok(McpUserServer::Stdio {
        startup_timeout_secs,
        tool_timeout_secs,
        ..
    }) = read_mcp_user_server(&stdio(json!({})))
    else {
        panic!("a stdio entry");
    };
    assert_eq!(startup_timeout_secs, DEFAULT_MCP_STARTUP_TIMEOUT_SECS);
    assert_eq!(tool_timeout_secs, DEFAULT_MCP_TOOL_TIMEOUT_SECS);
    let Ok(McpUserServer::Http {
        startup_timeout_secs,
        tool_timeout_secs,
        ..
    }) = read_mcp_user_server(&http(json!({"tool_timeout_secs": 5})))
    else {
        panic!("an http entry");
    };
    assert_eq!(startup_timeout_secs, DEFAULT_MCP_STARTUP_TIMEOUT_SECS);
    assert_eq!(tool_timeout_secs, 5);
}

#[test]
fn an_entry_the_capability_cannot_read_is_not() {
    let no_transport = json!({"command": "x"});
    assert!(read_mcp_user_server(&no_transport).is_err());
    assert!(!mcp_user_server_usable("fs", &no_transport));
    assert!(read_mcp_user_server(&json!({"transport": "stdio"})).is_err());
    assert!(read_mcp_user_server(&json!({"transport": "ssh", "command": "x"})).is_err());
    assert!(read_mcp_user_server(&json!({"transport": "http", "url": 3})).is_err());
    assert!(read_mcp_user_server(&json!("stdio")).is_err());
}

/// Each optional field of a shape, given a value of the wrong type, makes
/// the entry unreadable (a missing field is the default; a wrong one is not
/// ignored).
#[test]
fn a_field_of_the_wrong_type_is_refused_for_every_optional_field() {
    let wrong = json!({"a": 1});
    for field in [
        "args",
        "env",
        "env_from",
        "secrets",
        "cwd",
        "trusted",
        "startup_timeout_secs",
        "tool_timeout_secs",
    ] {
        let entry = stdio(json!({ field: wrong.clone() }));
        assert!(read_mcp_user_server(&entry).is_err(), "stdio {field}");
    }
    for field in [
        "bearer_token",
        "bearer_token_env",
        "headers",
        "headers_from",
        "trusted",
        "startup_timeout_secs",
        "tool_timeout_secs",
    ] {
        let entry = http(json!({ field: wrong.clone() }));
        assert!(read_mcp_user_server(&entry).is_err(), "http {field}");
    }
    // A negative or fractional timeout is no `u64`; a `null` timeout is no
    // number either, while a `null` optional is the field left out.
    assert!(read_mcp_user_server(&stdio(json!({"tool_timeout_secs": -1}))).is_err());
    assert!(read_mcp_user_server(&stdio(json!({"startup_timeout_secs": null}))).is_err());
    assert!(read_mcp_user_server(&stdio(json!({"cwd": null}))).is_ok());
    assert!(read_mcp_user_server(&http(json!({"bearer_token": null}))).is_ok());
}

#[test]
fn a_secret_that_breaks_a_rule_is_a_problem() {
    let entry = |secrets: Value, env: Value| stdio(json!({"secrets": secrets, "env": env}));
    let good = json!([{"env": "TAVILY_API_KEY", "label": "Tavily API key"}]);
    assert!(read_mcp_user_server(&entry(good.clone(), json!({}))).is_ok());
    assert!(
        read_mcp_user_server(&entry(good, json!({"TAVILY_API_KEY": "x"})))
            .is_err_and(|why| why.to_string().contains("also set in env"))
    );
    let twice = json!([
        {"env": "A_KEY", "label": "A"},
        {"env": "A_KEY", "label": "A"}
    ]);
    assert!(read_mcp_user_server(&entry(twice, json!({})))
        .is_err_and(|why| why.to_string().contains("declared twice")));
    let shaped = json!([{"env": "lower", "label": "A"}]);
    assert!(read_mcp_user_server(&entry(shaped, json!({}))).is_err());
}

#[test]
fn a_name_that_cannot_be_a_part_of_a_tools_name_is_not_usable() {
    let entry = stdio(json!({}));
    for name in ["acme_", "_acme", "acme.", "a__b", ""] {
        assert!(!mcp_user_server_usable(name, &entry), "{name:?}");
    }
    assert!(mcp_user_server_usable("acme-2", &entry));
}

/// A server in a log line or a failed assertion says its names and never
/// its values: no bearer token, no header's value, no `env` value.
#[test]
fn debug_never_prints_a_token_a_header_value_or_an_env_value() {
    let remote = read_mcp_user_server(&http(json!({
        "bearer_token": "tok-SECRET-1",
        "headers": {"X-Api-Key": "hdr-SECRET-2"},
        "headers_from": {"X-Other": "OTHER_VAR"},
    })))
    .unwrap();
    let local = read_mcp_user_server(&stdio(json!({
        "env": {"API_KEY": "env-SECRET-3"},
        "env_from": {"FROM_ENV": "HOST_VAR"},
    })))
    .unwrap();
    let shown = format!("{remote:?} {remote:#?} {local:?} {local:#?}");
    for secret in ["tok-SECRET-1", "hdr-SECRET-2", "env-SECRET-3"] {
        assert!(!shown.contains(secret), "{secret} in {shown}");
    }
    for kept in [
        "Http",
        "Stdio",
        "https://example.com/mcp",
        "X-Api-Key",
        "API_KEY",
        "[redacted]",
        "HOST_VAR",
        "OTHER_VAR",
    ] {
        assert!(shown.contains(kept), "{kept} missing from {shown}");
    }
    // No token is no `[redacted]` claim: the absence shows.
    let bare = read_mcp_user_server(&http(json!({}))).unwrap();
    assert!(format!("{bare:?}").contains("bearer_token: None"));
}
