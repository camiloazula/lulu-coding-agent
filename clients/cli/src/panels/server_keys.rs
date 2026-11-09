//! The keys an MCP server is owed, as sheet rows (`agent::server_keys` is the
//! row model and the one write; this draws them with the sensitive-field
//! widget: a masked edit that starts empty, `enter` saves, `esc` leaves, an
//! empty `enter` forgets the entry).

use std::path::PathBuf;

use agent::capabilities_core::ServerSecrets;
use agent::server_keys::{find_row, key_rows, KeyBook, KeyRow};
use agent::Config;
use lulu_sdk::capabilities::plugins::sheet;

use super::sheet::Row;
use super::PanelAction;
use crate::format::Unset;

/// A key as a row: its label on the left, the note `/status` prints on the
/// right (`key set: Tavily API key`), the address to get it at as the detail
/// line, in `err` while the server cannot be called without it. Editing is
/// masked and starts empty, so the key is never on screen.
pub(crate) fn row(key: &KeyRow) -> Row {
    let row = Row::value(
        &key.id(),
        key.label(),
        Some(&key.value_text()),
        Unset::NotSet,
    )
    .secret()
    .undeletable();
    let row = if key.blocks_calls() {
        row.failing()
    } else if key.is_set() {
        row
    } else {
        row.quiet()
    };
    match key.hint() {
        Some(hint) => row.detail(&hint),
        None => row,
    }
}

/// What the key rows of `declared` read as in `book`.
pub(crate) fn rows(declared: &[ServerSecrets], book: &KeyBook) -> Vec<KeyRow> {
    key_rows(declared, book)
}

/// `enter` on the key row `row_id` with `typed` in the editor: the one shared
/// edit. A row the declared servers do not hold (the sheet changed under the
/// editor) does nothing.
pub(crate) fn edit(
    declared: &[ServerSecrets],
    book: &KeyBook,
    row_id: &str,
    typed: &str,
) -> PanelAction {
    let keys = key_rows(declared, book);
    match find_row(&keys, row_id) {
        Some(key) => PanelAction::ServerKey(book.edit(key, typed)),
        None => PanelAction::None,
    }
}

/// The keys every plugin's servers are owed, for a session in
/// `workspace_dirs`: scanned from the plugin folders, so a sheet takes it
/// once when it opens.
pub(crate) fn plugin_servers(cfg: &Config, workspace_dirs: &[PathBuf]) -> Vec<ServerSecrets> {
    // A unit test never reads the developer's Lulu home: it reads the scratch
    // one every plugins test shares.
    #[cfg(test)]
    super::plugins::testing::fixtures::scratch_home();
    let mut servers: Vec<ServerSecrets> = Vec::new();
    for secrets in sheet::entries(cfg, workspace_dirs)
        .into_iter()
        .flat_map(|entry| entry.secrets)
    {
        if !servers.iter().any(|held| held.server == secrets.server) {
            servers.push(secrets);
        }
    }
    servers
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use agent::credentials::MemoryStore;
    use agent::Config;

    use super::*;

    /// The servers a session's plugins bundle that are owed keys come from the
    /// plugin folders, once each, with the plugin that declares them: what
    /// Settings › Integrations › MCP servers lists after the configured ones.
    #[test]
    fn a_project_plugins_keyed_server_is_found_in_its_folder() {
        let workspace = tempfile::tempdir().unwrap();
        let dir = workspace.path().join(".lulu/plugins/keyed-plugin");
        std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
        let schema = "https://agent-plugins.org/schemas/1.0.0";
        std::fs::write(
            dir.join("plugin.json"),
            format!(r#"{{"$schema":"{schema}/plugin.schema.json","name":"keyed-plugin"}}"#),
        )
        .unwrap();
        std::fs::write(
            dir.join("mcp.json"),
            format!(
                r#"{{"$schema":"{schema}/mcp.schema.json","mcpServers":{{
                    "local":{{"type":"stdio","command":"server"}},
                    "plain":{{"type":"stdio","command":"other"}}}}}}"#
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join("dev.lulu/hooks.json"),
            r#"{"protocol":1,"secrets":[{"server":"local","env":"SEARCH_API_KEY",
                "label":"Search API key","url":"https://example.com/keys"}]}"#,
        )
        .unwrap();
        let found = plugin_servers(&Config::default(), &[workspace.path().to_path_buf()]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].server, "keyed-plugin/local");
        assert_eq!(found[0].plugin.as_deref(), Some("keyed-plugin"));
        let book = KeyBook::inline(Arc::new(MemoryStore::new()));
        let rows = rows(&found, &book);
        assert_eq!(rows[0].value_text(), "key missing: Search API key");
        assert!(plugin_servers(&Config::default(), &[]).is_empty());
    }
}
