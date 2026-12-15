//! A server's or a plugin's key: a masked box, a line read from the environment, its use.

use super::*;

/// A key a server the user configured is owed is a masked box on the server's
/// form, under its label: it is saved to the keyring when the box is left, the
/// box empties (the key is never shown) and asks for a new one, the line under
/// it reads `Set`, and **Forget** clears the entry. The key is in no box, note,
/// status line or file.
pub(crate) fn a_servers_key_is_a_masked_box_that_saves_and_forgets(mut cx: HeadlessAppContext) {
    use agent::credentials::CredentialStore as _;
    const VALUE: &str = "mine-0123456789abcdef-THE-KEY";
    const ACCOUNT: &str = "mcp:mine:MINE_KEY";
    const BOX: &str = "i.key:mcp:mine:MINE_KEY";
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = board_config();
    cfg.capabilities.insert(
        "mcp".to_string(),
        agent::config::schema::CapabilityEntry {
            enabled: true,
            configurations: [(
                "servers".to_string(),
                serde_json::json!({"mine": {"transport": "stdio", "command": "my-server",
                    "secrets": [{"env": "MINE_KEY", "label": "Mine key",
                                 "url": "https://example.com/keys"}]}}),
            )]
            .into_iter()
            .collect(),
        },
    );
    let store = Arc::new(MemoryStore::new());
    let (backend, saver) = backend_keeping(&cfg, dir.path(), store.clone());
    let (handle, settings) = open_settings(&mut cx, backend, Show::section(NavSection::Mcp));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("mcp-server", 0usize), cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    // The line under the box: the key's state in a word, and where to get one.
    let key_note = |cx: &mut HeadlessAppContext| {
        let field: gpui_kit::ElementId = (
            gpui_kit::ElementId::from("server-key"),
            "key:mcp:mine:MINE_KEY".to_string(),
        )
            .into();
        crate::sidebar::label_of(cx, handle, (field, "note"))
    };
    assert_eq!(placeholder_of(&mut cx, &settings, BOX), "Paste the key");
    assert_eq!(key_note(&mut cx), "Missing · Get a key at example.com");
    assert_eq!(value_of(&mut cx, &settings, BOX), "");

    type_into(&mut cx, handle, &settings, BOX, VALUE);
    wait_until(&mut cx, "the key to be written", |_| {
        store.get(ACCOUNT).is_ok_and(|held| held.is_some())
    });
    frame(&mut cx, handle);
    assert_eq!(
        agent::credentials::ExposeSecret::expose_secret(&store.get(ACCOUNT).unwrap().unwrap()),
        VALUE
    );
    assert_eq!(
        value_of(&mut cx, &settings, BOX),
        "",
        "a key is never shown"
    );
    assert_eq!(placeholder_of(&mut cx, &settings, BOX), "Paste a new key");
    assert_eq!(key_note(&mut cx), "Set · Get a key at example.com");
    let said = cx.update(|cx| settings.read(cx).status().cloned());
    assert_eq!(
        said.map(|(_, words)| words),
        Some(agent::server_keys::saved_words("Mine key"))
    );

    // Forget clears the entry.
    scroll_to_the_end(&mut cx, handle, "mcp-form");
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(
            (
                gpui_kit::ElementId::from("server-key-forget"),
                "key:mcp:mine:MINE_KEY".to_string(),
            ),
            cx,
        );
    })
    .unwrap();
    wait_until(&mut cx, "the key to be forgotten", |_| {
        store.get(ACCOUNT).is_ok_and(|held| held.is_none())
    });
    frame(&mut cx, handle);
    assert_eq!(placeholder_of(&mut cx, &settings, BOX), "Paste the key");
    assert_eq!(key_note(&mut cx), "Missing · Get a key at example.com");

    // Nothing the window drew or wrote holds the key.
    saver.flush().unwrap();
    let file = std::fs::read_to_string(dir.path().join("config.yaml")).unwrap_or_default();
    assert!(!file.contains(VALUE), "{file}");
    let said = cx.update(|cx| settings.read(cx).status().cloned());
    assert!(!format!("{said:?}").contains(VALUE));
}

/// A store that leaves the OS keyring alone by the person's choice
/// (`key_store: env`), and holds nothing.
struct KeyringOff;

impl agent::credentials::CredentialStore for KeyringOff {
    fn get(
        &self,
        _account: &str,
    ) -> Result<Option<SecretString>, agent::credentials::CredentialError> {
        Err(self.refusal())
    }

    fn set(
        &self,
        _account: &str,
        _secret: &SecretString,
    ) -> Result<(), agent::credentials::CredentialError> {
        Err(self.refusal())
    }

    fn delete(&self, _account: &str) -> Result<(), agent::credentials::CredentialError> {
        Err(self.refusal())
    }

    fn is_available(&self) -> bool {
        false
    }

    fn off_because(&self) -> Option<&str> {
        Some("key_store: env")
    }
}

impl KeyringOff {
    fn refusal(&self) -> agent::credentials::CredentialError {
        agent::credentials::CredentialError::Off("the OS keyring is off".to_string())
    }
}

/// Where the keyring is off by choice a server's key is read from lulu's
/// environment, and its field is one read-only line: where it comes from and
/// whether it is set, with the address to get it at under it, and no box, no
/// eye and no **Forget**. The variable the user's config maps it to is the one
/// named. The key is in no line or file.
pub(crate) fn a_servers_key_under_env_is_one_read_only_line(mut cx: HeadlessAppContext) {
    const VARIABLE: &str = "LULU_APP_ENVTEST_MINE_KEY";
    const SOURCE: &str = "LULU_APP_ENVTEST_MINE_SOURCE";
    const VALUE: &str = "mine-env-0123456789abcdef-THE-KEY";
    const BOX: &str = "i.key:mcp:mine:LULU_APP_ENVTEST_MINE_KEY";
    std::env::remove_var(VARIABLE);
    std::env::remove_var(SOURCE);
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = board_config();
    cfg.capabilities.insert(
        "mcp".to_string(),
        agent::config::schema::CapabilityEntry {
            enabled: true,
            configurations: [
                (
                    "servers".to_string(),
                    serde_json::json!({"mine": {"transport": "stdio", "command": "my-server",
                        "secrets": [{"env": VARIABLE, "label": "Mine key",
                                     "url": "https://example.com/keys"}]}}),
                ),
                (
                    "secret_env".to_string(),
                    serde_json::json!({"mine": {VARIABLE: SOURCE}}),
                ),
            ]
            .into_iter()
            .collect(),
        },
    );
    let (backend, saver) = backend_keeping(&cfg, dir.path(), Arc::new(KeyringOff));
    let (handle, settings) = open_settings(&mut cx, backend, Show::section(NavSection::Mcp));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("mcp-server", 0usize), cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    let field: gpui_kit::ElementId = (
        gpui_kit::ElementId::from("server-key"),
        format!("key:mcp:mine:{VARIABLE}"),
    )
        .into();
    let line =
        |cx: &mut HeadlessAppContext| crate::sidebar::label_of(cx, handle, (field.clone(), "line"));
    assert_eq!(
        line(&mut cx),
        format!("From ${SOURCE} · not set — export it before starting lulu")
    );
    assert_eq!(
        crate::sidebar::label_of(&mut cx, handle, (field.clone(), "note")),
        "Get a key at example.com"
    );
    assert!(
        cx.update(|cx| settings.read(cx).input_of(BOX)).is_none(),
        "no box to type in"
    );
    let forget: gpui_kit::ElementId = (
        gpui_kit::ElementId::from("server-key-forget"),
        format!("key:mcp:mine:{VARIABLE}"),
    )
        .into();
    assert!(!crate::boards::has(&mut cx, handle, forget));

    // Exported, the same line says it is set.
    std::env::set_var(SOURCE, VALUE);
    frame(&mut cx, handle);
    assert_eq!(line(&mut cx), format!("From ${SOURCE} · set"));
    std::env::remove_var(SOURCE);

    saver.flush().unwrap();
    let file = std::fs::read_to_string(dir.path().join("config.yaml")).unwrap_or_default();
    assert!(!file.contains(VALUE), "{file}");
}

/// Where the keyring is off by choice a plugin's key is read from nothing until
/// the person allows it: its line says so, and **Use $VAR** beside it is the one
/// act that writes the mapping to the user's own config, after which the line
/// says where the key is read from and **Stop using $VAR** takes it back.
pub(crate) fn a_plugins_key_under_env_waits_for_use(mut cx: HeadlessAppContext) {
    const VARIABLE: &str = "APP_ENVTEST_PLUGIN_KEY";
    const ACCOUNT: &str = "key:mcp:lulu-env/local:APP_ENVTEST_PLUGIN_KEY";
    std::env::remove_var(VARIABLE);
    crate::sheets::plugins_home();
    crate::sheets::keyed_plugin(
        "lulu-env",
        "A plugin whose server is owed a key",
        VARIABLE,
        "Env key",
        "https://example.com/keys",
    );
    let dir = tempfile::tempdir().unwrap();
    let (backend, saver) = backend_keeping(&board_config(), dir.path(), Arc::new(KeyringOff));
    let (handle, _settings) = open_settings(&mut cx, backend, Show::section(NavSection::Mcp));
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("mcp-server", 0usize), cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    let field: gpui_kit::ElementId =
        (gpui_kit::ElementId::from("server-key"), ACCOUNT.to_string()).into();
    let line =
        |cx: &mut HeadlessAppContext| crate::sidebar::label_of(cx, handle, (field.clone(), "line"));
    let button: gpui_kit::ElementId = (
        gpui_kit::ElementId::from("server-key-use"),
        ACCOUNT.to_string(),
    )
        .into();
    assert_eq!(
        line(&mut cx),
        format!("Not read until you allow it: Use ${VARIABLE}")
    );
    assert_eq!(
        crate::sidebar::label_of(&mut cx, handle, button.clone()),
        format!("Use ${VARIABLE}")
    );
    assert_eq!(
        saver.config().capability_config_value("mcp", "secret_env"),
        None
    );

    // Pressing it is the consent.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(button.clone(), cx);
    })
    .unwrap();
    wait_until(&mut cx, "the mapping to be saved", |_| {
        saver
            .config()
            .capability_config_value("mcp", "secret_env")
            .is_some()
    });
    frame(&mut cx, handle);
    assert_eq!(
        saver.config().capability_config_value("mcp", "secret_env"),
        Some(&serde_json::json!({
            "lulu-env/local": {VARIABLE: VARIABLE}
        }))
    );
    assert_eq!(
        line(&mut cx),
        format!("From ${VARIABLE} · not set — export it before starting lulu")
    );
    assert_eq!(
        crate::sidebar::label_of(&mut cx, handle, button.clone()),
        format!("Stop using ${VARIABLE}")
    );

    // And taking it back.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(button.clone(), cx);
    })
    .unwrap();
    wait_until(&mut cx, "the mapping to be taken back", |_| {
        saver
            .config()
            .capability_config_value("mcp", "secret_env")
            .is_none()
    });
    frame(&mut cx, handle);
    assert_eq!(
        line(&mut cx),
        format!("Not read until you allow it: Use ${VARIABLE}")
    );
    // Leave the Lulu home with no plugin: the flows after this one read it.
    crate::sheets::plugins_home();
}
