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
