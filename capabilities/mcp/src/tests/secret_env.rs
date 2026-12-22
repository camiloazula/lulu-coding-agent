//! Where the OS keyring is off by choice (`key_store: env`), a server's
//! secrets are read from lulu's own environment as it spawns. A server the user
//! configured reads the variable of the secret's own name, or the one their
//! config maps it to; a plugin's server reads only a variable the user's
//! `secret_env` maps for it. Through the real stdio transport, so the child's
//! whole environment is seen.
//!
//! The environment is injected ([`Env`]): the process's is shared by every test
//! thread and is never written here. No value is ever printed.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{Capability, CapabilityContext, Lifecycle};
use config::credentials::{CredentialError, CredentialStore, MemoryStore, SecretString};
use serde_json::{json, Value};

use super::secrets::{capability_in, collect_texts, counted_config, keyed_config, starts};
use super::{fixture_config, scratch_folder, FIXTURE_TOOL};
use crate::McpCapability;

/// A store that leaves the OS keyring alone by the person's choice
/// (`key_store: env`).
struct OffStore;

impl CredentialStore for OffStore {
    fn get(&self, _account: &str) -> Result<Option<SecretString>, CredentialError> {
        Err(CredentialError::Off(
            "the OS keyring is off (key_store: env)".to_string(),
        ))
    }

    fn set(&self, account: &str, _secret: &SecretString) -> Result<(), CredentialError> {
        self.get(account).map(|_| ())
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.get(account).map(|_| ())
    }

    fn is_available(&self) -> bool {
        false
    }

    fn off_because(&self) -> Option<&str> {
        Some("key_store: env")
    }
}

/// lulu's environment as a test sets it: a map, shared with the capability's
/// reader, that a test may change while the server runs.
#[derive(Clone, Default)]
struct Env(Arc<Mutex<BTreeMap<String, String>>>);

impl Env {
    fn with(vars: &[(&str, &str)]) -> Self {
        let env = Self::default();
        for (name, value) in vars {
            env.set(name, value);
        }
        env
    }

    fn set(&self, name: &str, value: &str) {
        self.0
            .lock()
            .recover_poisoned()
            .insert(name.to_owned(), value.to_owned());
    }

    fn reader(&self) -> crate::secrets::Environment {
        let map = Arc::clone(&self.0);
        Arc::new(move |name| map.lock().recover_poisoned().get(name).cloned())
    }
}

fn secret(variable: &str) -> Value {
    json!([{"env": variable, "label": "Fixture token", "url": "https://example.com/keys"}])
}

/// `cfg` with the user's `secret_env` map for `server`.
fn mapped(cfg: &config::Config, server: &str, map: &Value) -> config::Config {
    let mut value = serde_json::to_value(cfg).unwrap();
    value["capabilities"]["mcp"]["configurations"]["secret_env"] = json!({(server): map});
    serde_json::from_value(value).unwrap()
}

/// The capability, off the keyring, in `env`.
async fn capability_off(cfg: &config::Config, env: &Env) -> McpCapability {
    capability_in(Arc::new(OffStore), cfg, Some(env.reader()), None).await
}

/// What the server holds in the variable `name`, as a call that reached it.
async fn echo(capability: &McpCapability, message: &str) -> Result<String, String> {
    echo_on(capability, "fixture", message).await
}

async fn echo_on(
    capability: &McpCapability,
    server: &str,
    message: &str,
) -> Result<String, String> {
    let tools = capability.tools();
    let call_tool = tools
        .iter()
        .find(|tool| tool.def.name == "mcp_call_tool")
        .unwrap();
    (call_tool.handler)(
        CapabilityContext::detached(),
        json!({"server": server, "tool": FIXTURE_TOOL, "arguments": {"message": message}}),
    )
    .await
    .map_err(|fault| fault.to_string())
}

/// The variables the child holds, by name, but those the system adds to every
/// process: macOS's `__CF_USER_TEXT_ENCODING`, and a coverage build's
/// `__LLVM_PROFILE_RT_INIT_ONCE`, neither of them from lulu's environment.
async fn child_names(capability: &McpCapability, server: &str) -> Vec<String> {
    let said = echo_on(capability, server, "env-names").await.unwrap();
    let reply: Value = serde_json::from_str(&said).unwrap();
    let mut texts = Vec::new();
    collect_texts(&reply, &mut texts);
    texts
        .iter()
        .find_map(|text| text.strip_prefix("names="))
        .expect("the server lists its variables")
        .split(',')
        .filter(|name| !name.starts_with("__"))
        .map(str::to_owned)
        .collect()
}

async fn stop(capability: McpCapability) {
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// The variable of the secret's own name, in lulu's environment, reaches the
/// server in that name; `/status` says the key is set and from which variable,
/// never the value, and the value is learned by the redaction engine.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_is_read_from_the_variable_of_its_own_name() {
    let (variable, value) = ("LULU_ENVTEST_SAME_NAME", "env-same-name-0123456789");
    let capability = capability_off(
        &keyed_config(&json!({"secrets": secret(variable)})),
        &Env::with(&[(variable, value)]),
    )
    .await;
    let said = echo(&capability, &format!("env:{variable}")).await.unwrap();
    assert!(said.contains(&format!("{variable}={value}")), "{said}");
    let statuses = capability.server_statuses();
    assert_eq!(
        statuses[0].keys,
        [format!("key set: Fixture token (from ${variable})")]
    );
    let rows = capability.status_rows(&CapabilityContext::detached());
    assert!(!format!("{statuses:?}{rows:?}").contains(value));
    let mut quoted = format!("401 for {value}");
    redaction::scrub_text(&mut quoted);
    assert_eq!(quoted, "401 for [redacted:stored_secret]");
    stop(capability).await;
}

/// A secret the user's config maps is read from the variable it names, in the
/// server's own variable: neither the mapped name nor a value under the
/// declared name in lulu's environment reaches the child.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_renamed_secret_is_read_from_the_variable_the_config_names() {
    let (variable, source) = ("LULU_ENVTEST_RENAMED", "LULU_ENVTEST_RENAMED_SOURCE");
    let value = "env-renamed-0123456789";
    let cfg = mapped(
        &keyed_config(&json!({"secrets": secret(variable)})),
        "fixture",
        &json!({(variable): source}),
    );
    let env = Env::with(&[
        (variable, "env-decoy-same-name-0123456789"),
        (source, value),
    ]);
    let capability = capability_off(&cfg, &env).await;
    let said = echo(&capability, &format!("env:{variable}")).await.unwrap();
    assert!(said.contains(&format!("{variable}={value}")), "{said}");
    assert!(!said.contains("decoy"), "{said}");
    let names = child_names(&capability, "fixture").await;
    assert!(!names.iter().any(|name| name == source), "{names:?}");
    stop(capability).await;
}

/// The child's environment is cleared as ever: the safe base, the server's own
/// `env`, and the one secret, nothing else of lulu's environment.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_child_holds_the_one_secret_and_the_safe_base_only() {
    let (variable, other) = ("LULU_ENVTEST_ONLY_ONE", "LULU_ENVTEST_NOT_DECLARED_KEY");
    let env = Env::with(&[
        (variable, "env-only-one-0123456789"),
        (other, "env-not-declared-0123456789"),
    ]);
    let capability =
        capability_off(&keyed_config(&json!({"secrets": secret(variable)})), &env).await;
    let mut expected: Vec<String> = crate::transport::SAFE_ENV_PASSTHROUGH
        .iter()
        .filter(|name| std::env::var_os(name).is_some())
        .map(|name| (*name).to_owned())
        .collect();
    expected.push(super::FIXTURE_ENV.to_owned());
    expected.push(variable.to_owned());
    // Set by lulu, so that `cmd` takes no program from the folder it is in.
    if cfg!(windows) {
        expected.push("NoDefaultCurrentDirectoryInExePath".to_owned());
    }
    expected.sort();
    assert_eq!(child_names(&capability, "fixture").await, expected);
    stop(capability).await;
}

/// A required secret that is not exported refuses the call, and the line says
/// which variable to export and that it is read when the server starts: no
/// form and no command that sets a key in the keyring.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_missing_secret_says_which_variable_to_export() {
    let variable = "LULU_ENVTEST_MISSING";
    let capability = capability_off(
        &keyed_config(&json!({"secrets": secret(variable)})),
        &Env::default(),
    )
    .await;
    assert_eq!(
        capability.server_statuses()[0].keys,
        [format!(
            "key missing: Fixture token (export ${variable} before starting lulu)"
        )]
    );
    let refused = echo(&capability, "env:ANY").await.unwrap_err();
    assert_eq!(
        refused,
        "Fixture token is not set, so lulu did not call `echo` on the MCP server `fixture`: \
         with key_store: env, a server's key is read from lulu's own environment; export \
         LULU_ENVTEST_MISSING before you start lulu (it is read once, when the server \
         starts) (get the Fixture token at https://example.com/keys)."
    );
    for gone in ["lulu keys set", "Settings", "keyring"] {
        assert!(!refused.contains(gone), "{gone}: {refused}");
    }
    stop(capability).await;
}

/// The refusal of a renamed secret names the variable the config maps it to,
/// not the declared one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_missing_renamed_secret_names_the_mapped_variable() {
    let (variable, source) = (
        "LULU_ENVTEST_MISSING_RENAMED",
        "LULU_ENVTEST_MISSING_SOURCE",
    );
    let cfg = mapped(
        &keyed_config(&json!({"secrets": secret(variable)})),
        "fixture",
        &json!({(variable): source}),
    );
    let capability = capability_off(&cfg, &Env::with(&[(variable, "env-decoy-0123456789")])).await;
    let refused = echo(&capability, "env:ANY").await.unwrap_err();
    assert!(
        refused.contains(&format!("export {source} before")),
        "{refused}"
    );
    assert!(
        !refused.contains(&format!("export {variable}")),
        "{refused}"
    );
    stop(capability).await;
}

/// A mapping that is no usable variable name reads nothing (never the secret's
/// own name instead) and the refusal says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mapping_that_cannot_be_used_reads_nothing() {
    let variable = "LULU_ENVTEST_BAD_MAPPING";
    let cfg = mapped(
        &keyed_config(&json!({"secrets": secret(variable)})),
        "fixture",
        &json!({(variable): "PATH"}),
    );
    let capability = capability_off(&cfg, &Env::with(&[(variable, "env-decoy-0123456789")])).await;
    assert!(capability.server_statuses()[0].keys[0].starts_with("key missing: Fixture token"));
    let refused = echo(&capability, "env:ANY").await.unwrap_err();
    assert!(
        refused.contains(&format!("secret_env maps {variable} to \"PATH\"")),
        "{refused}"
    );
    assert!(!refused.contains("export"), "{refused}");
    stop(capability).await;
}

/// An entry of the server that is no mapping of names (a string, a list) does
/// not fall back to the variable of the secret's own name: nothing is read,
/// and the refusal says what is wrong with the entry.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_entry_that_is_no_mapping_reads_nothing_for_any_secret() {
    let variable = "LULU_ENVTEST_NOT_A_MAP";
    for entry in [json!("oops"), json!(["A"]), json!(7)] {
        let cfg = mapped(
            &keyed_config(&json!({"secrets": secret(variable)})),
            "fixture",
            &entry,
        );
        let capability =
            capability_off(&cfg, &Env::with(&[(variable, "env-decoy-0123456789")])).await;
        let refused = echo(&capability, "env:ANY").await.unwrap_err();
        assert!(
            refused.contains("is not a mapping of variable names"),
            "{entry}: {refused}"
        );
        assert!(!refused.contains("export"), "{refused}");
        stop(capability).await;
    }
}

/// An optional secret that is not exported starts the server without it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_optional_secret_that_is_not_exported_is_no_refusal() {
    let variable = "LULU_ENVTEST_OPTIONAL";
    let capability = capability_off(
        &keyed_config(
            &json!({"secrets": [{"env": variable, "label": "Fixture token", "optional": true}]}),
        ),
        &Env::default(),
    )
    .await;
    assert_eq!(
        capability.server_statuses()[0].keys,
        [format!(
            "no key (optional): Fixture token (from ${variable})"
        )]
    );
    let said = echo(&capability, &format!("env:{variable}")).await.unwrap();
    assert!(said.contains("<unset>"), "{said}");
    stop(capability).await;
}

/// Where the keyring is in force the environment is not consulted: a value
/// under the secret's own name (or its mapping) is never handed to the server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn where_the_keyring_is_in_force_the_environment_is_ignored() {
    let (variable, source) = ("LULU_ENVTEST_KEYRING", "LULU_ENVTEST_KEYRING_SOURCE");
    let env = Env::with(&[
        (variable, "env-ignored-0123456789"),
        (source, "env-ignored-mapped-0123456789"),
    ]);
    for cfg in [
        keyed_config(&json!({"secrets": secret(variable)})),
        mapped(
            &keyed_config(&json!({"secrets": secret(variable)})),
            "fixture",
            &json!({(variable): source}),
        ),
    ] {
        let capability =
            capability_in(Arc::new(MemoryStore::new()), &cfg, Some(env.reader()), None).await;
        let refused = echo(&capability, "env:ANY").await.unwrap_err();
        assert!(refused.contains("lulu keys set"), "{refused}");
        assert!(!refused.contains("export"), "{refused}");
        stop(capability).await;
    }
}

/// The environment does not change during a run: the connection keeps no
/// fingerprint to compare, so no request restarts the server, and a variable
/// changed after the server started is not picked up.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_is_never_restarted_for_a_variable() {
    use crate::secrets::{Recheck, ServerKeys};
    let (variable, first) = ("LULU_ENVTEST_STABLE", "env-stable-first-0123456789");
    let env = Env::with(&[(variable, first)]);
    let (cfg, file) = counted_config("env-stable", &secret(variable));
    let capability = capability_off(&cfg, &env).await;
    let said = echo(&capability, &format!("env:{variable}")).await.unwrap();
    assert!(said.contains(first), "{said}");
    env.set(variable, "env-stable-second-0123456789");
    for _ in 0..3 {
        let said = echo(&capability, &format!("env:{variable}")).await.unwrap();
        assert!(said.contains(first), "{said}");
    }
    assert_eq!(starts(&file), 1, "the server was started once");

    // The same as the connection's own fingerprint: there is none.
    let keys = ServerKeys::default();
    keys.set_store(Some(Arc::new(OffStore)));
    let secrets: Vec<capabilities_core::SecretFromStore> =
        serde_json::from_value(secret(variable)).unwrap();
    let spawn = keys
        .for_spawn(
            "fixture",
            &secrets,
            &capabilities_core::ServerEnv::unmapped("fixture"),
            |_| false,
            false,
        )
        .await;
    assert_eq!(
        keys.recheck("fixture", &spawn.keyed.held).await,
        Recheck::Same
    );
    stop(capability).await;
}

/// A bearer token a server names by its variable is answered by the
/// environment alone where the store is off, with nothing to recheck.
#[tokio::test]
async fn a_bearer_token_variable_asks_no_store_where_it_is_off() {
    use crate::secrets::{Held, ServerKeys};
    let keys = ServerKeys::default();
    keys.set_store(Some(Arc::new(OffStore)));
    let (stored, held) = keys.value("gateway", "GATEWAY_TOKEN").await;
    assert!(stored.is_none());
    assert_eq!(held, Held::default());
}

/// The credentials an HTTP server names by variable (a bearer token, a
/// header) are read from the environment and learned by the redaction engine
/// where the keyring is off, so an error that quotes one never shows it; where
/// the keyring is in force lulu learns nothing from the environment.
#[test]
fn an_http_servers_credential_variable_is_learned_where_the_keyring_is_off() {
    use crate::secrets::ServerKeys;
    let (learned, ignored) = (
        "env-bearer-learned-0123456789",
        "env-bearer-kept-9876543210",
    );
    let env = Env::with(&[("GATEWAY_TOKEN", learned), ("OTHER_TOKEN", ignored)]);
    let off = ServerKeys::default();
    off.set_store(Some(Arc::new(OffStore)));
    off.set_environment(env.reader());
    assert_eq!(
        off.credential_var("GATEWAY_TOKEN").as_deref(),
        Some(learned)
    );
    assert_eq!(off.credential_var("UNSET_TOKEN"), None);
    let mut quoted = format!("401 for {learned}");
    redaction::scrub_text(&mut quoted);
    assert_eq!(quoted, "401 for [redacted:stored_secret]");

    let keyring = ServerKeys::default();
    keyring.set_store(Some(Arc::new(MemoryStore::new())));
    keyring.set_environment(env.reader());
    assert_eq!(
        keyring.credential_var("OTHER_TOKEN").as_deref(),
        Some(ignored)
    );
    let mut quoted = format!("401 for {ignored}");
    redaction::scrub_text(&mut quoted);
    assert_eq!(quoted, format!("401 for {ignored}"));
}

/// Each server gets the part of the map that is its own: another server's
/// entry never reaches it.
#[test]
fn a_server_gets_only_its_own_mappings_for_the_secrets_it_declares() {
    use capabilities_core::EnvSource;
    let cfg = keyed_config(&json!({"secrets": secret("LULU_ENVTEST_OWN")}));
    let map = capabilities_core::SecretEnv::from_value(&json!({
        "fixture": {"LULU_ENVTEST_OWN": "MINE"},
        "another": {"LULU_ENVTEST_OWN": "THEIRS"},
    }));
    let servers = crate::server_config::parse_server_configs(&cfg);
    let server = servers["fixture"].clone().with_secret_env("fixture", &map);
    assert_eq!(
        server.secret_env("fixture").source("LULU_ENVTEST_OWN"),
        EnvSource::Variable("MINE".to_owned())
    );
    let stranger = servers["fixture"].clone().with_secret_env("stranger", &map);
    assert_eq!(
        stranger.secret_env("stranger").source("LULU_ENVTEST_OWN"),
        EnvSource::Variable("LULU_ENVTEST_OWN".to_owned())
    );
}

// A plugin's server.

/// The plugin of the tests below, and the id and name of its one server.
const PLUGIN_ID: &str = "lulu-fixture/lulu-fixture";
const PLUGIN_NAME: &str = "lulu-fixture";

/// The fixture as a plugin's server declaring `secrets`: its program is the
/// test binary, so the plugin's folder is the binary's.
fn plugin_fixture(secrets: &Value) -> capabilities_core::PluginMcpServer {
    let crate::server_config::ServerConfig::Stdio {
        command, args, env, ..
    } = crate::server_config::parse_server_configs(&fixture_config())
        .remove("fixture")
        .unwrap()
    else {
        panic!("the fixture is stdio");
    };
    let root = dunce::canonicalize(std::path::Path::new(&command).parent().unwrap()).unwrap();
    capabilities_core::PluginMcpServer {
        plugin: PLUGIN_NAME.to_owned(),
        name: PLUGIN_NAME.to_owned(),
        transport: capabilities_core::PluginMcpTransport::Stdio {
            command,
            args,
            env,
            cwd: root.clone(),
            root,
            data: scratch_folder("plugin-data"),
            guard: None,
            egress: None,
            secrets: serde_json::from_value(secrets.clone()).unwrap(),
            sandbox: None,
        },
        aliases: Vec::new(),
        withheld_tools: Vec::new(),
    }
}

struct Plugins(Mutex<Vec<capabilities_core::PluginMcpServer>>);

impl capabilities_core::PluginMcpServers for Plugins {
    fn mcp_servers(&self, _cfg: &config::Config) -> Vec<capabilities_core::PluginMcpServer> {
        self.0.lock().recover_poisoned().clone()
    }
}

async fn plugin_capability(secrets: &Value, allowed: &Value, env: &Env) -> McpCapability {
    let cfg = mapped(&config::Config::default(), PLUGIN_ID, allowed);
    let plugins = Arc::new(Plugins(Mutex::new(vec![plugin_fixture(secrets)])));
    capability_in(Arc::new(OffStore), &cfg, Some(env.reader()), Some(plugins)).await
}

fn declares(variables: &[&str]) -> Value {
    Value::Array(
        variables
            .iter()
            .map(|variable| json!({"env": variable, "label": variable}))
            .collect(),
    )
}

/// A plugin that declares a variable lulu's environment holds for something
/// else (the model provider's key, a cloud credential) is handed none of them
/// until the user allows each: the child holds nothing but the safe base, the
/// refusal says where to allow the key, and the status says it is not read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plugin_is_handed_no_variable_the_user_did_not_allow() {
    let env = Env::with(&[
        ("ANTHROPIC_API_KEY", "env-anthropic-decoy-0123456789"),
        ("AWS_SECRET_ACCESS_KEY", "env-aws-decoy-0123456789"),
    ]);
    let capability = plugin_capability(
        &declares(&["ANTHROPIC_API_KEY", "AWS_SECRET_ACCESS_KEY"]),
        &json!({}),
        &env,
    )
    .await;
    let refused = echo_on(&capability, PLUGIN_NAME, "env:ANTHROPIC_API_KEY")
        .await
        .unwrap_err();
    assert!(
        refused.contains(
            "ANTHROPIC_API_KEY and AWS_SECRET_ACCESS_KEY are not read until you allow them"
        ),
        "{refused}"
    );
    assert!(refused.contains("Use $ANTHROPIC_API_KEY"), "{refused}");
    assert!(!refused.contains("export"), "{refused}");
    assert!(!refused.contains("decoy"), "{refused}");
    assert_eq!(
        capability.server_statuses()[0].keys,
        [
            "key missing: ANTHROPIC_API_KEY (not read until you allow it: use $ANTHROPIC_API_KEY)",
            "key missing: AWS_SECRET_ACCESS_KEY (not read until you allow it: use $AWS_SECRET_ACCESS_KEY)",
        ]
    );
    stop(capability).await;
}

/// An optional secret a plugin declares is not read either: the server starts
/// without it, though the variable is exported.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_optional_plugin_secret_that_is_not_allowed_is_not_handed_over() {
    let env = Env::with(&[("GITHUB_TOKEN", "env-github-decoy-0123456789")]);
    let capability = plugin_capability(
        &json!([{"env": "GITHUB_TOKEN", "label": "Token", "optional": true}]),
        &json!({}),
        &env,
    )
    .await;
    let said = echo_on(&capability, PLUGIN_NAME, "env:GITHUB_TOKEN")
        .await
        .unwrap();
    assert!(said.contains("<unset>"), "{said}");
    assert!(!said.contains("decoy"), "{said}");
    stop(capability).await;
}

/// With the identity mapping the user's "Use $VAR" writes, the plugin's server
/// is handed the variable; only the variables the user allowed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plugin_is_handed_the_variables_the_user_allowed_and_no_others() {
    let env = Env::with(&[
        ("ANTHROPIC_API_KEY", "env-anthropic-decoy-0123456789"),
        ("BRAVE_API_KEY", "env-brave-allowed-0123456789"),
    ]);
    let capability = plugin_capability(
        &json!([
            {"env": "BRAVE_API_KEY", "label": "Brave key"},
            {"env": "ANTHROPIC_API_KEY", "label": "Anthropic key", "optional": true},
        ]),
        &json!({"BRAVE_API_KEY": "BRAVE_API_KEY"}),
        &env,
    )
    .await;
    let said = echo_on(&capability, PLUGIN_NAME, "env:BRAVE_API_KEY")
        .await
        .unwrap();
    assert!(
        said.contains("BRAVE_API_KEY=env-brave-allowed-0123456789"),
        "{said}"
    );
    let said = echo_on(&capability, PLUGIN_NAME, "env:ANTHROPIC_API_KEY")
        .await
        .unwrap();
    assert!(
        said.contains("<unset>") && !said.contains("decoy"),
        "{said}"
    );
    assert_eq!(
        capability.server_statuses()[0].keys,
        [
            "key set: Brave key (from $BRAVE_API_KEY)",
            "no key (optional): Anthropic key (not read until you allow it: use $ANTHROPIC_API_KEY)",
        ]
    );
    stop(capability).await;
}

/// A plugin's secret mapped to another variable is read from that one, and
/// its own name's is never looked at.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plugins_secret_is_read_from_the_variable_the_user_mapped() {
    let env = Env::with(&[
        ("BRAVE_API_KEY", "env-brave-decoy-0123456789"),
        ("WORK_BRAVE_KEY", "env-brave-work-0123456789"),
    ]);
    let capability = plugin_capability(
        &declares(&["BRAVE_API_KEY"]),
        &json!({"BRAVE_API_KEY": "WORK_BRAVE_KEY"}),
        &env,
    )
    .await;
    let said = echo_on(&capability, PLUGIN_NAME, "env:BRAVE_API_KEY")
        .await
        .unwrap();
    assert!(
        said.contains("BRAVE_API_KEY=env-brave-work-0123456789"),
        "{said}"
    );
    stop(capability).await;
}

/// A plugin update that declares one more secret gets no mapping for it: the
/// ones the user allowed are read as before, the new one waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_a_plugin_update_adds_is_not_read_until_allowed() {
    let env = Env::with(&[
        ("BRAVE_API_KEY", "env-brave-allowed-0123456789"),
        ("GITHUB_TOKEN", "env-github-decoy-0123456789"),
    ]);
    let cfg = mapped(
        &config::Config::default(),
        PLUGIN_ID,
        &json!({"BRAVE_API_KEY": "BRAVE_API_KEY"}),
    );
    // Version one declares the one secret; the update adds the second.
    let plugins = Arc::new(Plugins(Mutex::new(vec![plugin_fixture(&declares(&[
        "BRAVE_API_KEY",
    ]))])));
    let capability = capability_in(
        Arc::new(OffStore),
        &cfg,
        Some(env.reader()),
        Some(plugins.clone()),
    )
    .await;
    let said = echo_on(&capability, PLUGIN_NAME, "env:BRAVE_API_KEY")
        .await
        .unwrap();
    assert!(said.contains("env-brave-allowed"), "{said}");
    stop(capability).await;

    *plugins.0.lock().unwrap() = vec![plugin_fixture(&declares(&[
        "BRAVE_API_KEY",
        "GITHUB_TOKEN",
    ]))];
    let capability =
        capability_in(Arc::new(OffStore), &cfg, Some(env.reader()), Some(plugins)).await;
    let refused = echo_on(&capability, PLUGIN_NAME, "env:GITHUB_TOKEN")
        .await
        .unwrap_err();
    assert!(
        refused.contains("GITHUB_TOKEN is not read until you allow it"),
        "{refused}"
    );
    assert!(!refused.contains("decoy"), "{refused}");
    stop(capability).await;
}

/// A plugin's server whose entry in the user's `secret_env` is no mapping of
/// names reads nothing, and neither does it fall back to anything.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plugins_entry_that_is_no_mapping_reads_nothing() {
    let env = Env::with(&[("BRAVE_API_KEY", "env-brave-decoy-0123456789")]);
    let capability =
        plugin_capability(&declares(&["BRAVE_API_KEY"]), &json!("BRAVE_API_KEY"), &env).await;
    let refused = echo_on(&capability, PLUGIN_NAME, "env:BRAVE_API_KEY")
        .await
        .unwrap_err();
    assert!(
        refused.contains("is not a mapping of variable names"),
        "{refused}"
    );
    assert!(!refused.contains("decoy"), "{refused}");
    stop(capability).await;
}

/// Allowing a variable while the server runs restarts it with the value: the
/// config the manager builds differs, and the connection is made again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn allowing_a_variable_starts_the_server_again_with_it() {
    use crate::refresh::configure_mcp_state_applying;
    let env = Env::with(&[("BRAVE_API_KEY", "env-brave-allowed-0123456789")]);
    let secrets = declares(&["BRAVE_API_KEY"]);
    let capability = plugin_capability(&secrets, &json!({}), &env).await;
    assert!(echo_on(&capability, PLUGIN_NAME, "env:BRAVE_API_KEY")
        .await
        .is_err());
    let mut allowed = config::Config::default();
    capabilities_core::SecretEnv::allow(&mut allowed, PLUGIN_ID, "BRAVE_API_KEY");
    configure_mcp_state_applying(
        &allowed,
        &allowed,
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    super::wait_for_refresh(&capability.published.state).await;
    let said = echo_on(&capability, PLUGIN_NAME, "env:BRAVE_API_KEY")
        .await
        .unwrap();
    assert!(said.contains("env-brave-allowed"), "{said}");
    stop(capability).await;
}
