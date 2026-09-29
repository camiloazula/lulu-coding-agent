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
        "Authorization=••••••••, X-Client=lulu"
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
        parse_map_preserving_redacted("Authorization=••••••••, X-Client=lulu", Some(&existing));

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

/// A server's status as the list shows it: an `error:` status is a failing
/// `error` link whose detail line is the error; a connected one names its
/// implementation; a server with no status yet is not loaded.
#[test]
fn a_servers_status_becomes_its_link() {
    let status = |status: &str, connected: bool| capability_mcp::McpServerStatus {
        id: "github".to_string(),
        transport: "stdio",
        trusted: true,
        connected,
        protocol_version: None,
        implementation: connected.then(|| "github-mcp 1.2".to_string()),
        status: status.to_string(),
    };
    let cfg = Config::default();
    let row = server_row(
        "github",
        Some(&status("error: spawn npx: not found", false)),
        &cfg,
    );
    assert_eq!(row.id, "server:github");
    assert!(row.failed);
    assert_eq!(
        row.kind,
        crate::panels::sheet::RowKind::Link {
            value: "error".to_string()
        }
    );
    assert_eq!(row.detail, "error: spawn npx: not found");
    assert_eq!(row.description, "stdio · trusted");

    let row = server_row("github", Some(&status("ready", true)), &cfg);
    assert!(!row.failed);
    assert_eq!(
        row.kind,
        crate::panels::sheet::RowKind::Link {
            value: "connected".to_string()
        }
    );
    assert_eq!(row.detail, "github-mcp 1.2");

    let row = server_row("github", None, &cfg);
    assert!(!row.failed);
    assert_eq!(
        row.kind,
        crate::panels::sheet::RowKind::Link {
            value: "not loaded".to_string()
        }
    );
}
