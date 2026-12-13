//! The keys an MCP server is owed, as sheet rows (`agent::server_keys` is the
//! row model and the one write; this draws them with the sensitive-field
//! widget: a masked edit that starts empty, `enter` saves, `esc` leaves, an
//! empty `enter` forgets the entry).

use std::path::PathBuf;

use std::sync::Arc;

use agent::capabilities_core::{SecretEnv, ServerSecrets};
use agent::config_writer::{apply_config_change, ConfigWriter};
use agent::server_keys::{find_row, key_rows, KeyBook, KeyRow};
use agent::Config;
use lulu_sdk::capabilities::plugins::sheet;

use super::sheet::Row;
use super::PanelAction;
use crate::format::Unset;

/// The id prefix of the action that allows a plugin's key to be read from its
/// variable (`Use $BRAVE_API_KEY`), and the account after it.
const USE_ROW: &str = "use:";

/// The id prefix of the action that takes that allowance back.
const STOP_ROW: &str = "stop:";

/// A key as a row: its label on the left, the note `/status` prints on the
/// right (`key set: Tavily API key`), the address to get it at as the detail
/// line, in `err` while the server cannot be called without it. Editing is
/// masked and starts empty, so the key is never on screen.
pub(crate) fn row(key: &KeyRow) -> Row {
    // A key read from the environment has nothing to type: a fact that says
    // where it comes from and whether it is set (`From $BRAVE_API_KEY · set`),
    // which `enter` edits nothing of.
    if key.read_only() {
        let row = Row::value(
            &key.id(),
            key.label(),
            Some(&key.state_words()),
            Unset::NotSet,
        )
        .fixed()
        .undeletable();
        let row = if key.blocks_calls() {
            row.failing()
        } else if key.is_set() {
            row
        } else {
            row.quiet()
        };
        return match key.hint() {
            Some(hint) => row.detail(&hint),
            None => row,
        };
    }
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

/// The actions that go with a key's row where the keyring is off: `Use
/// $VAR` for a plugin's key that is not read until the person allows it, and
/// `Stop using $VAR` for one they allowed. None for any other key. The person
/// choosing one is the consent; nothing else writes the mapping.
pub(crate) fn actions(key: &KeyRow) -> Vec<Row> {
    let account = &key.account;
    if let Some(label) = key.use_label() {
        return vec![
            Row::action(&format!("{USE_ROW}{account}"), &format!("  {label}"), false)
                .describe(&format!(
                    "Let {} read {} from lulu's environment",
                    key.server,
                    key.label()
                ))
                .undeletable(),
        ];
    }
    match key.stop_label() {
        Some(label) => vec![Row::action(
            &format!("{STOP_ROW}{account}"),
            &format!("  {label}"),
            false,
        )
        .describe("Stop reading it from lulu's environment")
        .undeletable()],
        None => Vec::new(),
    }
}

/// Whether `row_id` is one of [`actions`]'s ids.
pub(crate) fn is_action(row_id: &str) -> bool {
    row_id.starts_with(USE_ROW) || row_id.starts_with(STOP_ROW)
}

/// Run the action `row_id` names on the key of `declared` it is for: write
/// the mapping to (or take it from) the user's own config. What was done, in
/// words; `None` when the action names no key the servers hold.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn run_action(
    declared: &[ServerSecrets],
    book: &KeyBook,
    env: &SecretEnv,
    row_id: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Option<String> {
    let (allow, account) = match (row_id.strip_prefix(USE_ROW), row_id.strip_prefix(STOP_ROW)) {
        (Some(account), _) => (true, account),
        (_, Some(account)) => (false, account),
        _ => return None,
    };
    let keys = key_rows(declared, book, env);
    let key = keys.iter().find(|key| key.account == account)?;
    if allow && key.awaiting().is_none() || !allow && !key.can_stop_using() {
        return None;
    }
    let said = if allow {
        key.allowed_words()
    } else {
        key.stopped_words()
    };
    apply_config_change(cfg, global_cfg, writer, |c| {
        if allow {
            key.allow(c);
        } else {
            key.stop_using(c);
        }
    });
    Some(said)
}

/// What the key rows of `declared` read as in `book`.
pub(crate) fn rows(declared: &[ServerSecrets], book: &KeyBook, env: &SecretEnv) -> Vec<KeyRow> {
    key_rows(declared, book, env)
}

/// `enter` on the key row `row_id` with `typed` in the editor: the one shared
/// edit. A row the declared servers do not hold (the sheet changed under the
/// editor) does nothing.
pub(crate) fn edit(
    declared: &[ServerSecrets],
    book: &KeyBook,
    env: &SecretEnv,
    row_id: &str,
    typed: &str,
) -> PanelAction {
    let keys = key_rows(declared, book, env);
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
mod tests;
