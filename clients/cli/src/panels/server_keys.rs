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
    // A unit test never reads the developer's Lulu home: the tests that show
    // plugin servers hand them to the sheet themselves.
    if cfg!(test) {
        return Vec::new();
    }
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
