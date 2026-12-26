//! The Plugins sheet's tests, and the plugins the golden screen lists.

/// The plugins the tests and the golden screen list.
pub(crate) mod fixtures {
    use std::path::{Path, PathBuf};

    use agent::Config;
    use lulu_sdk::capabilities::plugins::check::{CheckRecord, HookCheck};
    use lulu_sdk::capabilities::plugins::ops::{self, Command, Place, PluginFormNext};

    /// A Lulu home that is a scratch folder, not the developer's: the first
    /// call in the process picks it, and every global plugin and check record
    /// is read from there.
    pub(crate) fn scratch_home() -> PathBuf {
        static HOME: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
        let home = HOME.get_or_init(|| tempfile::tempdir().unwrap());
        let _ = agent::StorageDirs::set_lulu_home_override(home.path());
        agent::StorageDirs::lulu_home().root().to_path_buf()
    }

    fn write(dir: &Path, relative: &str, text: &str) {
        let path = dir.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// The folder of the project plugin `name`, joined by parts as lulu spells
    /// it: the key its check record is kept by.
    fn plugin_folder(workspace: &Path, name: &str) -> PathBuf {
        workspace.join(".lulu").join("plugins").join(name)
    }

    /// A project plugin `name`: a manifest saying `description`, a skill, and
    /// `hooks` as `dev.lulu/hooks.json`.
    fn project_plugin(workspace: &Path, name: &str, description: &str, hooks: &str) {
        let dir = plugin_folder(workspace, name);
        write(
            &dir,
            "plugin.json",
            &format!(
                r#"{{"$schema":"https://agent-plugins.org/schemas/1.0.0/plugin.schema.json","name":"{name}","description":"{description}"}}"#
            ),
        );
        write(
            &dir,
            "skills/notes/SKILL.md",
            "---\nname: notes\ndescription: Notes\n---\nBody\n",
        );
        write(&dir, "dev.lulu/hooks.json", hooks);
    }

    /// Three project plugins in three states, in `workspace`: `redact-paths`
    /// trusted and on (its gate passed its check), `shell-guard` asking before
    /// it loads, and `turn-log` trusted and switched off. The config
    /// returned holds the pins and the switch.
    pub(crate) fn three_plugins(workspace: &Path) -> Config {
        let home = scratch_home();
        project_plugin(
            workspace,
            "redact-paths",
            "Keeps absolute paths out of answers",
            r#"{"protocol":1,"hooks":{
                "before_tool":{"command":["./dev.lulu/gate"],"matcher":"bash|write","timeout_ms":500},
                "after_finish":{"command":["./dev.lulu/redact"],"status_message":"Redacting paths"}}}"#,
        );
        // It bundles one server, which the sheet lists as a read-only line.
        write(
            &plugin_folder(workspace, "redact-paths"),
            "mcp.json",
            r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json","mcpServers":{
                "browser":{"type":"stdio","command":"npx","args":["-y","browser-mcp@1.2.0","--user-data-dir=${PLUGIN_DATA}/profile"]}}}"#,
        );
        project_plugin(
            workspace,
            "shell-guard",
            "Refuses shell commands that reach outside the project",
            r#"{"protocol":1,"hooks":{
                "before_tool":{"command":["./dev.lulu/gate"],"matcher":"bash"}}}"#,
        );
        project_plugin(
            workspace,
            "turn-log",
            "Writes a line to a log after each turn",
            r#"{"protocol":1,"hooks":{"after_turn":{"command":["./dev.lulu/log"],"async":true}}}"#,
        );
        let mut hooks = std::collections::BTreeMap::new();
        hooks.insert("before_tool".to_owned(), HookCheck::Passed { millis: 4 });
        hooks.insert(
            "after_finish".to_owned(),
            HookCheck::Failed {
                step: "Protocol(IdMismatch)".to_owned(),
                message: "the answer's id was 2".to_owned(),
            },
        );
        CheckRecord {
            plugin: lulu_sdk::capabilities::plugins::switch_key(&plugin_folder(
                workspace,
                "redact-paths",
            )),
            checked_at: 0,
            hooks,
            content_hash: lulu_sdk::capabilities::plugins::content_hash(&plugin_folder(
                workspace,
                "redact-paths",
            ))
            .unwrap(),
        }
        .write(&home.join("plugin-checks"))
        .unwrap();

        let mut cfg = Config::default();
        cfg.set_profile(agent::config::Profile::Off);
        let dirs = vec![workspace.to_path_buf()];
        for command in [
            Command::Trust {
                name: "redact-paths".into(),
                trust: true,
            },
            Command::Trust {
                name: "turn-log".into(),
                trust: true,
            },
            Command::Switch {
                name: "turn-log".into(),
                on: false,
            },
        ] {
            let place = Place {
                config: &cfg,
                home: agent::StorageDirs::lulu_home(),
                profile: agent::config::Profile::Off,
                workspace_dirs: &dirs,
                skill_names: None,
            };
            let step = match ops::run(command, &place) {
                PluginFormNext::AskTrust(ask) => ask.confirm(&place),
                step => step,
            };
            let PluginFormNext::Save(saved) = step else {
                panic!("the fixture's change is saved");
            };
            for change in &saved.changes {
                change.apply(&mut cfg);
            }
        }
        cfg
    }
}

mod tests {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use lulu_sdk::capabilities::plugins::PluginsConfigExt as _;

    use super::fixtures::three_plugins;
    use std::path::PathBuf;
    use std::sync::Arc;

    use agent::config_writer::ConfigWriter;
    use agent::Config;
    use lulu_sdk::capabilities::plugins::sheet;

    use crate::panels::plugins::PluginsSheet;
    use crate::panels::sheet::Row;
    use crate::panels::sheet::{RowKind, SheetOwner};
    use crate::panels::PanelAction;

    struct Open {
        panel: PluginsSheet,
        cfg: Arc<Config>,
        global: Arc<Config>,
        writer: ConfigWriter,
        workspace: tempfile::TempDir,
    }

    impl Open {
        fn new() -> Self {
            let workspace = tempfile::tempdir().unwrap();
            let cfg = three_plugins(workspace.path());
            let dirs: Arc<[PathBuf]> = Arc::from(vec![workspace.path().to_path_buf()]);
            Self {
                panel: PluginsSheet::new(&cfg, agent::config::Profile::Off, dirs),
                cfg: Arc::new(cfg),
                global: Arc::new(Config::default()),
                writer: ConfigWriter::test_sink(),
                workspace,
            }
        }

        fn press(&mut self, code: KeyCode) -> PanelAction {
            self.panel.take_key(
                KeyEvent::from(code),
                &mut self.cfg,
                &mut self.global,
                &self.writer,
            )
        }

        fn ctrl_d(&mut self) -> PanelAction {
            self.panel.take_key(
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
                &mut self.cfg,
                &mut self.global,
                &self.writer,
            )
        }

        fn row(&self, id: &str) -> &Row {
            self.panel
                .sheet
                .rows()
                .iter()
                .find(|row| row.id == id)
                .unwrap_or_else(|| panic!("no row {id}"))
        }
    }

    mod rows;

    /// A project plugin `keyed-plugin` whose server is owed a key.
    fn keyed_plugin(workspace: &std::path::Path) {
        super::fixtures::scratch_home();
        let dir = workspace.join(".lulu/plugins/keyed-plugin");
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
                    "local":{{"type":"stdio","command":"server"}}}}}}"#
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join("dev.lulu/hooks.json"),
            r#"{"protocol":1,"secrets":[{"server":"local","env":"SEARCH_API_KEY",
                "label":"Search API key","url":"https://example.com/keys"}]}"#,
        )
        .unwrap();
    }

    /// A plugin whose server is owed a key lists it under the plugin as a
    /// masked row, says a missing one on the plugin's own row in the words
    /// `/status` prints, saves it through the shared op, forgets it on an
    /// empty `enter`, and leaves on `esc`. The key is on no row.
    #[tokio::test]
    async fn a_plugins_key_is_a_masked_row_that_saves_clears_and_leaves() {
        use agent::credentials::{CredentialStore as _, ExposeSecret as _, MemoryStore};
        const VALUE: &str = "srch-0123456789abcdef-THE-KEY";
        const ACCOUNT: &str = "mcp:keyed-plugin/local:SEARCH_API_KEY";
        let workspace = tempfile::tempdir().unwrap();
        keyed_plugin(workspace.path());
        let store = Arc::new(MemoryStore::new());
        let book = agent::server_keys::KeyBook::inline(store.clone());
        let dirs: Arc<[PathBuf]> = Arc::from(vec![workspace.path().to_path_buf()]);
        let cfg = Config::default();
        let panel =
            PluginsSheet::new(&cfg, agent::config::Profile::Off, dirs).with_keys(book.clone());
        let mut open = Open {
            panel,
            cfg: Arc::new(cfg),
            global: Arc::new(Config::default()),
            writer: ConfigWriter::test_sink(),
            workspace,
        };
        let ids: Vec<&str> = open
            .panel
            .sheet
            .rows()
            .iter()
            .map(|row| row.id.as_str())
            .collect();
        assert_eq!(
            &ids[..3],
            [
                "project:keyed-plugin",
                "trust:project:keyed-plugin",
                &format!("key:{ACCOUNT}")
            ],
            "the key sits under the plugin and its trust action: {ids:?}"
        );
        let key_id = format!("key:{ACCOUNT}");
        assert_eq!(open.row(&key_id).label, "  Search API key");
        assert!(open.row(&key_id).secret && open.row(&key_id).failed);
        assert_eq!(open.row(&key_id).detail, "Get a key at example.com");
        assert_eq!(
            open.row(&key_id).value_words(),
            "key missing: Search API key"
        );
        assert!(
            open.row("project:keyed-plugin")
                .detail
                .ends_with(" · key missing: Search API key"),
            "{}",
            open.row("project:keyed-plugin").detail
        );

        // `esc` in the editor leaves with nothing written.
        open.panel.sheet.set_focus(&key_id);
        open.press(KeyCode::Enter);
        for ch in VALUE.chars() {
            open.press(KeyCode::Char(ch));
        }
        assert!(!format!("{:?}", open.panel).contains(VALUE));
        assert!(matches!(open.press(KeyCode::Esc), PanelAction::None));
        assert!(store.get(ACCOUNT).unwrap().is_none());

        // `enter` saves.
        open.press(KeyCode::Enter);
        for ch in VALUE.chars() {
            open.press(KeyCode::Char(ch));
        }
        let PanelAction::ServerKey(done) = open.press(KeyCode::Enter) else {
            panic!("a key edit is the shared op");
        };
        assert!(!done.await.failed);
        assert_eq!(store.get(ACCOUNT).unwrap().unwrap().expose_secret(), VALUE);
        SheetOwner::refresh(&mut open.panel, &open.cfg, &open.global);
        assert_eq!(open.row(&key_id).value_words(), "key set: Search API key");
        assert!(!open.row(&key_id).failed);
        assert!(
            !open
                .row("project:keyed-plugin")
                .detail
                .contains("key missing"),
            "{}",
            open.row("project:keyed-plugin").detail
        );
        assert!(!format!("{:?}", open.panel).contains(VALUE));

        // An empty `enter` forgets it.
        open.panel.sheet.set_focus(&key_id);
        open.press(KeyCode::Enter);
        let PanelAction::ServerKey(done) = open.press(KeyCode::Enter) else {
            panic!("clearing is the shared op");
        };
        assert_eq!(done.await.text, "Forgot Search API key.");
        assert!(store.get(ACCOUNT).unwrap().is_none());
        SheetOwner::refresh(&mut open.panel, &open.cfg, &open.global);
        assert_eq!(
            open.row(&key_id).value_words(),
            "key missing: Search API key"
        );
        assert!(open.workspace.path().exists());
    }

    /// Where the keyring is off by choice a plugin's key is read from the
    /// environment (the variable the user's config maps it to): its row is a
    /// fact `enter` edits nothing of, that says where it comes from and
    /// whether it is set, and the plugin's row says what to export.
    #[test]
    fn a_plugins_key_under_env_is_a_fact_that_names_its_variable() {
        use agent::credentials::{CredentialError, CredentialStore, SecretString};
        struct KeyringOff;
        impl CredentialStore for KeyringOff {
            fn get(&self, _: &str) -> Result<Option<SecretString>, CredentialError> {
                Err(CredentialError::Off("off".to_string()))
            }
            fn set(&self, _: &str, _: &SecretString) -> Result<(), CredentialError> {
                Err(CredentialError::Off("off".to_string()))
            }
            fn delete(&self, _: &str) -> Result<(), CredentialError> {
                Err(CredentialError::Off("off".to_string()))
            }
            fn is_available(&self) -> bool {
                false
            }
            fn off_because(&self) -> Option<&str> {
                Some("key_store: env")
            }
        }
        const SOURCE: &str = "LULU_TUI_ENVTEST_SEARCH_KEY";
        const ACCOUNT: &str = "mcp:keyed-plugin/local:SEARCH_API_KEY";
        std::env::remove_var(SOURCE);
        let workspace = tempfile::tempdir().unwrap();
        keyed_plugin(workspace.path());
        let book = agent::server_keys::KeyBook::inline(Arc::new(KeyringOff));
        let dirs: Arc<[PathBuf]> = Arc::from(vec![workspace.path().to_path_buf()]);
        let mut cfg = Config::default();
        cfg.set_capability_config_value(
            "mcp",
            "secret_env",
            serde_json::json!({"keyed-plugin/local": {"SEARCH_API_KEY": SOURCE}}),
        );
        let panel = PluginsSheet::new(&cfg, agent::config::Profile::Off, dirs).with_keys(book);
        let mut open = Open {
            panel,
            cfg: Arc::new(cfg),
            global: Arc::new(Config::default()),
            writer: ConfigWriter::test_sink(),
            workspace,
        };
        let key_id = format!("key:{ACCOUNT}");
        let key = open.row(&key_id).clone();
        assert!(key.fixed && !key.secret && key.failed, "{key:?}");
        assert_eq!(
            key.value_words(),
            format!("From ${SOURCE} · not set — export it before starting lulu")
        );
        assert_eq!(key.detail, "Get a key at example.com");
        assert_eq!(
            open.row("project:keyed-plugin").detail.rsplit(" · ").next(),
            Some(&*format!(
                "key missing: Search API key (export ${SOURCE} before starting lulu)"
            ))
        );
        // `enter` on it opens no editor and writes nothing.
        open.panel.sheet.set_focus(&key_id);
        assert!(matches!(open.press(KeyCode::Enter), PanelAction::None));
        assert!(matches!(open.press(KeyCode::Char('x')), PanelAction::None));

        // `lulu plugin list` says the same of the key, with no account to set.
        let dirs = [open.workspace.path().to_path_buf()];
        let listed = |store: &dyn CredentialStore| {
            lulu_sdk::capabilities::plugins::install::list_lines(&open.cfg, &dirs, Some(store))
                .into_iter()
                .filter(|line| line.contains("Search API key"))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            listed(&KeyringOff),
            [format!(
                "  key missing: Search API key (export ${SOURCE} before starting lulu)"
            )]
        );
        std::env::set_var(SOURCE, "srch-env-0123456789abcdef-THE-KEY");
        assert_eq!(
            listed(&KeyringOff),
            [format!("  key set: Search API key (from ${SOURCE})")]
        );
        std::env::remove_var(SOURCE);
        // With the keyring in force the environment is not asked.
        std::env::set_var(SOURCE, "srch-env-0123456789abcdef-THE-KEY");
        assert_eq!(
            listed(&agent::credentials::MemoryStore::new()),
            [format!("  key missing: Search API key ({ACCOUNT})")]
        );
        std::env::remove_var(SOURCE);
    }

    /// Where the keyring is off by choice a plugin's key is read from nothing
    /// until the person allows it: the row says so, whatever the environment
    /// holds, and `Use $VAR` under it is the one act that writes the mapping to
    /// the user's own config; `Stop using $VAR` takes it back.
    #[test]
    fn a_plugins_key_under_env_waits_for_use_and_stop_takes_it_back() {
        use agent::credentials::{CredentialError, CredentialStore, SecretString};
        struct KeyringOff;
        impl CredentialStore for KeyringOff {
            fn get(&self, _: &str) -> Result<Option<SecretString>, CredentialError> {
                Err(CredentialError::Off("off".to_string()))
            }
            fn set(&self, _: &str, _: &SecretString) -> Result<(), CredentialError> {
                Err(CredentialError::Off("off".to_string()))
            }
            fn delete(&self, _: &str) -> Result<(), CredentialError> {
                Err(CredentialError::Off("off".to_string()))
            }
            fn is_available(&self) -> bool {
                false
            }
            fn off_because(&self) -> Option<&str> {
                Some("key_store: env")
            }
        }
        const ACCOUNT: &str = "mcp:keyed-plugin/local:SEARCH_API_KEY";
        let workspace = tempfile::tempdir().unwrap();
        keyed_plugin(workspace.path());
        let book = agent::server_keys::KeyBook::inline(Arc::new(KeyringOff));
        let dirs: Arc<[PathBuf]> = Arc::from(vec![workspace.path().to_path_buf()]);
        let cfg = Config::default();
        let panel = PluginsSheet::new(&cfg, agent::config::Profile::Off, dirs).with_keys(book);
        let mut open = Open {
            panel,
            cfg: Arc::new(cfg),
            global: Arc::new(Config::default()),
            writer: ConfigWriter::test_sink(),
            workspace,
        };
        let key_id = format!("key:{ACCOUNT}");
        let use_id = format!("use:{ACCOUNT}");
        let key = open.row(&key_id).clone();
        assert!(key.fixed && !key.secret && key.failed, "{key:?}");
        assert_eq!(
            key.value_words(),
            "Not read until you allow it: Use $SEARCH_API_KEY"
        );
        assert_eq!(open.row(&use_id).label, "  Use $SEARCH_API_KEY");
        assert!(!open
            .panel
            .sheet
            .rows()
            .iter()
            .any(|row| row.id.starts_with("stop:")));
        // What the plugin declares is said before anything is read.
        let asks = open
            .panel
            .sheet
            .rows()
            .iter()
            .find(|row| row.label == "  asks for")
            .expect("the plugin says which key it asks for");
        assert_eq!(
            asks.value_words(),
            "keyed-plugin/local: SEARCH_API_KEY (Search API key)"
        );

        // `lulu plugin list` says the same of the key.
        let dirs = [open.workspace.path().to_path_buf()];
        assert_eq!(
            lulu_sdk::capabilities::plugins::install::list_lines(
                &open.cfg,
                &dirs,
                Some(&KeyringOff)
            )
            .into_iter()
            .filter(|line| line.contains("Search API key"))
            .collect::<Vec<_>>(),
            ["  key missing: Search API key (not read until you allow it: use $SEARCH_API_KEY)"]
        );

        // `enter` on the action is the consent: the identity mapping is
        // written to both documents, and the agent reloads with it.
        open.panel.sheet.set_focus(&use_id);
        let PanelAction::PluginsRefresh(said) = open.press(KeyCode::Enter) else {
            panic!("allowing reloads the agent");
        };
        assert!(said.contains("read from $SEARCH_API_KEY"), "{said}");
        for cfg in [&open.cfg, &open.global] {
            assert_eq!(
                cfg.capability_config_value("mcp", "secret_env"),
                Some(&serde_json::json!({
                    "keyed-plugin/local": {"SEARCH_API_KEY": "SEARCH_API_KEY"}
                }))
            );
        }
        assert_eq!(
            open.row(&key_id).value_words(),
            "From $SEARCH_API_KEY · not set — export it before starting lulu"
        );
        assert!(!open.panel.sheet.rows().iter().any(|row| row.id == use_id));
        let stop_id = format!("stop:{ACCOUNT}");
        assert_eq!(open.row(&stop_id).label, "  Stop using $SEARCH_API_KEY");

        open.panel.sheet.set_focus(&stop_id);
        let PanelAction::PluginsRefresh(said) = open.press(KeyCode::Enter) else {
            panic!("stopping reloads the agent");
        };
        assert!(said.contains("not read until you allow it again"), "{said}");
        assert_eq!(open.cfg.capability_config_value("mcp", "secret_env"), None);
        assert_eq!(
            open.row(&key_id).value_words(),
            "Not read until you allow it: Use $SEARCH_API_KEY"
        );
    }

    /// A global plugin and the project plugin of the same name it shadows: the
    /// key rows sit under the one whose servers declare them, once.
    #[test]
    fn a_shadowed_plugin_of_the_same_name_lists_no_key_row_twice() {
        use agent::credentials::MemoryStore;
        use lulu_sdk::capabilities::plugins::Scope;
        let workspace = tempfile::tempdir().unwrap();
        keyed_plugin(workspace.path());
        let dirs = [workspace.path().to_path_buf()];
        let found = sheet::entries(&Config::default(), &dirs);
        let entry = found
            .iter()
            .find(|entry| entry.name == "keyed-plugin")
            .expect("the keyed plugin");
        let mut global = entry.clone();
        global.scope = Scope::Global;
        let mut shadowed = entry.clone();
        shadowed.secrets.clear();
        let book = agent::server_keys::KeyBook::inline(Arc::new(MemoryStore::new()));
        let keys = agent::server_keys::key_rows(
            &global.secrets,
            &book,
            &agent::capabilities_core::SecretEnv::default(),
        );
        assert_eq!(keys.len(), 1);
        let rows = crate::panels::plugins::rows(&[global, shadowed], &keys);
        let key_rows: Vec<&Row> = rows
            .iter()
            .filter(|row| row.id.starts_with("key:"))
            .collect();
        assert_eq!(key_rows.len(), 1, "{key_rows:?}");
    }
}
