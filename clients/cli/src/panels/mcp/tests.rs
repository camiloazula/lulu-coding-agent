use super::*;
use crate::panels::sheet::SheetOwner;
use crossterm::event::{KeyCode, KeyEvent};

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
        source: None,
        keys: Vec::new(),
        aliases: Vec::new(),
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

/// A config holding an HTTP server with a bearer token in it.
fn gateway_config() -> Config {
    let mut cfg = Config::default();
    cfg.capabilities.insert(
        "mcp".to_string(),
        agent::config::schema::CapabilityEntry {
            enabled: true,
            configurations: [(
                "servers".to_string(),
                serde_json::json!({
                    "gateway": {
                        "transport": "http",
                        "url": "http://127.0.0.1:7341",
                        "bearer_token": "coco_secret",
                    },
                }),
            )]
            .into_iter()
            .collect(),
        },
    );
    cfg
}

/// The `gateway` form open, and the two copies of the config a key changes.
fn open_gateway() -> (McpSheet, Arc<Config>, Arc<Config>) {
    let cfg = Arc::new(gateway_config());
    let mut global = Arc::clone(&cfg);
    let mut session = Arc::clone(&cfg);
    let mut sheet = McpSheet::new(capability_mcp::register(), &cfg);
    sheet.sheet_mut().set_focus("server:gateway");
    key(&mut sheet, &mut session, &mut global, KeyCode::Enter);
    (sheet, session, global)
}

fn key(
    sheet: &mut McpSheet,
    cfg: &mut Arc<Config>,
    global: &mut Arc<Config>,
    code: KeyCode,
) -> PanelAction {
    let writer = ConfigWriter::test_sink();
    SheetOwner::handle_key(sheet, KeyEvent::from(code), cfg, global, &writer)
}

fn type_text(sheet: &mut McpSheet, cfg: &mut Arc<Config>, global: &mut Arc<Config>, text: &str) {
    for ch in text.chars() {
        key(sheet, cfg, global, KeyCode::Char(ch));
    }
}

/// The form of an HTTP server has the token before the variable, shows the
/// token as the mask, and never holds the token itself.
#[test]
fn an_http_servers_form_masks_its_bearer_token() {
    let (sheet, _, _) = open_gateway();
    let rows = sheet.sheet().rows();
    let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(
        &ids[3..8],
        ["primary", "token", "secondary", "map", "map-from"]
    );
    let token = &rows[4];
    assert_eq!(token.label, "Bearer token");
    assert!(token.secret);
    assert_eq!(
        token.kind,
        crate::panels::sheet::RowKind::Value {
            value: Some(mcp_config::REDACTED_VALUE.to_string()),
            unset: "not set".to_string()
        }
    );
    assert_eq!(rows[5].label, "Bearer token from env");
    assert!(!rows[5].secret);
    assert!(!format!("{rows:?}").contains("coco_secret"));
}

/// Editing the token starts empty (the stored token is never put on screen),
/// and enter saves what was typed; the mask `enter` leaves is not typed.
#[test]
fn a_bearer_token_is_edited_from_empty_and_saved() {
    let (mut sheet, mut cfg, mut global) = open_gateway();
    sheet.sheet_mut().set_focus("token");
    key(&mut sheet, &mut cfg, &mut global, KeyCode::Enter);
    type_text(&mut sheet, &mut cfg, &mut global, "coco_new");
    let action = key(&mut sheet, &mut cfg, &mut global, KeyCode::Enter);
    assert!(
        matches!(&action, PanelAction::McpReloadWithMessage(text) if text == "Saved MCP `bearer_token`."),
        "{action:?}"
    );
    assert_eq!(
        mcp_config::server_object(&global, "gateway").unwrap()["bearer_token"],
        serde_json::json!("coco_new")
    );
    let rows = sheet.sheet().rows();
    assert_eq!(
        rows[4].kind,
        crate::panels::sheet::RowKind::Value {
            value: Some(mcp_config::REDACTED_VALUE.to_string()),
            unset: "not set".to_string()
        }
    );
}

/// A token typed into the variable field is refused, with the words that
/// point at the Bearer token field, and the saved variable is left alone.
#[test]
fn a_token_typed_into_the_env_field_is_refused() {
    let (mut sheet, mut cfg, mut global) = open_gateway();
    sheet.sheet_mut().set_focus("secondary");
    key(&mut sheet, &mut cfg, &mut global, KeyCode::Enter);
    type_text(&mut sheet, &mut cfg, &mut global, "coco-abc123");
    let action = key(&mut sheet, &mut cfg, &mut global, KeyCode::Enter);
    assert!(
        matches!(&action, PanelAction::Message(text)
            if text == mcp_config::NOT_A_VARIABLE && text.contains("Bearer token")),
        "{action:?}"
    );
    assert!(!mcp_config::server_object(&global, "gateway")
        .unwrap()
        .contains_key("bearer_token_env"));
}

/// An unset variable reaches the list as the server's error, in the words
/// the capability gave.
#[test]
fn an_unset_bearer_token_env_var_is_the_servers_error() {
    let status = capability_mcp::McpServerStatus {
        id: "gateway".to_string(),
        transport: "http",
        trusted: false,
        connected: false,
        protocol_version: None,
        implementation: None,
        status: "error: bearer token env `COCO_TOKEN` is not set".to_string(),
        source: None,
        keys: Vec::new(),
        aliases: Vec::new(),
    };
    let row = server_row("gateway", Some(&status), &gateway_config());
    assert!(row.failed);
    assert_eq!(
        row.detail,
        "error: bearer token env `COCO_TOKEN` is not set"
    );
}
