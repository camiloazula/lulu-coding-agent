use super::*;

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
