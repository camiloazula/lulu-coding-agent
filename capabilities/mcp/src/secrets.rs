//! The secrets a server is owed from lulu's credential store.
//!
//! A server declares the variables it wants a credential in (a plugin's
//! `secrets` stanza, or `secrets` under a server the user configured); the
//! values live in the OS keyring under `mcp:<server>:<variable>`. They are read
//! here as the server spawns, set in that one child's environment, learned by
//! the redaction engine, and never written anywhere: not in a config, a log, a
//! status or the transcript. What a status says is whether each was found.
//!
//! A required secret that was missing at the spawn refuses every tool call,
//! resource read and prompt of that connection before it reaches the server,
//! with a line that says where to set the key; one set since is found by the
//! next call, which starts the server again with it. What a spawn found is
//! kept with the connection it made, so another spawn of the same server (a
//! test connection, a race) never speaks for it. An optional one only says
//! `no key (optional)`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use capabilities_core::SecretFromStore;
use config::credentials::{CredentialStore, ExposeSecret as _, SecretString};

/// What one spawn found for each secret a server declares.
pub(super) type Found = Vec<(SecretFromStore, bool)>;

/// The required secrets one spawn did not find: what refuses a call of the
/// connection that spawn made.
pub(super) fn missing(found: &Found) -> Vec<SecretFromStore> {
    found
        .iter()
        .filter(|(secret, set)| !set && !secret.optional)
        .map(|(secret, _)| secret.clone())
        .collect()
}

/// What a spawn read from the store: the variables to set in the child, and
/// what was found for each declared secret.
pub(super) struct Spawn {
    pub(super) env: Vec<(String, SecretString)>,
    pub(super) found: Found,
}

/// The credential store, and what each server's last spawn found in it.
#[derive(Default)]
pub(super) struct ServerKeys {
    store: RwLock<Option<Arc<dyn CredentialStore>>>,
    found: Mutex<BTreeMap<String, Found>>,
}

impl ServerKeys {
    /// The store to read from: the client's, handed over with the other
    /// resources. With none, every declared secret is missing.
    pub(super) fn set_store(&self, store: Option<Arc<dyn CredentialStore>>) {
        *self.store.write().unwrap_or_else(PoisonError::into_inner) = store;
    }

    fn store(&self) -> Option<Arc<dyn CredentialStore>> {
        self.store
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Read the value kept under each of `accounts`, on a thread meant to wait
    /// (the keyring may block or ask the user). A value that cannot be read is
    /// missing, and why is logged without it.
    async fn read(&self, accounts: Vec<String>) -> Vec<Option<SecretString>> {
        let Some(store) = self.store() else {
            return accounts.iter().map(|_| None).collect();
        };
        let count = accounts.len();
        tokio::task::spawn_blocking(move || {
            accounts
                .iter()
                .map(|account| match store.get(account) {
                    Ok(value) => value.filter(|value| !value.expose_secret().is_empty()),
                    Err(error) => {
                        tracing::warn!(
                            mcp.account = account.as_str(),
                            reason = error.reason(),
                            "cannot read an MCP server's secret from the credential store"
                        );
                        None
                    }
                })
                .collect()
        })
        .await
        .unwrap_or_else(|_| vec![None; count])
    }

    /// The values of `secrets` for the server `id` as it spawns: each found
    /// one with its variable, learned by the redaction engine, and what was
    /// found for each. `supplied` says whether the server's own config gives
    /// a variable another way (`env_from`), which then counts as found when
    /// the store has none. With `record`, what was found becomes the server's
    /// status until the connection is adopted ([`Self::record`]); a test
    /// connection, which never serves a call, does not record.
    pub(super) async fn for_spawn(
        &self,
        id: &str,
        secrets: &[SecretFromStore],
        supplied: impl Fn(&str) -> bool,
        record: bool,
    ) -> Spawn {
        let values = if secrets.is_empty() {
            Vec::new()
        } else {
            self.read(secrets.iter().map(|secret| secret.account(id)).collect())
                .await
        };
        let mut found = Vec::with_capacity(secrets.len());
        let mut env = Vec::new();
        for (secret, value) in secrets.iter().zip(values) {
            found.push((secret.clone(), value.is_some() || supplied(&secret.env)));
            if let Some(value) = value {
                redaction::learn_secret(value.expose_secret());
                env.push((secret.env.clone(), value));
            }
        }
        if record {
            self.record(id, &found);
        }
        Spawn { env, found }
    }

    /// Keep `found` as what the server `id`'s status says of its secrets:
    /// at each spawn, and again when a connection is adopted, so the row is
    /// the running connection's when two spawns raced.
    pub(super) fn record(&self, id: &str, found: &Found) {
        let mut kept = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        if found.is_empty() {
            kept.remove(id);
        } else {
            kept.insert(id.to_owned(), found.clone());
        }
    }

    /// The value kept for the server `id`'s variable `env`, learned by the
    /// redaction engine: an HTTP server's `bearer_token_env`, which the store
    /// answers before the environment.
    pub(super) async fn value(&self, id: &str, env: &str) -> Option<SecretString> {
        let account = config::credentials::mcp_server_account(id, env);
        let value = self.read(vec![account]).await.pop().flatten()?;
        redaction::learn_secret(value.expose_secret());
        Some(value)
    }

    /// What the server `id`'s status says of its secrets, one note each, as
    /// its last spawn found them; nothing before it spawned.
    pub(super) fn notes(&self, id: &str) -> Vec<String> {
        self.found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .map(|found| {
                found
                    .iter()
                    .map(|(secret, set)| secret.note(*set))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether the store keeps a value for each of `secrets` of the server
    /// `id` now: a key set since the server started.
    pub(super) async fn all_kept_now(&self, id: &str, secrets: &[SecretFromStore]) -> bool {
        self.read(secrets.iter().map(|secret| secret.account(id)).collect())
            .await
            .iter()
            .all(Option::is_some)
    }
}

/// The line a tool call of a server with a missing key gets instead of the
/// server's answer: which key, and where to set it. `plugin` is the plugin
/// that declared the server, `None` for one the user configured.
pub(super) fn refusal(
    id: &str,
    plugin: Option<&str>,
    tool: &str,
    missing: &[SecretFromStore],
) -> String {
    let labels: Vec<&str> = missing.iter().map(|secret| secret.label.as_str()).collect();
    let commands: Vec<String> = missing
        .iter()
        .map(|secret| format!("`lulu keys set \"{}\"`", secret.account(id)))
        .collect();
    let mut line = format!(
        "{} {} not set, so lulu did not call `{tool}` on the MCP server `{id}`: set {} in Settings › Integrations › {}, or run {}",
        labels.join(" and "),
        if labels.len() == 1 { "is" } else { "are" },
        if labels.len() == 1 { "it" } else { "them" },
        plugin.unwrap_or(id),
        commands.join(" and "),
    );
    for secret in missing {
        if let Some(url) = &secret.url {
            let _ = write!(line, " (get the {} at {url})", secret.label);
        }
    }
    line.push('.');
    line
}

/// Why the secrets a server the user configured declares cannot be used:
/// one breaks a rule of [`SecretFromStore::check`], names a variable the
/// server's literal `env` sets, or is named twice.
pub(super) fn config_problem(
    secrets: &[SecretFromStore],
    env: &BTreeMap<String, String>,
) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    secrets.iter().find_map(|secret| {
        if let Err(why) = secret.check() {
            return Some(format!("secret {}: {why}", secret.env));
        }
        if env.contains_key(&secret.env) {
            return Some(format!(
                "secret {} is also set in env, so it cannot come from the credential store",
                secret.env
            ));
        }
        (!seen.insert(secret.env.as_str()))
            .then(|| format!("secret {} is declared twice", secret.env))
    })
}
