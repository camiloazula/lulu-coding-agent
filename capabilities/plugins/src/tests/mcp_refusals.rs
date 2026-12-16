//! What `mcp.json` refuses, field by field: one manifest wrong in one place
//! each, and the whole sentence the plugin's row shows for it.

use super::*;

/// The messages of the MCP findings of plugin `p` whose `mcp.json` is `text`.
fn mcp_findings(text: &str) -> Vec<(Rung, String)> {
    let fixture = Fx::new();
    let dir = fixture.plugin(Scope::Global, "p");
    write(&dir, "bin/real", "x");
    symlink(&dir.join("bin/real"), &dir.join("bin/linked"));
    write(&dir, "mcp.json", text);
    let found = fixture.discover();
    loaded(&found, Scope::Global, "p")
        .findings
        .iter()
        .filter(|finding| finding.component == Component::Mcp)
        .map(|finding| (finding.rung, finding.message.clone()))
        .collect()
}

/// The one line `mcp.json` holding only the server `name`, `entry`, reports.
fn skipped(name: &str, entry: &Value) -> String {
    let text = json!({ "$schema": MCP_SCHEMA_ID, "mcpServers": { name: entry } }).to_string();
    match mcp_findings(&text).as_slice() {
        [(Rung::Skipped, message)] => message.clone(),
        other => panic!("{name}: {entry}: {other:?}"),
    }
}

#[test]
fn an_mcp_json_that_cannot_be_read_turns_mcp_off_in_these_words() {
    let not_json = serde_json::from_str::<Value>("{").unwrap_err();
    let cases = [
        ("{".to_owned(), format!("mcp.json is not valid JSON: {not_json}")),
        ("[]".to_owned(), "mcp.json is not a JSON object".to_owned()),
        (
            json!({"$schema": MCP_SCHEMA_ID, "mcpServers": {}, "extra": 1}).to_string(),
            "mcp.json has a field the 1.0.0 MCP schema does not allow (extra): MCP is off for this plugin"
                .to_owned(),
        ),
        (
            json!({"$schema": "x", "mcpServers": {}}).to_string(),
            format!(
                "mcp.json $schema is not the Agent Plugins 1.0.0 MCP schema ({MCP_SCHEMA_ID}): MCP is off for this plugin"
            ),
        ),
        (
            json!({"mcpServers": {}}).to_string(),
            "mcp.json has no $schema: MCP is off for this plugin".to_owned(),
        ),
        (
            json!({"$schema": MCP_SCHEMA_ID}).to_string(),
            "mcp.json has no mcpServers object".to_owned(),
        ),
    ];
    for (text, says) in cases {
        assert_eq!(mcp_findings(&text), [(Rung::TypeInvalid, says)], "{text}");
    }
}

#[test]
fn a_server_name_mcp_refuses_is_reported_in_these_words() {
    let too_long = "b".repeat(65);
    let shown = "b".repeat(64);
    let entry = json!({"type": "stdio", "command": "npx"});
    let cases = [
        ("", "server \"\": the name is empty".to_owned()),
        (
            "a\u{7}b",
            "server \"a\\u{7}b\": the name holds a control character".to_owned(),
        ),
        (
            too_long.as_str(),
            format!("server {shown:?}: the name is empty or longer than 64 characters"),
        ),
        (
            "a.b",
            "server \"a.b\": the name has a character other than letters, digits, `-` and `_`"
                .to_owned(),
        ),
        (
            "x_",
            "server \"x_\": the name must start and end with a letter or digit".to_owned(),
        ),
        (
            "a__b",
            "server \"a__b\": the name holds `__`, which separates the parts of a tool's name"
                .to_owned(),
        ),
    ];
    for (name, says) in cases {
        assert_eq!(skipped(name, &entry), says, "{name:?}");
    }
}

/// Each entry, under the name `s`, and the reason its line gives.
fn assert_skipped<const N: usize>(cases: [(Value, String); N]) {
    for (entry, why) in cases {
        assert_eq!(
            skipped("s", &entry),
            format!("server \"s\": {why}"),
            "{entry}"
        );
    }
}

#[test]
fn a_server_entry_mcp_refuses_is_reported_in_these_words() {
    assert_skipped([
        (json!(1), "the entry is not an object".to_owned()),
        (
            json!({}),
            "it has no type (stdio, streamable-http or sse)".to_owned(),
        ),
        (
            json!({"type": 5}),
            "it has no type (stdio, streamable-http or sse)".to_owned(),
        ),
        (
            json!({"type": "stdio", "command": "npx", "url": "https://x.test"}),
            "the field \"url\" is not allowed here".to_owned(),
        ),
        (
            json!({"type": "streamable-http", "url": "https://x.test", "command": "npx"}),
            "the field \"command\" is not allowed here".to_owned(),
        ),
        (
            json!({"type": "sse", "url": "https://x.test", "command": "npx"}),
            "the field \"command\" is not allowed here".to_owned(),
        ),
        (
            json!({"type": "sse", "url": "https://x.test"}),
            "type sse is not supported (lulu runs stdio and streamable-http)".to_owned(),
        ),
        (
            json!({"type": "ws"}),
            "type \"ws\" is not stdio, streamable-http or sse".to_owned(),
        ),
    ]);
}

#[test]
fn a_stdio_server_mcp_refuses_is_reported_in_these_words() {
    assert_skipped([
        (json!({"type": "stdio", "command": ""}), "command is empty".to_owned()),
        (json!({"type": "stdio", "command": 5}), "command is not a string".to_owned()),
        (json!({"type": "stdio"}), "it has no command".to_owned()),
        (
            json!({"type": "stdio", "command": "ok --flag"}),
            "command holds a space: it is one program, never a shell string".to_owned(),
        ),
        (json!({"type": "stdio", "command": "./"}), "command names no program".to_owned()),
        (
            json!({"type": "stdio", "command": "./../x"}),
            "command \"./../x\" resolves outside the plugin".to_owned(),
        ),
        (
            json!({"type": "stdio", "command": ".//etc/x"}),
            "command \".//etc/x\" resolves outside the plugin".to_owned(),
        ),
        (
            json!({"type": "stdio", "command": "/usr/bin/env"}),
            "command \"/usr/bin/env\" is neither a bare name nor a ./-relative path".to_owned(),
        ),
        (
            json!({"type": "stdio", "command": "."}),
            "command \".\" is neither a bare name nor a ./-relative path".to_owned(),
        ),
        // stdio: the arguments and the environment.
        (
            json!({"type": "stdio", "command": "npx", "args": 5}),
            "args is not a list of strings".to_owned(),
        ),
        (
            json!({"type": "stdio", "command": "npx", "args": [1]}),
            "args is not a list of strings".to_owned(),
        ),
        (
            json!({"type": "stdio", "command": "npx", "env": []}),
            "env is not an object of strings".to_owned(),
        ),
        (
            json!({"type": "stdio", "command": "npx", "env": {"A": 1}}),
            "env \"A\" is not a string".to_owned(),
        ),
        (
            json!({"type": "stdio", "command": "npx", "env": {"PLUGIN_ROOT": "x"}}),
            "env names PLUGIN_ROOT: lulu sets it, and a plugin may not".to_owned(),
        ),
        (
            json!({"type": "stdio", "command": "npx", "env": {"LD_PRELOAD": "x"}}),
            "env names LD_PRELOAD: a variable that loads code or speaks to lulu, which a plugin may not set"
                .to_owned(),
        ),
        // stdio: the working folder.
        (
            json!({"type": "stdio", "command": "npx", "cwd": 5}),
            "cwd is not a string".to_owned(),
        ),
        (
            json!({"type": "stdio", "command": "npx", "cwd": "/tmp"}),
            "cwd \"/tmp\" is not ./-relative or rooted at ${PLUGIN_ROOT} or ${PLUGIN_DATA}"
                .to_owned(),
        ),
        (
            json!({"type": "stdio", "command": "npx", "cwd": "${PLUGIN_DATA}x"}),
            "cwd \"${PLUGIN_DATA}x\" is not ./-relative or rooted at ${PLUGIN_ROOT} or ${PLUGIN_DATA}"
                .to_owned(),
        ),
        (
            json!({"type": "stdio", "command": "npx", "cwd": "./.."}),
            "cwd \"./..\" resolves outside the plugin".to_owned(),
        ),
        (
            json!({"type": "stdio", "command": "npx", "cwd": "${PLUGIN_ROOT}/.."}),
            "cwd \"${PLUGIN_ROOT}/..\" resolves outside the plugin".to_owned(),
        ),
    ]);
}

#[test]
fn a_streamable_http_server_mcp_refuses_is_reported_in_these_words() {
    let relative = url::Url::parse("/mcp").unwrap_err();
    assert_skipped([
        (
            json!({"type": "streamable-http", "url": ""}),
            "url is empty".to_owned(),
        ),
        (
            json!({"type": "streamable-http", "url": 5}),
            "url is not a string".to_owned(),
        ),
        (
            json!({"type": "streamable-http"}),
            "it has no url".to_owned(),
        ),
        (
            json!({"type": "streamable-http", "url": "/mcp"}),
            format!("url is not absolute: {relative}"),
        ),
        (
            json!({"type": "streamable-http", "url": "https://u:p@example.com/mcp"}),
            "url holds a user name or password".to_owned(),
        ),
        (
            json!({"type": "streamable-http", "url": "https://example.com/mcp#x"}),
            "url holds a fragment".to_owned(),
        ),
        (
            json!({"type": "streamable-http", "url": "mailto:a@example.com"}),
            "url has no host".to_owned(),
        ),
        (
            json!({"type": "streamable-http", "url": "http://example.com/mcp"}),
            "url is http: only a loopback address may skip https".to_owned(),
        ),
        (
            json!({"type": "streamable-http", "url": "ftp://example.com/mcp"}),
            "url scheme \"ftp\" is not http or https".to_owned(),
        ),
        (
            json!({"type": "streamable-http", "url": "https://example.com/mcp", "headers": 5}),
            "headers is not an object of strings".to_owned(),
        ),
        (
            json!({"type": "streamable-http", "url": "https://example.com/mcp",
                   "headers": {"X-A": 1}}),
            "headers \"X-A\" is not a string".to_owned(),
        ),
        (
            json!({"type": "streamable-http", "url": "https://example.com/mcp",
                   "headers": {"X-A": "1", "x-a": "2"}}),
            "header \"x-a\" is named twice with different case".to_owned(),
        ),
    ]);
}

#[cfg(unix)]
#[test]
fn a_command_through_a_link_is_reported_in_these_words() {
    assert_eq!(
        skipped("s", &json!({"type": "stdio", "command": "./bin/linked"})),
        "server \"s\": command \"./bin/linked\" goes through a symbolic link, and lulu follows none in a plugin"
    );
}
