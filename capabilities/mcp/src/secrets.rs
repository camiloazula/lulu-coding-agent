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
//! with a line that says where to set the key. An optional one only says
//! `no key (optional)`. What a spawn found is kept with the connection it
//! made, so another spawn of the same server (a test connection, a race)
//! never speaks for it.
//!
//! Where the person left the OS keyring off (`key_store: env`) there is no
//! store to read: each declared secret `VAR` is read from lulu's own
//! environment, from the variable `VAR` (for a server the user configured) or the one the user's config maps it
//! to (`secret_env`, [`capabilities_core::SecretEnv`]), as the server spawns;
//! a plugin's server reads no variable the user's `secret_env` does not name
//! for it (the entry is the user's consent: lulu's environment holds keys that
//! are not the plugin's to ask for). The value is set in that one child's
//! environment, learned by the redaction engine and kept nowhere, as a
//! keyring's is. A required one that is not
//! exported refuses the connection's calls with a line that says which
//! variable to export. The environment does not change during a run, so such
//! a connection keeps no fingerprints ([`Held`]) and is never restarted for a
//! key.
//!
//! A key changes while the server runs: the person saves a new one, sets a
//! missing one or forgets one, in a frontend or with `lulu keys` from another
//! process. So each connection also keeps what every entry it read held, as a
//! fingerprint ([`Held`]), and every request that may reach the vendor reads
//! the entries again first ([`ServerKeys::recheck`]): when one differs, the
//! server is started again with what the store holds now. A read that fails
//! says nothing about the entries, so it keeps the running connection.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{EnvSource, SecretFromStore, ServerEnv};
use config::credentials::{CredentialStore, ExposeSecret as _, SecretString};
use sha2::{Digest as _, Sha256};

/// What one spawn found for each secret a server declares.
pub(super) type Found = Vec<(SecretFromStore, bool)>;

/// How long a request waits for the store to say whether its server's keys
/// changed. A read that takes longer (a keyring waiting on an unlock dialog)
/// keeps the running connection, and goes on alone.
pub(super) const RECHECK_TIMEOUT: Duration = Duration::from_secs(2);

/// A fingerprint of a value read from the store: what tells the value
/// changed since, without keeping a second copy of it.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Fingerprint([u8; 32]);

impl Fingerprint {
    fn of(value: &SecretString) -> Self {
        Self(Sha256::digest(value.expose_secret().as_bytes()).into())
    }
}

/// What the store entries one connection was made with held: each account
/// read, with a fingerprint of its value, or nothing when it kept none.
#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Held(Vec<(String, Option<Fingerprint>)>);

impl Held {
    fn of(accounts: &[String], values: &[Option<SecretString>]) -> Self {
        Self(
            accounts
                .iter()
                .zip(values)
                .map(|(account, value)| (account.clone(), value.as_ref().map(Fingerprint::of)))
                .collect(),
        )
    }

    fn accounts(&self) -> Vec<String> {
        self.0.iter().map(|(account, _)| account.clone()).collect()
    }
}

/// Whether each entry held a value: never the value, nor its fingerprint.
impl std::fmt::Debug for Held {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_list()
            .entries(
                self.0.iter().map(|(account, print)| {
                    (account, if print.is_some() { "set" } else { "none" })
                }),
            )
            .finish()
    }
}

/// What the spawn that made one connection read from the store: what it
/// found for each declared secret (what gates the connection's calls) and
/// what each entry held (what tells a key changed since).
#[derive(Clone, Default)]
pub(super) struct Keyed {
    pub(super) found: Found,
    pub(super) held: Held,
    /// Where each of `found` was read from, where the store is off by choice
    /// (the environment): one per entry, in its order. Empty where the store
    /// answered.
    pub(super) sources: Vec<EnvSource>,
}

/// Whether the store still holds what a connection was made with.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Recheck {
    /// It does: the connection serves the request.
    Same,
    /// An entry differs: a value changed, one was set or one was forgotten.
    /// What the entries hold now.
    Changed(Held),
    /// The store could not say (a read failed, outlasted
    /// [`RECHECK_TIMEOUT`], or one for the server still runs past its own
    /// bound): the running connection serves the request.
    Unknown,
}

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
    pub(super) keyed: Keyed,
}

/// What answers for a variable of lulu's own environment: the process's, but
/// for a test, which names the variables it means and never touches the shared
/// process environment.
pub(super) type Environment = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// The credential store, and what each server's last spawn found in it.
#[derive(Default)]
pub(super) struct ServerKeys {
    store: RwLock<Option<Arc<dyn CredentialStore>>>,
    /// `None`: the process's own environment.
    environment: RwLock<Option<Environment>>,
    found: Mutex<BTreeMap<String, (Found, Vec<EnvSource>)>>,
    /// The servers whose recheck read is still running. A request beside one
    /// waits for it to end (so it never misses a change the other is about
    /// to restart the server for) and then reads the store itself; past the
    /// running read's own bound it waits no more and starts none beside it,
    /// which could stack a second keyring dialog.
    rechecking: Arc<Mutex<BTreeMap<String, Reading>>>,
}

impl ServerKeys {
    /// The store to read from: the client's, handed over with the other
    /// resources. With none, every declared secret is missing.
    pub(super) fn set_store(&self, store: Option<Arc<dyn CredentialStore>>) {
        *self.store.write().recover_poisoned() = store;
    }

    /// The environment variables are read from, in place of the process's own.
    #[cfg(test)]
    pub(super) fn set_environment(&self, environment: Environment) {
        *self.environment.write().recover_poisoned() = Some(environment);
    }

    /// The value of the variable `name` of lulu's environment, if it is set.
    pub(super) fn environment_var(&self, name: &str) -> Option<String> {
        let environment = self.environment.read().recover_poisoned().clone();
        match environment {
            Some(environment) => environment(name),
            None => std::env::var(name).ok(),
        }
    }

    /// The value of the variable `name` of lulu's environment that a server's
    /// own config names for its credentials (an HTTP server's
    /// `bearer_token_env` or `headers_from`). Where the keyring is off by
    /// choice the variable is the credential's only home, and a value lulu
    /// hands to a server is learned by the redaction engine, so it never shows
    /// in a request or a log.
    pub(super) fn credential_var(&self, name: &str) -> Option<String> {
        let value = self.environment_var(name);
        if let (Some(value), true) = (&value, self.off_because().is_some()) {
            redaction::learn_secret(value);
        }
        value
    }

    /// Why the store leaves the OS keyring alone by the person's choice
    /// (`key_store: env`): where it does, a server's secret is read from
    /// lulu's environment, which a refusal says, and no command or form that
    /// sets a key in the keyring can work.
    pub(super) fn off_because(&self) -> Option<String> {
        self.store()
            .and_then(|store| store.off_because().map(str::to_string))
    }

    fn store(&self) -> Option<Arc<dyn CredentialStore>> {
        self.store.read().recover_poisoned().clone()
    }

    /// Read the value kept under each of `accounts`, on a thread meant to wait
    /// (the keyring may block or ask the user). A value that cannot be read is
    /// missing, and why is logged without it.
    async fn read(&self, accounts: Vec<String>) -> Vec<Option<SecretString>> {
        let Some(store) = self.store() else {
            return accounts.iter().map(|_| None).collect();
        };
        // A store that is off by choice holds nothing to ask, and its refusal
        // is no news worth a warning for each read.
        if store.off_because().is_some() {
            return accounts.iter().map(|_| None).collect();
        }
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
    ///
    /// Where the store is off by choice, the values come from lulu's
    /// environment instead, each from the variable `mapped` says it is read
    /// from: the one of its own name for a server the user configured, only
    /// one the user mapped for a plugin's ([`Self::read_environment`]); and
    /// what the connection was made with is nothing to fingerprint.
    pub(super) async fn for_spawn(
        &self,
        id: &str,
        secrets: &[SecretFromStore],
        mapped: &ServerEnv,
        supplied: impl Fn(&str) -> bool,
        record: bool,
    ) -> Spawn {
        let accounts: Vec<String> = secrets.iter().map(|secret| secret.account(id)).collect();
        let (values, held) = if secrets.is_empty() {
            (Vec::new(), Held::default())
        } else if self.off_because().is_some() {
            (self.read_environment(id, secrets, mapped), Held::default())
        } else {
            let values = self.read(accounts.clone()).await;
            let held = Held::of(&accounts, &values);
            (values, held)
        };
        let sources: Vec<EnvSource> = if secrets.is_empty() || self.off_because().is_none() {
            Vec::new()
        } else {
            secrets
                .iter()
                .map(|secret| mapped.source_of(secret))
                .collect()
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
        let keyed = Keyed {
            found,
            held,
            sources,
        };
        if record {
            self.record(id, &keyed);
        }
        Spawn { env, keyed }
    }

    /// The value of each of `secrets` in lulu's own environment, where the
    /// store is off by choice: the variable `mapped` says it is read from. One
    /// that is unset or empty, that a plugin's server was not allowed to read
    /// (no variable of lulu's environment is looked at), or whose mapping
    /// cannot be used (which is logged, naming no value), is missing.
    fn read_environment(
        &self,
        id: &str,
        secrets: &[SecretFromStore],
        mapped: &ServerEnv,
    ) -> Vec<Option<SecretString>> {
        secrets
            .iter()
            .map(|secret| match mapped.source_of(secret) {
                EnvSource::Variable(variable) => self
                    .environment_var(&variable)
                    .filter(|value| !value.is_empty())
                    .map(SecretString::from),
                EnvSource::NotAllowed(_) => {
                    tracing::debug!(
                        mcp.server = id,
                        mcp.secret = secret.env.as_str(),
                        "a plugin's MCP server secret is not read: the user has not allowed it"
                    );
                    None
                }
                EnvSource::Unusable(why) => {
                    tracing::warn!(mcp.server = id, why, "an MCP server's secret is not read");
                    None
                }
            })
            .collect()
    }

    /// Keep `found` as what the server `id`'s status says of its secrets:
    /// at each spawn, and again when a connection is adopted, so the row is
    /// the running connection's when two spawns raced.
    pub(super) fn record(&self, id: &str, keyed: &Keyed) {
        let mut kept = self.found.lock().recover_poisoned();
        if keyed.found.is_empty() {
            kept.remove(id);
        } else {
            kept.insert(id.to_owned(), (keyed.found.clone(), keyed.sources.clone()));
        }
    }

    /// The value kept for the server `id`'s variable `env`, learned by the
    /// redaction engine: an HTTP server's `bearer_token_env`, which the store
    /// answers before the environment. What the entry held comes with it, for
    /// the connection made with it.
    pub(super) async fn value(&self, id: &str, env: &str) -> (Option<SecretString>, Held) {
        // Where the store is off by choice the token comes from the
        // environment alone, which does not change: nothing to fingerprint.
        if self.off_because().is_some() {
            return (None, Held::default());
        }
        let account = config::credentials::mcp_server_account(id, env);
        let value = self.read(vec![account.clone()]).await.pop().flatten();
        let held = Held::of(&[account], std::slice::from_ref(&value));
        if let Some(value) = &value {
            redaction::learn_secret(value.expose_secret());
        }
        (value, held)
    }

    /// Whether the store still holds what `held` says the connection to the
    /// server `id` was made with: one read of each entry, on a thread meant
    /// to wait, bounded by [`RECHECK_TIMEOUT`]. A value read that differs is
    /// learned by the redaction engine at once, as a spawn would. With no
    /// entries there is nothing to read.
    pub(super) async fn recheck(&self, id: &str, held: &Held) -> Recheck {
        if held.0.is_empty() {
            return Recheck::Same;
        }
        let Some(store) = self.store() else {
            // No store: every entry reads as none, as at a spawn.
            let now = Held(
                held.0
                    .iter()
                    .map(|(account, _)| (account.clone(), None))
                    .collect(),
            );
            return if now == *held {
                Recheck::Same
            } else {
                Recheck::Changed(now)
            };
        };
        let deadline = tokio::time::Instant::now() + RECHECK_TIMEOUT;
        let done = loop {
            let (until, mut ended) = {
                let mut running = self.rechecking.lock().recover_poisoned();
                if let Some(reading) = running.get(id) {
                    (reading.deadline.min(deadline), reading.ended.clone())
                } else {
                    let (ended, watch) = tokio::sync::watch::channel(());
                    running.insert(
                        id.to_owned(),
                        Reading {
                            deadline,
                            ended: watch,
                        },
                    );
                    break Rechecking {
                        running: Arc::clone(&self.rechecking),
                        id: id.to_owned(),
                        _ended: ended,
                    };
                }
            };
            // A read for the server is running: wait for it to end (nothing
            // is ever sent, so `changed` returns as its sender drops), then
            // read the store again. One that outlasts its own bound is left
            // alone, with no second read beside it.
            if tokio::time::timeout_at(until, ended.changed())
                .await
                .is_err()
            {
                tracing::debug!(
                    mcp.server = id,
                    "a read of an MCP server's secrets is still running; the running connection serves the request"
                );
                return Recheck::Unknown;
            }
        };
        let accounts = held.accounts();
        let read = tokio::task::spawn_blocking(move || {
            let _done = done;
            let mut values = Vec::with_capacity(accounts.len());
            for account in &accounts {
                match store.get(account) {
                    Ok(value) => {
                        values.push(value.filter(|value| !value.expose_secret().is_empty()));
                    }
                    Err(error) => return Err((account.clone(), error)),
                }
            }
            Ok((accounts, values))
        });
        let (accounts, values) = match tokio::time::timeout_at(deadline, read).await {
            Ok(Ok(Ok(read))) => read,
            Ok(Ok(Err((account, error)))) => {
                tracing::debug!(
                    mcp.server = id,
                    mcp.account = account.as_str(),
                    reason = error.reason(),
                    "cannot read an MCP server's secret again; the running connection serves the request"
                );
                return Recheck::Unknown;
            }
            Ok(Err(_)) => {
                tracing::debug!(
                    mcp.server = id,
                    "the read of an MCP server's secrets failed; the running connection serves the request"
                );
                return Recheck::Unknown;
            }
            Err(_) => {
                tracing::debug!(
                    mcp.server = id,
                    timeout_ms = u64::try_from(RECHECK_TIMEOUT.as_millis()).unwrap_or(u64::MAX),
                    "the credential store did not answer in time; the running connection serves the request"
                );
                return Recheck::Unknown;
            }
        };
        let now = Held::of(&accounts, &values);
        if now == *held {
            return Recheck::Same;
        }
        for value in values.iter().flatten() {
            redaction::learn_secret(value.expose_secret());
        }
        Recheck::Changed(now)
    }

    /// What the server `id`'s status says of its secrets, one note each, as
    /// its last spawn found them; nothing before it spawned. Where the keys
    /// come from lulu's environment the note says from which variable, or that
    /// a plugin's key waits for the user to allow it.
    pub(super) fn notes(&self, id: &str) -> Vec<String> {
        self.found
            .lock()
            .recover_poisoned()
            .get(id)
            .map(|(found, sources)| {
                found
                    .iter()
                    .enumerate()
                    .map(|(at, (secret, set))| match sources.get(at) {
                        Some(source) => secret.env_note(source, *set),
                        None => secret.note(*set),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// A recheck read still running for one server: when the request that
/// started it stops waiting, and what tells a request beside it that it
/// ended (its sender drops).
struct Reading {
    deadline: tokio::time::Instant,
    ended: tokio::sync::watch::Receiver<()>,
}

/// Marks a server's recheck read as running until the read ends, on its own
/// thread, whether or not the request still waits for it; then wakes the
/// requests waiting beside it, as its sender drops after the mark is gone.
struct Rechecking {
    running: Arc<Mutex<BTreeMap<String, Reading>>>,
    id: String,
    _ended: tokio::sync::watch::Sender<()>,
}

impl Drop for Rechecking {
    fn drop(&mut self) {
        self.running.lock().recover_poisoned().remove(&self.id);
    }
}

/// Why a tool call of a server with a missing key gets this line instead of
/// the server's answer: which key, and where to set it. `plugin` is the plugin
/// that declared the server, `None` for one the user configured. The server
/// is told by its `name`; the command to set the key keeps its `id`, which the
/// account is made of. Where the OS keyring is off by the person's choice
/// (`off`: `key_store: env`), the key is read from lulu's environment, so the
/// line names the variable to export (`mapped`: what the user's config maps
/// each secret to) and says it is read when the server starts, instead of
/// sending them to a form and a command that both fail.
#[derive(Debug, Clone)]
pub(crate) struct SecretRefusal {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) plugin: Option<String>,
    /// The request refused: a tool's name, `read_resource` or `get_prompt`.
    pub(super) tool: String,
    pub(super) missing: Vec<SecretFromStore>,
    pub(super) off: Option<String>,
    pub(super) mapped: ServerEnv,
}

impl SecretRefusal {
    /// The line the request gets: which key, and where to set it.
    pub(crate) fn words(&self) -> String {
        let Self {
            id,
            name,
            plugin,
            tool,
            missing,
            off,
            mapped,
        } = self;
        let labels: Vec<&str> = missing.iter().map(|secret| secret.label.as_str()).collect();
        let is = if labels.len() == 1 { "is" } else { "are" };
        if let Some(why) = off {
            let mut variables = Vec::new();
            let mut awaiting = Vec::new();
            let mut problems = Vec::new();
            for secret in missing {
                match mapped.source_of(secret) {
                    EnvSource::Variable(variable) => variables.push(variable),
                    EnvSource::NotAllowed(variable) => awaiting.push(variable),
                    EnvSource::Unusable(problem) => problems.push(problem),
                }
            }
            let mut line = format!(
                "{} {is} not set, so lulu did not call `{tool}` on the MCP server `{name}`: with \
                 {why}, a server's key is read from lulu's own environment",
                labels.join(" and "),
            );
            if !variables.is_empty() {
                let _ = write!(line, "; {}", capabilities_core::export_words(&variables));
            }
            if !awaiting.is_empty() {
                let _ = write!(line, "; {}", capabilities_core::allow_words(&awaiting));
            }
            for secret in missing {
                if let Some(url) = &secret.url {
                    let _ = write!(line, " (get the {} at {url})", secret.label);
                }
            }
            line.push('.');
            for problem in problems {
                let _ = write!(line, " {problem}.");
            }
            return line;
        }
        let commands: Vec<String> = missing
            .iter()
            .map(|secret| format!("`lulu keys set \"{}\"`", secret.account(id)))
            .collect();
        let mut line = format!(
            "{} {} not set, so lulu did not call `{tool}` on the MCP server `{name}`: set {} in Settings › Integrations › {}, or run {}",
            labels.join(" and "),
            if labels.len() == 1 { "is" } else { "are" },
            if labels.len() == 1 { "it" } else { "them" },
            plugin.as_deref().unwrap_or(id),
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
}

impl std::fmt::Display for SecretRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.words())
    }
}

impl std::error::Error for SecretRefusal {}
