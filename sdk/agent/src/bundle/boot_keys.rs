//! Provider keys at boot: fetch them from the OS keyring, and say once when a
//! config file still holds an `api_key:` line that is ignored.
//!
//! Runs once per start, on a blocking thread, before the agent is built and
//! before anything lists models (a Keychain prompt or an unlock dialog may
//! wait on the user). The outcome is a few one-time notices every frontend
//! shows in its own way: the TUI as system messages, one-shot on stderr, ACP
//! as a message at the start of the first reply.

use std::sync::Arc;

use crate::credentials::{
    hydrate_pair_for, CredentialError, CredentialStore, KeyRefusal, KeyringStore, MemoryStore,
    SecretString,
};
use crate::{Config, ProviderName};
use capabilities_core::sanitize_text;
use config::{IgnoredApiKeys, KeyStore, KeysInForce, SavedKeyStore, SavedKeyStoreProblem};

/// The environment variable that says, for one run, where provider keys are
/// kept; it wins over the saved `key_store` setting.
///
/// - `keyring`: the OS keyring, whatever the setting says.
/// - `memory`: keys in memory only, and nothing is read from or written to the
///   OS keyring. For a spawned `lulu` in a test, or a machine where the keyring
///   must not be touched. A key typed in a settings sheet is refused in this
///   mode (there is nowhere to keep it that outlives the process, and the file
///   must not claim it is in the keyring).
/// - `unavailable`: behaves as a machine with no OS keyring (for tests of that
///   path, and CI that must never reach one): nothing is stored and the keys
///   come from the environment.
///
/// The words are matched without regard to case or surrounding space, as
/// `key_store`'s are. Any other value is reported and the saved setting applies.
pub const KEYRING_ENV: &str = "LULU_KEYRING";

/// Where this process keeps provider keys.
pub struct KeySource {
    pub store: Arc<dyn CredentialStore>,
    /// Whether keys typed at run time can be kept: `false` in memory mode.
    writable: bool,
    /// One-time notices about how this source was chosen.
    warnings: Vec<String>,
    /// The model this run uses when it is not the config's (`--model`).
    selected: Option<crate::ModelRef>,
    /// What this source is, for the config to say ([`KeySource::in_force`]).
    in_force: KeysInForce,
}

impl KeySource {
    /// Where keys are kept in this run: `variable` (the client reads
    /// [`KEYRING_ENV`]) wins over `saved` (the user's own config's `key_store`).
    ///
    /// | variable | saved | keys |
    /// |---|---|---|
    /// | `memory` | any | in memory only, the OS keyring untouched |
    /// | `unavailable` | any | the environment, the OS keyring untouched |
    /// | `keyring` | any | the OS keyring |
    /// | unset or empty | `keyring` | the OS keyring |
    /// | unset or empty | `env` | the environment, the OS keyring untouched |
    /// | anything else | as the row of `saved` | and a notice that it is not recognised |
    ///
    /// Where the environment is the store, the OS keyring is never constructed:
    /// the store is one that answers unavailable ([`UnavailableStore`]). The
    /// service names the Lulu home in force (`credentials::service_for_home`):
    /// every home, the default one included, has one of its own, so a sandbox
    /// neither reads nor overwrites the user's keys. The SDK picks no location
    /// and reads no environment: the client chooses the home, the variable and
    /// the saved setting.
    pub fn choose(variable: Option<&str>, saved: KeyStore, service: String) -> Self {
        let mut warnings = Vec::new();
        // The words are the same whatever their case, as `key_store`'s are.
        let word = variable.map(|value| value.trim().to_ascii_lowercase());
        match word.as_deref() {
            Some("memory") => {
                return Self {
                    store: Arc::new(MemoryStore::new()),
                    writable: false,
                    warnings,
                    selected: None,
                    in_force: KeysInForce::Memory,
                };
            }
            Some("unavailable") => {
                return Self {
                    store: Arc::new(UnavailableStore {
                        service: Some(service),
                        off: None,
                        reason: format!("{KEYRING_ENV}=unavailable: no OS keyring is asked"),
                    }),
                    writable: true,
                    warnings,
                    selected: None,
                    in_force: KeysInForce::Env { by_variable: true },
                };
            }
            Some("keyring") => return Self::keyring(service, warnings),
            Some("") | None => {}
            Some(_) => {
                let other = sanitize_text(variable.unwrap_or_default());
                warnings.push(format!(
                    "{KEYRING_ENV}={other} is not recognised (use `keyring`, `memory` or \
                     `unavailable`); using the saved setting (key_store: {}).",
                    saved.as_str()
                ));
            }
        }
        match saved {
            KeyStore::Keyring => Self::keyring(service, warnings),
            KeyStore::Env => Self {
                store: Arc::new(UnavailableStore {
                    service: None,
                    off: Some("key_store: env"),
                    reason: "the OS keyring is off (key_store: env): keys come from the \
                             environment"
                        .to_string(),
                }),
                writable: true,
                warnings,
                selected: None,
                in_force: KeysInForce::Env { by_variable: false },
            },
        }
    }

    /// [`Self::choose`] for a setting read from the user's own config file
    /// ([`config::saved_key_store`]), with a notice for what was wrong with
    /// reading it: a file that cannot be read (the keyring is left alone), or a
    /// value that is not `keyring` or `env` (read as `keyring`).
    pub fn choose_saved(variable: Option<&str>, saved: &SavedKeyStore, service: String) -> Self {
        let mut source = Self::choose(variable, saved.store, service);
        if let Some(notice) = saved_notice(saved, source.in_force) {
            source.warnings.push(notice);
        }
        source
    }

    /// The OS keyring under `service`. The one place a [`KeyringStore`] is built.
    fn keyring(service: String, warnings: Vec<String>) -> Self {
        Self {
            store: Arc::new(KeyringStore::new(service)),
            writable: true,
            warnings,
            selected: None,
            in_force: KeysInForce::Keyring,
        }
    }

    /// Where this source keeps keys, as the config says it
    /// ([`Config::keys_in_force`]).
    pub fn in_force(&self) -> KeysInForce {
        self.in_force
    }

    /// Say which model this run uses when it is not the config's: it decides
    /// whether the keyring is probed.
    #[must_use]
    pub fn selecting(mut self, selected_model: Option<crate::ModelRef>) -> Self {
        self.selected = selected_model;
        self
    }

    /// The store a running session writes keys to: the keyring, or in memory
    /// mode one that refuses ("no OS keyring is available") so a key typed in
    /// a settings sheet fails loudly instead of being marked as kept in a file.
    pub fn run_store(&self) -> Arc<dyn CredentialStore> {
        if self.writable {
            Arc::clone(&self.store)
        } else {
            Arc::new(MemoryModeStore)
        }
    }

    /// The warnings about how this source was chosen: a `LULU_KEYRING` it does
    /// not know, a `key_store` that could not be read or is not recognised.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
}

/// The notice for what was wrong with reading the saved `key_store`, if
/// anything. The text of the file is untrusted, so it passes through the
/// sanitiser.
fn saved_notice(saved: &SavedKeyStore, in_force: KeysInForce) -> Option<String> {
    let notice = match saved.problem.as_ref()? {
        SavedKeyStoreProblem::Unreadable => {
            let effect = if in_force == (KeysInForce::Env { by_variable: false }) {
                "keys come from the environment only (key_store: env) until it is fixed"
            } else {
                "the saved choice is not known"
            };
            format!("Your config file cannot be read as YAML, so {effect}.")
        }
        SavedKeyStoreProblem::Unrecognised(value) => {
            let shown: String = sanitize_text(value).chars().take(40).collect();
            format!(
                "key_store: {shown} is not recognised (use `keyring` or `env`); it is read as \
                 `keyring`, the OS keyring."
            )
        }
    };
    Some(sanitize_text(&notice).into_owned())
}

/// The store a memory-mode session writes keys to: it takes none, and says why.
struct MemoryModeStore;

impl MemoryModeStore {
    fn refusal() -> CredentialError {
        CredentialError::Off(format!(
            "{KEYRING_ENV}=memory keeps keys in memory only; unset it to save a key"
        ))
    }
}

impl CredentialStore for MemoryModeStore {
    fn get(&self, _account: &str) -> Result<Option<SecretString>, CredentialError> {
        Err(Self::refusal())
    }

    fn set(&self, _account: &str, _secret: &SecretString) -> Result<(), CredentialError> {
        Err(Self::refusal())
    }

    fn delete(&self, _account: &str) -> Result<(), CredentialError> {
        Err(Self::refusal())
    }

    fn is_available(&self) -> bool {
        false
    }

    fn off_because(&self) -> Option<&str> {
        Some("LULU_KEYRING=memory")
    }
}

/// A store with no OS keyring behind it, by choice (`key_store: env`,
/// `LULU_KEYRING=unavailable`): nothing is stored, and every call answers
/// unavailable with the reason, so the keyring is never constructed or touched.
/// With `LULU_KEYRING=unavailable` it still names the service the real keyring
/// would have been asked for, as a [`KeyringStore`] does when its platform has
/// no keyring running, so `/status` and a spawned test can see which home's
/// service a run would use; `key_store: env` names none.
struct UnavailableStore {
    service: Option<String>,
    /// Why the keyring is off by the person's choice (`key_store: env`); `None`
    /// for `LULU_KEYRING=unavailable`, which stands in for a machine with none
    /// and answers as one.
    off: Option<&'static str>,
    reason: String,
}

impl UnavailableStore {
    fn refusal(&self) -> CredentialError {
        if self.off.is_some() {
            CredentialError::Off(self.reason.clone())
        } else {
            CredentialError::Unavailable(self.reason.clone())
        }
    }
}

impl CredentialStore for UnavailableStore {
    fn get(&self, _account: &str) -> Result<Option<SecretString>, CredentialError> {
        Err(self.refusal())
    }

    fn set(&self, _account: &str, _secret: &SecretString) -> Result<(), CredentialError> {
        Err(self.refusal())
    }

    fn delete(&self, _account: &str) -> Result<(), CredentialError> {
        Err(self.refusal())
    }

    fn is_available(&self) -> bool {
        false
    }

    fn accounts(&self) -> Result<Option<Vec<String>>, CredentialError> {
        Err(self.refusal())
    }

    fn keyring_service(&self) -> Option<&str> {
        self.service.as_deref()
    }

    fn off_because(&self) -> Option<&str> {
        self.off
    }
}

/// The one-time notice for each config file that still holds an `api_key:`
/// under a provider. The line does nothing: a key is read from the OS keyring
/// only, and lulu never reads, moves or copies it. A project file is never
/// written by lulu, so the person removes the line; the global file is saved by
/// lulu, and the line goes with its next save (the start that announces it
/// never saves that file). The text is untrusted (it holds a path and names
/// from a file), so it passes through the sanitiser.
pub fn ignored_key_notices(ignored: &[IgnoredApiKeys]) -> Vec<String> {
    ignored
        .iter()
        .map(|file| {
            let names: Vec<&str> = file.providers.iter().map(ProviderName::as_str).collect();
            let what = format!(
                "`api_key` in {} ({}) is ignored",
                crate::present::text::path_text(&file.path),
                names.join(", ")
            );
            let notice = if file.global {
                format!(
                    "{what}: lulu does not read it, and drops the line the next time it saves \
                     this file. Enter the key in /provider."
                )
            } else {
                format!("{what}; enter the key in /provider and remove the line.")
            };
            sanitize_text(&notice).into_owned()
        })
        .collect()
}

/// The one-time notices about where provider keys may come from: one for each
/// provider whose key a project config took away (it changed where the provider
/// sends its key, or which variable becomes it: `Config::withheld_keys_in_use`)
/// and that had a key to take, one for a project's `api_key_env` that lulu
/// ignored without taking a key, and one for an `api_key_env` that is no valid
/// variable name; except those `known_cfg` (the config in force before a reload)
/// already had. The text holds a path from a project file, so it passes through
/// the sanitiser; provider names are validated `ProviderName`s and a variable
/// name from a file is never shown.
pub fn withheld_key_notices(
    cfg: &Config,
    global_cfg: &Config,
    known_cfg: Option<&Config>,
) -> Vec<String> {
    let mut notices = withheld_notices(cfg, global_cfg, known_cfg);
    notices.extend(key_variable_notices(cfg, global_cfg, known_cfg));
    notices.extend(refused_key_notices(cfg, known_cfg));
    notices
}

/// The settings a project changed, as a phrase: `base_url`, or `base_url and protocol`.
pub fn settings_words(changed: &[&str]) -> String {
    match changed.split_last() {
        None => String::new(),
        Some((last, [])) => (*last).to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// The notice for `provider` alone when a project config took its key away and
/// it had one to lose, whether or not it was announced before: what `/provider`
/// says when a key is saved for a provider whose key is withheld.
pub fn withheld_key_notice_for(
    cfg: &Config,
    global_cfg: &Config,
    provider: &ProviderName,
) -> Option<String> {
    withheld_entries(cfg, global_cfg, None)
        .into_iter()
        .find_map(|(name, notice)| (name == provider).then_some(notice))
}

/// The notices of saved keys that were found and not used: the entry in the
/// keyring says the key was entered for another address than the provider has
/// now, or is not in the format lulu writes (`Config::refused_keys`). Said once
/// for each provider, except those `known_cfg` (the config in force before a reload)
/// already refused. A refusal is the keyring entry against the user's own file
/// ([`hydrate_pair_for`] checks the global document), so it is never a project's
/// doing, and a withheld notice cannot name a provider that has no saved entry
/// to refuse (that one is said for a key that was held, this one for a saved
/// key that was not). Both can appear for a provider whose saved entry is
/// refused while a key from the environment (a legacy name's variable) is
/// withheld by a project: two different keys, and both notices are true. The key and what the entry holds are never
/// shown; the provider's name is a validated `ProviderName`, and the text still
/// passes through the sanitiser.
fn refused_key_notices(cfg: &Config, known_cfg: Option<&Config>) -> Vec<String> {
    cfg.held_keys
        .refused_keys
        .iter()
        .filter(|(name, refusal)| {
            known_cfg.is_none_or(|known_cfg| {
                known_cfg.held_keys.refused_keys.get(*name) != Some(*refusal)
            })
        })
        .map(|(name, refusal)| {
            let why = match refusal {
                KeyRefusal::OtherAddress => "was entered for a different address",
                KeyRefusal::Unreadable => "is not in a format lulu can read",
                KeyRefusal::NewerLulu => "was written by a newer lulu",
            };
            let advice = match refusal {
                KeyRefusal::NewerLulu => "Update lulu, or enter the key again in /provider.",
                _ => "Enter it again in /provider.",
            };
            let notice = format!("The saved key for {name} {why}, so it was not used. {advice}");
            sanitize_text(&notice).into_owned()
        })
        .collect()
}

/// [`withheld_key_notices`]'s notices of withheld keys.
fn withheld_notices(cfg: &Config, global_cfg: &Config, known_cfg: Option<&Config>) -> Vec<String> {
    withheld_entries(cfg, global_cfg, known_cfg)
        .into_iter()
        .map(|(_, notice)| notice)
        .collect()
}

/// Each withheld provider that had a key to lose (and `known_cfg` did not already
/// have withheld), with its notice.
fn withheld_entries<'a>(
    cfg: &'a Config,
    global_cfg: &Config,
    known_cfg: Option<&Config>,
) -> Vec<(&'a ProviderName, String)> {
    cfg.withheld_keys_in_use(global_cfg)
        .into_iter()
        // A key withheld from a flag's address (no file) is for the flag's
        // caller to say.
        .filter(|(_, withheld)| !withheld.file.as_os_str().is_empty())
        .filter(|(name, _)| {
            known_cfg.is_none_or(|known_cfg| known_cfg.key_withheld(name).is_none())
        })
        .map(|(name, withheld)| {
            let notice = format!(
                "{} changes the {} of {name}, so the key held for {name} was not used. Set them \
                 in your own config file, or give this project a provider of its own.",
                crate::present::text::path_text(&withheld.file),
                settings_words(&withheld.changed)
            );
            (name, sanitize_text(&notice).into_owned())
        })
        .collect()
}

/// The notices about `api_key_env` that are not about a withheld key: a
/// project's setting lulu ignores (never honoured: it would read a variable of
/// the user's environment into a key sent where the project chose), and a name
/// in the user's own config that is no environment variable name.
fn key_variable_notices(
    cfg: &Config,
    global_cfg: &Config,
    known_cfg: Option<&Config>,
) -> Vec<String> {
    let asked_before = |provider: &ProviderName, text: &str| {
        known_cfg.is_some_and(|known_cfg| {
            known_cfg
                .providers
                .get(provider)
                .and_then(|section| section.project_api_key_env.as_ref())
                .is_some_and(|asked| asked.name == text)
        })
    };
    let ignored = cfg
        .ignored_project_key_variables(global_cfg)
        .into_iter()
        .filter(|(provider, asked)| !asked_before(provider, &asked.name))
        .map(|(provider, asked)| {
            let whose = asked.file.as_ref().map_or_else(
                || "A project config".to_string(),
                |file| crate::present::text::path_text(file),
            );
            format!(
                "{whose} sets api_key_env for {provider}, which lulu ignores: which environment \
                 variable becomes a key is set in your own config file only."
            )
        });
    let invalid = cfg
        .invalid_key_variables()
        .into_iter()
        .filter(|provider| known_cfg.is_none_or(|known_cfg| !known_cfg.invalid_key_variables().contains(provider)))
        .map(|provider| {
            format!(
                "api_key_env of {provider} is not an environment variable name (letters, digits and \
                 `_`, not starting with a digit, and not a system variable such as PATH or HOME), \
                 so it is ignored."
            )
        });
    ignored
        .chain(invalid)
        .map(|notice| sanitize_text(&notice).into_owned())
        .collect()
}

/// Fetch the keys of the providers the global file marks into `cfg` (the merged
/// runtime config) and `global_cfg`, and no others. It writes nothing: no config
/// file, no keyring entry.
pub fn prepare(cfg: &mut Config, global_cfg: &mut Config, source: &KeySource) {
    stamp(cfg, global_cfg, source);
    let outcome = hydrate_pair_for(
        cfg,
        global_cfg,
        source.store.as_ref(),
        source.selected.as_ref(),
    );
    if !outcome.is_complete() {
        tracing::warn!(?outcome, "some provider keys could not be fetched");
    }
}

/// Say on both configs where this run keeps keys, and, where the environment is
/// the only place a key can come from, that the keyring is not asked: a
/// frontend's words read the same flag as for a keyring that cannot be reached,
/// and `Config::keys_in_force` tells the two apart. Memory mode sets no flag
/// (nothing says the keyring is missing). Nothing here touches the store.
fn stamp(cfg: &mut Config, global_cfg: &mut Config, source: &KeySource) {
    for config in [cfg, global_cfg] {
        config.set_keys_in_force(source.in_force());
        if source.in_force().env_only() {
            config.set_keyring_unavailable(true);
        }
    }
}

/// How long a non-interactive run (`-1`, `acp`) waits for the OS keyring at
/// boot. A locked Keychain over SSH, or a Secret Service that never answers,
/// would otherwise hang a script or an editor with nobody to unlock it; after
/// this the run goes on with the environment's keys and says so. Observed
/// behaviour is documented in `docs/configuration.md` ("With no keyring"): a
/// keyring with no UI to prompt answers "unavailable" at once, so this bound
/// is for the one that neither answers nor refuses.
pub const HEADLESS_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// Why the keys could not be fetched at all: the thread that asks the
/// keyring did not start, or stopped without an answer.
#[derive(Debug, thiserror::Error)]
pub enum KeyBootError {
    /// The OS would not start [`prepare_off_thread`]'s thread.
    #[error("could not start the key boot thread: {error}")]
    BootThread { error: std::io::Error },
    /// The OS would not start [`hydrate_pair_off_thread`]'s thread.
    #[error("could not start the key thread: {error}")]
    KeyThread { error: std::io::Error },
    /// The thread ended without sending the configs back.
    #[error("fetching provider keys failed unexpectedly")]
    Stopped,
}

/// [`prepare`] on its own OS thread (not the runtime's blocking pool, whose
/// shutdown waits for it: a keyring call that never returns must not keep the
/// process alive), for `wait` at most when given. Past the limit the configs
/// come back as loaded and the keyring marked unavailable. The notices come
/// back with them: how the key source was chosen, one for each config file
/// holding an ignored `api_key:` (`ignored`), one for each provider a project config
/// took its key from ([`withheld_key_notices`]), and the timeout.
pub async fn prepare_off_thread(
    cfg: Config,
    global_cfg: Config,
    source: KeySource,
    ignored: &[IgnoredApiKeys],
    wait: Option<std::time::Duration>,
) -> Result<(Config, Config, Vec<String>), KeyBootError> {
    let mut notices: Vec<String> = source.warnings.clone();
    notices.extend(ignored_key_notices(ignored));
    let fallback = wait.map(|_| (cfg.clone(), global_cfg.clone()));
    // The thread takes the source: remember the service its store keeps keys
    // in, for the configs the timeout returns.
    let service = source.store.keyring_service().map(str::to_string);
    let in_force = source.in_force();
    let (reply, result) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("lulu-boot-keys".to_string())
        .spawn(move || {
            let (mut cfg, mut global_cfg) = (cfg, global_cfg);
            prepare(&mut cfg, &mut global_cfg, &source);
            let _ = reply.send((cfg, global_cfg));
        })
        .map_err(|error| KeyBootError::BootThread { error })?;
    let Some(limit) = wait else {
        let (cfg, global_cfg) = result.await.map_err(|_| KeyBootError::Stopped)?;
        notices.extend(withheld_key_notices(&cfg, &global_cfg, None));
        return Ok((cfg, global_cfg, notices));
    };
    if let Ok(outcome) = tokio::time::timeout(limit, result).await {
        let (cfg, global_cfg) = outcome.map_err(|_| KeyBootError::Stopped)?;
        notices.extend(withheld_key_notices(&cfg, &global_cfg, None));
        return Ok((cfg, global_cfg, notices));
    }
    let (mut cfg, mut global_cfg) = fallback.ok_or(KeyBootError::Stopped)?;
    for config in [&mut cfg, &mut global_cfg] {
        config.set_keys_in_force(in_force);
        config.set_keyring_unavailable(true);
    }
    cfg.held_keys.keyring_service.clone_from(&service);
    global_cfg.held_keys.keyring_service = service;
    notices.push(format!(
        "The OS keyring did not answer within {} s; keys come from the environment \
         this time.",
        limit.as_secs()
    ));
    notices.extend(withheld_key_notices(&cfg, &global_cfg, None));
    Ok((cfg, global_cfg, notices))
}

/// Fetch the keys of the providers the user's own config (`global_cfg`) marks into
/// it and into `cfg`, the merged view, on an OS thread, for at most `wait`
/// (`lulu engine check`: a non-interactive command that must not hang on a
/// keyring that never answers). A key was entered for the address of the user's
/// own file, so that is the document it is checked against; `cfg` takes it by
/// the same rule as at boot ([`prepare`]). Past the limit both come back without
/// keys, the keyring marked unavailable.
pub async fn hydrate_pair_off_thread(
    cfg: Config,
    global_cfg: Config,
    source: KeySource,
    wait: std::time::Duration,
) -> Result<(Config, Config), KeyBootError> {
    let fallback = (cfg.clone(), global_cfg.clone());
    let in_force = source.in_force();
    let (reply, result) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("lulu-engine-keys".to_string())
        .spawn(move || {
            let (mut cfg, mut global_cfg) = (cfg, global_cfg);
            prepare(&mut cfg, &mut global_cfg, &source);
            let _ = reply.send((cfg, global_cfg));
        })
        .map_err(|error| KeyBootError::KeyThread { error })?;
    if let Ok(outcome) = tokio::time::timeout(wait, result).await {
        return outcome.map_err(|_| KeyBootError::Stopped);
    }
    let (mut cfg, mut global_cfg) = fallback;
    for config in [&mut cfg, &mut global_cfg] {
        config.set_keys_in_force(in_force);
        config.set_keyring_unavailable(true);
    }
    Ok((cfg, global_cfg))
}

#[cfg(test)]
mod tests;
