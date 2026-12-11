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
        let rows = rows(&found, &book, &SecretEnv::default());
        assert_eq!(rows[0].value_text(), "key missing: Search API key");
        assert!(plugin_servers(&Config::default(), &[]).is_empty());
    }

    /// A store that leaves the OS keyring alone by choice (`key_store: env`).
    struct KeyringOff;

    impl agent::credentials::CredentialStore for KeyringOff {
        fn get(
            &self,
            _account: &str,
        ) -> Result<Option<agent::credentials::SecretString>, agent::credentials::CredentialError>
        {
            Err(agent::credentials::CredentialError::Off("off".to_string()))
        }

        fn set(
            &self,
            account: &str,
            _secret: &agent::credentials::SecretString,
        ) -> Result<(), agent::credentials::CredentialError> {
            self.get(account).map(|_| ())
        }

        fn delete(&self, account: &str) -> Result<(), agent::credentials::CredentialError> {
            self.get(account).map(|_| ())
        }

        fn is_available(&self) -> bool {
            false
        }

        fn off_because(&self) -> Option<&str> {
            Some("key_store: env")
        }
    }

    /// Where the keyring is off by choice, a key is a fact the cursor stops on
    /// and `enter` edits nothing of: where it comes from and whether it is
    /// set, in the words the other frontends share, and no masked field.
    #[test]
    fn a_key_read_from_the_environment_is_a_row_with_nothing_to_type() {
        let declared = ServerSecrets::of_plugin(
            "lulu-brave",
            "lulu-brave",
            [agent::capabilities_core::SecretFromStore {
                env: "BRAVE_API_KEY".to_string(),
                label: "Brave Search API key".to_string(),
                url: Some("https://api-dashboard.search.brave.com".to_string()),
                optional: false,
            }],
        )
        .unwrap();
        let book = KeyBook::inline(Arc::new(KeyringOff));
        let env = SecretEnv::from_value(&serde_json::json!({
            "lulu-brave/lulu-brave": {"BRAVE_API_KEY": "WORK_BRAVE"}
        }));
        for (exported, words, failing) in [
            (
                false,
                "From $WORK_BRAVE · not set — export it before starting lulu",
                true,
            ),
            (true, "From $WORK_BRAVE · set", false),
        ] {
            let keys = agent::server_keys::key_rows_in(
                std::slice::from_ref(&declared),
                &book,
                &env,
                &|name| exported && name == "WORK_BRAVE",
            );
            let key = row(&keys[0]);
            assert_eq!(key.label, "Brave Search API key");
            assert_eq!(key.value_words(), words);
            assert!(key.fixed && !key.secret, "nothing to type or mask");
            assert_eq!(key.failed, failing);
            assert_eq!(key.detail, "Get a key at api-dashboard.search.brave.com");
        }
    }
}
