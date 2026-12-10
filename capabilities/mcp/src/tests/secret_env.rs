//! Where the OS keyring is off by choice (`key_store: env`), a server's
//! secrets are read from lulu's own environment as it spawns: the variable of
//! the secret's own name, or the one the user's config maps it to. Through the
//! real stdio transport, so the child's whole environment is seen.
//!
//! Each test names variables of its own: the process's environment is shared by
//! every test, and none of these values is ever printed.

use std::collections::BTreeMap;
use std::sync::Arc;

use capabilities_core::{Capability, CapabilityContext};
use config::credentials::{CredentialError, CredentialStore, MemoryStore, SecretString};
use serde_json::{json, Value};

use super::secrets::{capability_with, counted_config, echo, keyed_config, starts};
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

fn secret(variable: &str) -> Value {
    json!([{"env": variable, "label": "Fixture token", "url": "https://example.com/keys"}])
}

/// `cfg` with the user's `secret_env` map for the fixture server.
fn mapped(cfg: &config::Config, map: &Value) -> config::Config {
    let mut value = serde_json::to_value(cfg).unwrap();
    value["capabilities"]["mcp"]["configurations"]["secret_env"] = json!({"fixture": map});
    serde_json::from_value(value).unwrap()
}

fn set(variable: &str, value: &str) {
    std::env::set_var(variable, value);
}

/// The variables the child holds, by name.
async fn child_names(capability: &McpCapability) -> Vec<String> {
    let said = echo(capability, "env-names").await.unwrap();
    let reply: Value = serde_json::from_str(&said).unwrap();
    let mut texts = Vec::new();
    super::secrets::collect_texts(&reply, &mut texts);
    texts
        .iter()
        .find_map(|text| text.strip_prefix("names="))
        .expect("the server lists its variables")
        .split(',')
        .map(str::to_owned)
        .collect()
}

async fn stop(capability: McpCapability) {
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// The variable of the secret's own name, in lulu's environment, reaches the
/// server in that name; `/status` says the key is set and never the value, and
/// the value is learned by the redaction engine.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_is_read_from_the_variable_of_its_own_name() {
    let (variable, value) = ("LULU_ENVTEST_SAME_NAME", "env-same-name-0123456789");
    set(variable, value);
    let capability = capability_with(
        Arc::new(OffStore),
        &keyed_config(&json!({"secrets": secret(variable)})),
    )
    .await;
    let said = echo(&capability, &format!("env:{variable}")).await.unwrap();
    assert!(said.contains(&format!("{variable}={value}")), "{said}");
    let statuses = capability.server_statuses();
    assert_eq!(statuses[0].keys, ["key set: Fixture token"]);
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
    set(variable, "env-decoy-same-name-0123456789");
    set(source, value);
    let cfg = mapped(
        &keyed_config(&json!({"secrets": secret(variable)})),
        &json!({(variable): source}),
    );
    let capability = capability_with(Arc::new(OffStore), &cfg).await;
    let said = echo(&capability, &format!("env:{variable}")).await.unwrap();
    assert!(said.contains(&format!("{variable}={value}")), "{said}");
    assert!(!said.contains("decoy"), "{said}");
    let names = child_names(&capability).await;
    assert!(!names.iter().any(|name| name == source), "{names:?}");
    stop(capability).await;
}

/// The child's environment is cleared as ever: the safe base, the server's own
/// `env`, and the one secret, nothing else of lulu's environment.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_child_holds_the_one_secret_and_the_safe_base_only() {
    let (variable, other) = ("LULU_ENVTEST_ONLY_ONE", "LULU_ENVTEST_NOT_DECLARED_KEY");
    set(variable, "env-only-one-0123456789");
    set(other, "env-not-declared-0123456789");
    let capability = capability_with(
        Arc::new(OffStore),
        &keyed_config(&json!({"secrets": secret(variable)})),
    )
    .await;
    let mut expected: Vec<String> = crate::SAFE_ENV_PASSTHROUGH
        .iter()
        .filter(|name| std::env::var_os(name).is_some())
        .map(|name| (*name).to_owned())
        .collect();
    expected.push(super::FIXTURE_ENV.to_owned());
    expected.push(variable.to_owned());
    expected.sort();
    assert_eq!(child_names(&capability).await, expected);
    stop(capability).await;
}

/// A required secret that is not exported refuses the call, and the line says
/// which variable to export and that it is read when the server starts: no
/// form and no command that sets a key in the keyring.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_missing_secret_says_which_variable_to_export() {
    let variable = "LULU_ENVTEST_MISSING";
    std::env::remove_var(variable);
    let capability = capability_with(
        Arc::new(OffStore),
        &keyed_config(&json!({"secrets": secret(variable)})),
    )
    .await;
    assert_eq!(
        capability.server_statuses()[0].keys,
        ["key missing: Fixture token"]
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
    std::env::remove_var(source);
    set(variable, "env-decoy-0123456789");
    let cfg = mapped(
        &keyed_config(&json!({"secrets": secret(variable)})),
        &json!({(variable): source}),
    );
    let capability = capability_with(Arc::new(OffStore), &cfg).await;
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
    set(variable, "env-decoy-0123456789");
    let cfg = mapped(
        &keyed_config(&json!({"secrets": secret(variable)})),
        &json!({(variable): "PATH"}),
    );
    let capability = capability_with(Arc::new(OffStore), &cfg).await;
    assert_eq!(
        capability.server_statuses()[0].keys,
        ["key missing: Fixture token"]
    );
    let refused = echo(&capability, "env:ANY").await.unwrap_err();
    assert!(
        refused.contains(&format!("secret_env maps {variable} to \"PATH\"")),
        "{refused}"
    );
    assert!(!refused.contains("export"), "{refused}");
    stop(capability).await;
}

/// An optional secret that is not exported starts the server without it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_optional_secret_that_is_not_exported_is_no_refusal() {
    let variable = "LULU_ENVTEST_OPTIONAL";
    std::env::remove_var(variable);
    let capability = capability_with(
        Arc::new(OffStore),
        &keyed_config(
            &json!({"secrets": [{"env": variable, "label": "Fixture token", "optional": true}]}),
        ),
    )
    .await;
    assert_eq!(
        capability.server_statuses()[0].keys,
        ["no key (optional): Fixture token"]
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
    set(variable, "env-ignored-0123456789");
    set(source, "env-ignored-mapped-0123456789");
    for cfg in [
        keyed_config(&json!({"secrets": secret(variable)})),
        mapped(
            &keyed_config(&json!({"secrets": secret(variable)})),
            &json!({(variable): source}),
        ),
    ] {
        let capability = capability_with(Arc::new(MemoryStore::new()), &cfg).await;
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
    set(variable, first);
    let (cfg, file) = counted_config("env-stable", &secret(variable));
    let capability = capability_with(Arc::new(OffStore), &cfg).await;
    let said = echo(&capability, &format!("env:{variable}")).await.unwrap();
    assert!(said.contains(first), "{said}");
    set(variable, "env-stable-second-0123456789");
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
        .for_spawn("fixture", &secrets, &BTreeMap::new(), |_| false, false)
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

/// Each server gets the part of the map that is its own, for the variables it
/// declares: another server's entry, and a variable it does not declare, never
/// reach it.
#[test]
fn a_server_gets_only_its_own_mappings_for_the_secrets_it_declares() {
    let cfg = keyed_config(&json!({"secrets": secret("LULU_ENVTEST_OWN")}));
    let map = capabilities_core::SecretEnv::from_value(&json!({
        "fixture": {"LULU_ENVTEST_OWN": "MINE", "NOT_DECLARED": "OTHER"},
        "another": {"LULU_ENVTEST_OWN": "THEIRS"},
    }));
    let servers = crate::server_config::parse_server_configs(&cfg);
    let server = servers["fixture"].clone().with_secret_env("fixture", &map);
    assert_eq!(
        server.secret_env(),
        BTreeMap::from([("LULU_ENVTEST_OWN".to_owned(), "MINE".to_owned())])
    );
    let stranger = servers["fixture"].clone().with_secret_env("stranger", &map);
    assert!(stranger.secret_env().is_empty());
}
