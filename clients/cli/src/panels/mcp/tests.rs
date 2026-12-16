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
        name: "github".to_string(),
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
        None,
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

    let row = server_row("github", None, Some(&status("ready", true)), &cfg);
    assert!(!row.failed);
    assert_eq!(
        row.kind,
        crate::panels::sheet::RowKind::Link {
            value: "connected".to_string()
        }
    );
    assert_eq!(row.detail, "github-mcp 1.2");

    let row = server_row("github", None, None, &cfg);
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
    let mut global_cfg = Arc::clone(&cfg);
    let mut session = Arc::clone(&cfg);
    let mut sheet = McpSheet::new(capability_mcp::McpCapability::shared(), &cfg);
    sheet.sheet_mut().set_focus("server:gateway");
    key(&mut sheet, &mut session, &mut global_cfg, KeyCode::Enter);
    (sheet, session, global_cfg)
}

fn key(
    sheet: &mut McpSheet,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    code: KeyCode,
) -> PanelAction {
    let writer = ConfigWriter::test_sink();
    SheetOwner::take_key(sheet, KeyEvent::from(code), cfg, global_cfg, &writer)
}

fn type_text(
    sheet: &mut McpSheet,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    text: &str,
) {
    for ch in text.chars() {
        key(sheet, cfg, global_cfg, KeyCode::Char(ch));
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
    let (mut sheet, mut cfg, mut global_cfg) = open_gateway();
    sheet.sheet_mut().set_focus("token");
    key(&mut sheet, &mut cfg, &mut global_cfg, KeyCode::Enter);
    type_text(&mut sheet, &mut cfg, &mut global_cfg, "coco_new");
    let action = key(&mut sheet, &mut cfg, &mut global_cfg, KeyCode::Enter);
    assert!(
        matches!(&action, PanelAction::McpReloadWithMessage(text) if text == "Saved MCP `bearer_token`."),
        "{action:?}"
    );
    assert_eq!(
        mcp_config::server_object(&global_cfg, "gateway").unwrap()["bearer_token"],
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
    let (mut sheet, mut cfg, mut global_cfg) = open_gateway();
    sheet.sheet_mut().set_focus("secondary");
    key(&mut sheet, &mut cfg, &mut global_cfg, KeyCode::Enter);
    type_text(&mut sheet, &mut cfg, &mut global_cfg, "coco-abc123");
    let action = key(&mut sheet, &mut cfg, &mut global_cfg, KeyCode::Enter);
    assert!(
        matches!(&action, PanelAction::Message(text)
            if text == mcp_config::NOT_A_VARIABLE && text.contains("Bearer token")),
        "{action:?}"
    );
    assert!(!mcp_config::server_object(&global_cfg, "gateway")
        .unwrap()
        .contains_key("bearer_token_env"));
}

/// An unset variable reaches the list as the server's error, in the words
/// the capability gave.
#[test]
fn an_unset_bearer_token_env_var_is_the_servers_error() {
    let status = capability_mcp::McpServerStatus {
        id: "gateway".to_string(),
        name: "gateway".to_string(),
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
    let row = server_row("gateway", None, Some(&status), &gateway_config());
    assert!(row.failed);
    assert_eq!(
        row.detail,
        "error: bearer token env `COCO_TOKEN` is not set"
    );
}

// -- the keys a server is owed -----------------------------------------------

/// A value that must never show anywhere on the sheet.
const KEY_VALUE: &str = "tvly-0123456789abcdef-THE-KEY";
const ACCOUNT: &str = "mcp:lulu-tavily/lulu-tavily:TAVILY_API_KEY";

fn tavily_secrets() -> ServerSecrets {
    ServerSecrets::of_plugin(
        "lulu-tavily",
        "lulu-tavily",
        [agent::capabilities_core::SecretFromStore {
            env: "TAVILY_API_KEY".to_string(),
            label: "Tavily API key".to_string(),
            url: Some("https://app.tavily.com".to_string()),
            optional: false,
        }],
    )
    .unwrap()
}

/// A config holding a stdio server `mine` that wants a key from the store.
fn keyed_config() -> Config {
    let mut cfg = Config::default();
    cfg.capabilities.insert(
        "mcp".to_string(),
        agent::config::schema::CapabilityEntry {
            enabled: true,
            configurations: [(
                "servers".to_string(),
                serde_json::json!({
                    "mine": {
                        "transport": "stdio",
                        "command": "my-server",
                        "secrets": [{"env": "MINE_KEY", "label": "Mine key"}],
                    },
                }),
            )]
            .into_iter()
            .collect(),
        },
    );
    cfg
}

/// The sheet over a throwaway store, with the plugin's server `tavily`.
fn keyed_sheet(cfg: &Config) -> (McpSheet, KeyBook, Arc<agent::credentials::MemoryStore>) {
    let store = Arc::new(agent::credentials::MemoryStore::new());
    let book = KeyBook::inline(store.clone());
    let sheet = McpSheet::new(capability_mcp::McpCapability::shared(), cfg).with_keys(
        book.clone(),
        vec![tavily_secrets()],
        cfg,
    );
    (sheet, book, store)
}

fn value_of(sheet: &McpSheet, id: &str) -> String {
    sheet
        .sheet()
        .rows()
        .iter()
        .find(|row| row.id == id)
        .map_or_else(
            || panic!("no row {id}: {:#?}", sheet.sheet().rows()),
            Row::value_words,
        )
}

async fn answered(action: PanelAction) -> agent::server_keys::KeyNotice {
    match action {
        PanelAction::ServerKey(done) => done.await,
        other => panic!("{other:?}"),
    }
}

/// A plugin's server is listed beside the configured ones, and its form is
/// its key: the note `/status` prints as the value, the address as the hint.
#[test]
fn a_plugin_server_is_listed_and_its_form_is_its_key_row() {
    let cfg = keyed_config();
    let (mut sheet, _, _) = keyed_sheet(&cfg);
    let ids: Vec<&str> = sheet
        .sheet()
        .rows()
        .iter()
        .map(|listed_row| listed_row.id.as_str())
        .collect();
    assert_eq!(
        &ids[..2],
        ["server:mine", "server:lulu-tavily/lulu-tavily"],
        "configured first, then plugins'"
    );
    let (mut session, mut global_cfg) = (Arc::new(cfg.clone()), Arc::new(cfg));
    sheet
        .sheet_mut()
        .set_focus("server:lulu-tavily/lulu-tavily");
    key(&mut sheet, &mut session, &mut global_cfg, KeyCode::Enter);
    let rows = sheet.sheet().rows();
    assert_eq!(rows.len(), 1, "{rows:#?}");
    let row = &rows[0];
    assert_eq!(row.id, format!("key:{ACCOUNT}"));
    assert_eq!(row.label, "Tavily API key");
    assert!(row.secret && row.failed, "a missing required key is in err");
    assert_eq!(row.detail, "Get a key at app.tavily.com");
    assert_eq!(
        value_of(&sheet, &row.id.clone()),
        "key missing: Tavily API key"
    );
}

/// Where the keyring is off by choice, a plugin server's form says its key is
/// not read until the person allows it, and the action under it writes the
/// mapping (the server then starts again: the panel reloads MCP).
#[test]
fn a_plugin_servers_key_under_env_is_allowed_from_its_form() {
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
    let cfg = keyed_config();
    let book = KeyBook::inline(Arc::new(KeyringOff));
    let mut sheet = McpSheet::new(capability_mcp::McpCapability::shared(), &cfg).with_keys(
        book,
        vec![tavily_secrets()],
        &cfg,
    );
    let (mut session, mut global_cfg) = (Arc::new(cfg.clone()), Arc::new(cfg));
    sheet
        .sheet_mut()
        .set_focus("server:lulu-tavily/lulu-tavily");
    key(&mut sheet, &mut session, &mut global_cfg, KeyCode::Enter);
    let key_id = format!("key:{ACCOUNT}");
    let use_id = format!("use:{ACCOUNT}");
    assert_eq!(
        value_of(&sheet, &key_id),
        "Not read until you allow it: Use $TAVILY_API_KEY"
    );
    sheet.sheet_mut().set_focus(&use_id);
    let action = key(&mut sheet, &mut session, &mut global_cfg, KeyCode::Enter);
    assert!(
        matches!(action, PanelAction::McpReloadWithMessage(_)),
        "{action:?}"
    );
    assert_eq!(
        global_cfg.capability_config_value("mcp", "secret_env"),
        Some(&serde_json::json!({
            "lulu-tavily/lulu-tavily": {"TAVILY_API_KEY": "TAVILY_API_KEY"}
        }))
    );
    assert_eq!(
        value_of(&sheet, &key_id),
        "From $TAVILY_API_KEY · not set — export it before starting lulu"
    );
}

/// Save, replace, clear and `esc` on a plugin server's key row: `enter` opens
/// the masked editor empty, `enter` saves what was typed in the store (and
/// the row says `key set`), `esc` leaves with nothing written, and an empty
/// `enter` forgets the entry. The value is on no row.
#[tokio::test]
async fn a_key_row_saves_clears_and_leaves_on_esc() {
    use agent::credentials::{CredentialStore as _, ExposeSecret as _};
    let cfg = keyed_config();
    let (mut sheet, book, store) = keyed_sheet(&cfg);
    let (mut session, mut global_cfg) = (Arc::new(cfg.clone()), Arc::new(cfg));
    sheet
        .sheet_mut()
        .set_focus("server:lulu-tavily/lulu-tavily");
    key(&mut sheet, &mut session, &mut global_cfg, KeyCode::Enter);
    let row_id = format!("key:{ACCOUNT}");

    // `esc` in the editor leaves: nothing is written.
    key(&mut sheet, &mut session, &mut global_cfg, KeyCode::Enter);
    type_text(&mut sheet, &mut session, &mut global_cfg, KEY_VALUE);
    assert!(!format!("{sheet:?}").contains(KEY_VALUE), "masked in Debug");
    let action = key(&mut sheet, &mut session, &mut global_cfg, KeyCode::Esc);
    assert!(matches!(action, PanelAction::None), "{action:?}");
    assert!(store.get(ACCOUNT).unwrap().is_none());
    assert_eq!(value_of(&sheet, &row_id), "key missing: Tavily API key");

    // `enter` saves.
    key(&mut sheet, &mut session, &mut global_cfg, KeyCode::Enter);
    type_text(&mut sheet, &mut session, &mut global_cfg, KEY_VALUE);
    let action = key(&mut sheet, &mut session, &mut global_cfg, KeyCode::Enter);
    let said = answered(action).await;
    assert!(!said.failed, "{said:?}");
    assert_eq!(said.text, agent::server_keys::saved_words("Tavily API key"));
    assert_eq!(
        store.get(ACCOUNT).unwrap().unwrap().expose_secret(),
        KEY_VALUE
    );
    sheet.refresh(&session, &global_cfg);
    assert_eq!(value_of(&sheet, &row_id), "key set: Tavily API key");
    assert!(!sheet.sheet().rows()[0].failed);
    assert_eq!(book.state(ACCOUNT), agent::server_keys::KeyState::Set);

    // An empty `enter` clears it.
    key(&mut sheet, &mut session, &mut global_cfg, KeyCode::Enter);
    let action = key(&mut sheet, &mut session, &mut global_cfg, KeyCode::Enter);
    let said = answered(action).await;
    assert_eq!(
        said.text,
        agent::server_keys::forgot_words("Tavily API key")
    );
    assert!(store.get(ACCOUNT).unwrap().is_none());
    sheet.refresh(&session, &global_cfg);
    assert_eq!(value_of(&sheet, &row_id), "key missing: Tavily API key");

    // The key was on no row, hint, detail or Debug at any point.
    let everything = format!("{:?}", sheet.sheet().rows());
    assert!(!everything.contains(KEY_VALUE) && !everything.contains("0123456789abcdef"));
}

/// A server the user configured with `secrets` shows its keys in its form,
/// before the delete.
#[test]
fn a_configured_servers_form_lists_its_keys_before_the_delete() {
    let cfg = keyed_config();
    let (mut sheet, _, _) = keyed_sheet(&cfg);
    let (mut session, mut global_cfg) = (Arc::new(cfg.clone()), Arc::new(cfg));
    sheet.sheet_mut().set_focus("server:mine");
    key(&mut sheet, &mut session, &mut global_cfg, KeyCode::Enter);
    let ids: Vec<String> = sheet
        .sheet()
        .rows()
        .iter()
        .map(|row| row.id.clone())
        .collect();
    let at_key = ids
        .iter()
        .position(|id| id == "key:mcp:mine:MINE_KEY")
        .unwrap_or_else(|| panic!("{ids:?}"));
    assert_eq!(ids.last().map(String::as_str), Some(DELETE));
    assert_eq!(at_key, ids.len() - 2, "just before the delete: {ids:?}");
}

/// The secrets of a plugin's server `server`, one key.
fn secrets_of(plugin: &str, server: &str) -> ServerSecrets {
    ServerSecrets::of_plugin(
        plugin,
        server,
        [agent::capabilities_core::SecretFromStore {
            env: "SEARCH_API_KEY".to_string(),
            label: "Search key".to_string(),
            url: None,
            optional: false,
        }],
    )
    .unwrap()
}

/// The list's rows as `(id, label)`.
fn labels(sheet: &McpSheet) -> Vec<(String, String)> {
    sheet
        .sheet()
        .rows()
        .iter()
        .filter(|row| row.id.starts_with(SERVER))
        .map(|row| (row.id.clone(), row.label.clone()))
        .collect()
}

/// A plugin's main server reads as the plugin's name, as the model is shown
/// it, and its form is titled with it; a plugin's other server reads as its
/// id. What the row opens is still the id.
#[test]
fn a_plugins_main_server_is_listed_by_the_plugins_name() {
    let cfg = Config::default();
    let book = KeyBook::inline(Arc::new(agent::credentials::MemoryStore::new()));
    let mut sheet = McpSheet::new(capability_mcp::McpCapability::shared(), &cfg).with_keys(
        book,
        vec![
            secrets_of("lulu-exa", "lulu-exa"),
            secrets_of("lulu-exa", "other"),
        ],
        &cfg,
    );
    assert_eq!(
        labels(&sheet),
        [
            (
                "server:lulu-exa/lulu-exa".to_string(),
                "lulu-exa".to_string()
            ),
            (
                "server:lulu-exa/other".to_string(),
                "lulu-exa/other".to_string()
            ),
        ]
    );
    let (mut session, mut global_cfg) = (Arc::new(cfg.clone()), Arc::new(cfg));
    sheet.sheet_mut().set_focus("server:lulu-exa/lulu-exa");
    key(&mut sheet, &mut session, &mut global_cfg, KeyCode::Enter);
    assert_eq!(sheet.sheet().title(), "MCP server lulu-exa");
    assert_eq!(
        sheet.sheet().rows()[0].id,
        "key:mcp:lulu-exa/lulu-exa:SEARCH_API_KEY",
        "the key is still the id's"
    );
}

/// A server the user configured with the plugin's name keeps it: the
/// plugin's main server reads as `plugin/plugin`, and both are listed.
#[test]
fn a_users_server_of_a_plugins_name_displaces_its_main_server_in_the_list() {
    let mut cfg = Config::default();
    cfg.capabilities.insert(
        "mcp".to_string(),
        agent::config::schema::CapabilityEntry {
            enabled: true,
            configurations: [(
                "servers".to_string(),
                serde_json::json!({"lulu-exa": {"transport": "stdio", "command": "mine"}}),
            )]
            .into_iter()
            .collect(),
        },
    );
    let book = KeyBook::inline(Arc::new(agent::credentials::MemoryStore::new()));
    let sheet = McpSheet::new(capability_mcp::McpCapability::shared(), &cfg).with_keys(
        book,
        vec![secrets_of("lulu-exa", "lulu-exa")],
        &cfg,
    );
    assert_eq!(
        labels(&sheet),
        [
            ("server:lulu-exa".to_string(), "lulu-exa".to_string()),
            (
                "server:lulu-exa/lulu-exa".to_string(),
                "lulu-exa/lulu-exa".to_string()
            ),
        ]
    );
}
