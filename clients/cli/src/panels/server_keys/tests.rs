//! A server's key rows: a project plugin's server, and a key read from the environment.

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
    ) -> Result<Option<agent::credentials::SecretString>, agent::credentials::CredentialError> {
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
