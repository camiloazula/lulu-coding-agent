//! A server's declared secrets: from the store, missing, optional and changed.

use super::*;

// A server's credential from the credential store.

const KEY_ACCOUNT: &str = "mcp:keyed/local:KEYED_API_KEY";

const KEY_VALUE: &str = "kd-live-0123456789abcdef";

/// A plugin `keyed` bundling the test server as `local`, whose hooks
/// declaration holds `secrets` (and no hook).
fn keyed_plugin(fixture: &Fx, secrets: &Value, servers: &Value) -> PathBuf {
    let dir = fixture.plugin(false, "keyed", servers);
    std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
    std::fs::write(
        dir.join("dev.lulu/hooks.json"),
        json!({"protocol": 1, "secrets": secrets}).to_string(),
    )
    .unwrap();
    dir
}

fn one_secret(optional: bool) -> Value {
    json!([{
        "server": "local",
        "env": "KEYED_API_KEY",
        "label": "Keyed API key",
        "url": "https://keys.example.com",
        "optional": optional
    }])
}

fn store_holding(value: Option<&str>) -> Arc<dyn CredentialStore> {
    let store = MemoryStore::new();
    if let Some(value) = value {
        store
            .set(KEY_ACCOUNT, &SecretString::from(value.to_owned()))
            .unwrap();
    }
    Arc::new(store)
}

/// The tools the test server was called with, from its log.
fn calls(fixture: &Fx) -> String {
    std::fs::read_to_string(fixture.data_dir("keyed").join("calls")).unwrap_or_default()
}

fn mcp_row(fixture: &Fx) -> String {
    fixture
        .mcp
        .status_rows(&CapabilityContext::detached())
        .into_iter()
        .find(|row| row.field == "mcp keyed/local")
        .map(|row| row.value)
        .unwrap_or_default()
}

/// The variable a plugin declares arrives in its server's environment with
/// the store's value, and with nothing else of lulu's environment; `/status`
/// says the key is set and never shows it; a tool result that quotes it is
/// scrubbed by the redaction engine; and neither the plugin's files nor the
/// servers the loader hands over hold it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_declared_secret_reaches_the_server_from_the_store_and_nothing_else_does() {
    let fixture = Fx::new();
    let dir = keyed_plugin(&fixture, &one_secret(false), &good());
    let _bundle = fixture.build_keyed(&config(), store_holding(Some(KEY_VALUE)));
    fixture.settled();

    let said = tool_text(
        &fixture,
        "mcp__keyed__local__getenv",
        json!({"name": "KEYED_API_KEY"}),
    )
    .await;
    assert_eq!(said, format!("KEYED_API_KEY={KEY_VALUE}"));
    let names = fixture.call("mcp__keyed__local__where", json!({})).await;
    assert!(names.contains("[KEYED_API_KEY]"), "{names}");
    assert!(names.contains("[PLUGIN_ROOT]"), "{names}");
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
    assert!(!names.contains("[CARGO_MANIFEST_DIR]"), "{names}");

    assert_eq!(
        mcp_row(&fixture),
        "plugin keyed · stdio · ok · key set: Keyed API key"
    );
    // A result that quotes the key, as a vendor's error might, is scrubbed
    // where the redaction capability scrubs every tool result.
    let mut result = said.clone();
    redaction::scrub_text(&mut result);
    assert_eq!(result, "KEYED_API_KEY=[redacted:stored_secret]");

    let servers = capabilities_core::PluginMcpServers::mcp_servers(&*fixture.plugins, &config());
    let capabilities_core::PluginMcpTransport::Stdio { env, secrets, .. } = &servers[0].transport
    else {
        panic!("stdio");
    };
    assert_eq!(secrets.len(), 1);
    assert_eq!(secrets[0].env, "KEYED_API_KEY");
    assert!(!env.contains_key("KEYED_API_KEY"));
    let everything = format!(
        "{servers:?}{:?}{:?}{}{}",
        fixture.mcp.server_statuses(),
        fixture.plugins.status_rows(&CapabilityContext::detached()),
        std::fs::read_to_string(dir.join("mcp.json")).unwrap(),
        std::fs::read_to_string(dir.join("dev.lulu/hooks.json")).unwrap(),
    );
    assert!(!everything.contains(KEY_VALUE), "{everything}");
    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// With the store empty the server still starts, its row says the key is
/// missing, and the first tool call is refused with the label and where to
/// set it, before it reaches the server. A key set afterwards is found by the
/// next call, which starts the server again with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_the_store_empty_the_row_says_key_missing_and_the_call_never_reaches_the_server() {
    let fixture = Fx::new();
    keyed_plugin(&fixture, &one_secret(false), &good());
    let store = store_holding(None);
    let _bundle = fixture.build_keyed(&config(), Arc::clone(&store));
    fixture.settled();

    assert_eq!(
        fixture.tool_names().len(),
        4,
        "the server started and listed its tools"
    );
    assert_eq!(
        mcp_row(&fixture),
        "plugin keyed · stdio · ok · key missing: Keyed API key"
    );
    let refused = fixture
        .try_call(
            "mcp__keyed__local__getenv",
            json!({"name": "KEYED_API_KEY"}),
        )
        .await
        .unwrap_err();
    assert!(refused.contains("Keyed API key is not set"), "{refused}");
    assert!(
        refused.contains("Settings › Integrations › keyed"),
        "{refused}"
    );
    assert!(
        refused.contains(&format!("lulu keys set \"{KEY_ACCOUNT}\"")),
        "{refused}"
    );
    assert!(refused.contains("https://keys.example.com"), "{refused}");
    assert!(
        !calls(&fixture).contains("getenv"),
        "the server never saw the call"
    );

    store
        .set(KEY_ACCOUNT, &SecretString::from(KEY_VALUE.to_owned()))
        .unwrap();
    let said = tool_text(
        &fixture,
        "mcp__keyed__local__getenv",
        json!({"name": "KEYED_API_KEY"}),
    )
    .await;
    assert_eq!(said, format!("KEYED_API_KEY={KEY_VALUE}"));
    assert_eq!(
        mcp_row(&fixture),
        "plugin keyed · stdio · ok · key set: Keyed API key"
    );
    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// An optional secret with nothing kept starts the server with the variable
/// unset, says `no key (optional)` on the row, and lets the calls through.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_optional_secret_with_the_store_empty_lets_the_calls_through() {
    let fixture = Fx::new();
    keyed_plugin(&fixture, &one_secret(true), &good());
    let _bundle = fixture.build_keyed(&config(), store_holding(None));
    fixture.settled();

    assert_eq!(
        mcp_row(&fixture),
        "plugin keyed · stdio · ok · no key (optional): Keyed API key"
    );
    let said = tool_text(
        &fixture,
        "mcp__keyed__local__getenv",
        json!({"name": "KEYED_API_KEY"}),
    )
    .await;
    assert_eq!(said, "KEYED_API_KEY=<unset>");
    assert!(
        calls(&fixture).contains("getenv"),
        "the call reached the server"
    );
    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// An optional secret that is kept is set like a required one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_optional_secret_that_is_kept_is_set() {
    let fixture = Fx::new();
    keyed_plugin(&fixture, &one_secret(true), &good());
    let _bundle = fixture.build_keyed(&config(), store_holding(Some(KEY_VALUE)));
    fixture.settled();
    assert_eq!(
        mcp_row(&fixture),
        "plugin keyed · stdio · ok · key set: Keyed API key"
    );
    let said = tool_text(
        &fixture,
        "mcp__keyed__local__getenv",
        json!({"name": "KEYED_API_KEY"}),
    )
    .await;
    assert_eq!(said, format!("KEYED_API_KEY={KEY_VALUE}"));
    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

const NEW_KEY_VALUE: &str = "kd-live-fedcba9876543210";

/// Whether the plugin's server holds `value` in its variable now: compared,
/// never printed.
async fn server_holds(fixture: &Fx, value: &str) -> bool {
    tool_text(
        fixture,
        "mcp__keyed__local__getenv",
        json!({"name": "KEYED_API_KEY"}),
    )
    .await
        == format!("KEYED_API_KEY={value}")
}

/// A plugin's key saved anew while its server runs (as the app's Settings
/// did, then the vendor kept answering 401): the next call reaches the
/// server started again with the new key.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_saved_anew_while_the_server_runs_is_used_from_the_next_call() {
    let fixture = Fx::new();
    keyed_plugin(&fixture, &one_secret(false), &good());
    let store = store_holding(Some(KEY_VALUE));
    let _bundle = fixture.build_keyed(&config(), Arc::clone(&store));
    fixture.settled();
    assert!(server_holds(&fixture, KEY_VALUE).await, "the first key");
    let first = pid_in(&fixture.data_dir("keyed"));

    store
        .set(KEY_ACCOUNT, &SecretString::from(NEW_KEY_VALUE.to_owned()))
        .unwrap();
    assert!(
        server_holds(&fixture, NEW_KEY_VALUE).await,
        "the next call reached a server with the new key"
    );
    let second = pid_in(&fixture.data_dir("keyed"));
    assert_ne!(first, second, "the server was started again");
    // The server with the old key is closed, not left running beside the
    // new one.
    let started = Instant::now();
    while alive(first) && started.elapsed() < Duration::from_secs(5) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        !alive(first),
        "the server with the old key outlived its restart"
    );
    assert!(server_holds(&fixture, NEW_KEY_VALUE).await);
    assert_eq!(
        pid_in(&fixture.data_dir("keyed")),
        second,
        "an unchanged key keeps the server"
    );
    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A plugin's required key forgotten while its server runs: the next call is
/// refused with where to set it, and never reaches the server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_forgotten_while_the_server_runs_refuses_the_next_call() {
    let fixture = Fx::new();
    keyed_plugin(&fixture, &one_secret(false), &good());
    let store = store_holding(Some(KEY_VALUE));
    let _bundle = fixture.build_keyed(&config(), Arc::clone(&store));
    fixture.settled();
    assert!(server_holds(&fixture, KEY_VALUE).await);
    assert_eq!(calls(&fixture).matches("getenv").count(), 1);

    store.delete(KEY_ACCOUNT).unwrap();
    let refused = fixture
        .try_call(
            "mcp__keyed__local__getenv",
            json!({"name": "KEYED_API_KEY"}),
        )
        .await
        .unwrap_err();
    assert!(refused.contains("Keyed API key is not set"), "{refused}");
    assert!(
        refused.contains(&format!("lulu keys set \"{KEY_ACCOUNT}\"")),
        "{refused}"
    );
    assert_eq!(
        calls(&fixture).matches("getenv").count(),
        1,
        "the refused call never reached a server"
    );
    assert_eq!(
        mcp_row(&fixture),
        "plugin keyed · stdio · ok · key missing: Keyed API key"
    );
    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A `secrets` stanza naming a server `mcp.json` lacks, a bad variable name,
/// `PLUGIN_DATA`, or a variable `mcp.json` already sets for the server
/// invalidates the whole hooks declaration, with the reason on the row: the
/// plugin's gate denies and none of its servers starts.
#[test]
fn a_secrets_stanza_that_cannot_be_used_invalidates_the_declaration() {
    let entry = |server: &str, env: &str| json!([{"server": server, "env": env, "label": "Key"}]);
    let with_env = json!({"local": {
        "type": "stdio", "command": "./bin/server", "env": {"SET_HERE": "x"}
    }});
    for (case, secrets, servers, says) in [
        (
            "unknown",
            entry("elsewhere", "KEY"),
            good(),
            "no such server",
        ),
        (
            "badname",
            entry("local", "not a name"),
            good(),
            "capital letters",
        ),
        (
            "plugindata",
            entry("local", "PLUGIN_DATA"),
            good(),
            "lulu sets it",
        ),
        (
            "clash",
            entry("local", "SET_HERE"),
            with_env,
            "set by mcp.json's env",
        ),
    ] {
        let fixture = Fx::new();
        keyed_plugin(&fixture, &secrets, &servers);
        fixture.plugins.bind_resources(
            &capabilities_core::CapabilityResources::new(None)
                .with_workspace_dirs(vec![fixture.workspace.path().to_path_buf()]),
        );
        fixture.plugins.configure(&config());
        let found = fixture.plugins.found();
        let plugin = found[0].plugin().unwrap();
        let invalid: Vec<&str> = plugin
            .findings_on(Rung::TypeInvalid)
            .filter(|finding| finding.component == Component::Hooks)
            .map(|finding| finding.message.as_str())
            .collect();
        assert!(
            invalid
                .iter()
                .any(|message| message.contains("secrets is refused") && message.contains(says)),
            "{case}: {:?}",
            plugin.findings
        );
        assert!(plugin.mcp_servers.is_empty(), "{case}: no server starts");
        assert!(
            plugin
                .gate_refusal(capabilities_core::plugin_wire::HookPoint::BeforeTool)
                .is_some(),
            "{case}: the gate denies"
        );
    }
}
