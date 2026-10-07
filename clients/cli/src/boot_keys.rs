//! Provider keys at boot: fetch them from the OS keyring, and say once when a
//! config file still holds an `api_key:` line that is ignored.
//!
//! Runs once per start, on a blocking thread, before the agent is built and
//! before anything lists models (a Keychain prompt or an unlock dialog may
//! wait on the user). The outcome is a few one-time notices every frontend
//! shows in its own way: the TUI as system messages, one-shot on stderr, ACP
//! as a message at the start of the first reply.

use std::sync::Arc;

use agent::config::IgnoredApiKeys;
use agent::credentials::{
    hydrate_pair_for, CredentialError, CredentialStore, KeyRefusal, KeyringStore, MemoryStore,
    SecretString,
};
use agent::{Config, ProviderName};

/// The environment variable that keeps provider keys in memory only: nothing is
/// read from or written to the OS keyring.
/// For a spawned `lulu` in a test, or a machine where the keyring must not be
/// touched. A key typed in a settings sheet is refused in this mode (there is
/// nowhere to keep it that outlives the process, and the file must not claim it
/// is in the keyring). `unavailable` behaves as a machine with no OS keyring
/// (for tests of that path, and CI that must never reach one): nothing is
/// stored and the keys come from the environment. Any other value is
/// reported and the keyring is used.
pub(crate) const KEYRING_ENV: &str = "LULU_KEYRING";

/// Where this process keeps provider keys.
pub(crate) struct KeySource {
    pub(crate) store: Arc<dyn CredentialStore>,
    /// Whether keys typed at run time can be kept: `false` in memory mode.
    writable: bool,
    /// A one-time notice about how this source was chosen.
    warning: Option<String>,
    /// The model this run uses when it is not the config's (`--model`).
    selected: Option<agent::ModelRef>,
}

impl KeySource {
    /// The OS keyring, unless [`KEYRING_ENV`] says `memory` or `unavailable`.
    /// Under the service of the Lulu home in force: every home, the default
    /// one included, has one of its own, so a sandbox (`--home`, `LULU_HOME`,
    /// or only another `HOME`) neither reads nor overwrites the user's keys.
    pub(crate) fn from_env() -> Self {
        Self::from_setting_in(
            std::env::var(KEYRING_ENV).ok().as_deref(),
            home_keyring_service(),
        )
    }

    #[cfg(test)]
    fn from_setting(value: Option<&str>) -> Self {
        Self::from_setting_in(value, "lulu-coding-agent:/test-home".to_string())
    }

    /// [`Self::from_env`] with the keyring `service` and the setting given.
    pub(crate) fn from_setting_in(value: Option<&str>, service: String) -> Self {
        let mut warning = None;
        match value {
            Some("memory") => {
                return Self {
                    store: Arc::new(MemoryStore::new()),
                    writable: false,
                    warning,
                    selected: None,
                };
            }
            Some("unavailable") => {
                return Self {
                    store: Arc::new(UnavailableStore { service }),
                    writable: true,
                    warning,
                    selected: None,
                };
            }
            Some(other) if !other.is_empty() => {
                warning = Some(format!(
                    "{KEYRING_ENV}={other} is not recognised (use `memory` or `unavailable`); \
                     using the OS keyring."
                ));
            }
            _ => {}
        }
        Self {
            store: Arc::new(KeyringStore::new(service)),
            writable: true,
            warning,
            selected: None,
        }
    }

    /// Say which model this run uses when it is not the config's: it decides
    /// whether the keyring is probed.
    #[must_use]
    pub(crate) fn selecting(mut self, selected: Option<agent::ModelRef>) -> Self {
        self.selected = selected;
        self
    }

    /// The store a running session writes keys to: the keyring, or in memory
    /// mode one that refuses ("no OS keyring is available") so a key typed in
    /// a settings sheet fails loudly instead of being marked as kept in a file.
    pub(crate) fn run_store(&self) -> Arc<dyn CredentialStore> {
        if self.writable {
            Arc::clone(&self.store)
        } else {
            Arc::new(MemoryModeStore)
        }
    }

    /// The warning about how this source was chosen, if there is one.
    pub(crate) fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }
}

/// The store a memory-mode session writes keys to: it takes none, and says why.
struct MemoryModeStore;

impl MemoryModeStore {
    fn refusal() -> CredentialError {
        CredentialError::Unavailable(format!(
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
}

/// A machine with no OS keyring (`LULU_KEYRING=unavailable`): nothing is
/// stored, and every call answers unavailable. It still names the service the
/// real keyring would have been asked for, as a [`KeyringStore`] does when its
/// platform has no keyring running, so `/status` and a spawned test can see
/// which home's service a run would use.
struct UnavailableStore {
    service: String,
}

impl CredentialStore for UnavailableStore {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        MemoryStore::unavailable().get(account)
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        MemoryStore::unavailable().set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        MemoryStore::unavailable().delete(account)
    }

    fn is_available(&self) -> bool {
        false
    }

    fn accounts(&self) -> Result<Option<Vec<String>>, CredentialError> {
        MemoryStore::unavailable().accounts()
    }

    fn keyring_service(&self) -> Option<&str> {
        Some(&self.service)
    }
}

/// The keyring service of the Lulu home in force: every home, the default one
/// included, has `lulu-coding-agent:<canonical path of the home>`.
pub(crate) fn home_keyring_service() -> String {
    agent::credentials::service_for_home(agent::StorageDirs::lulu_home().root())
}

/// The one-time notice for each config file that still holds an `api_key:`
/// under a provider. The line does nothing: a key is read from the OS keyring
/// only, and lulu never reads, moves or copies it. A project file is never
/// written by lulu, so the person removes the line; the global file is saved by
/// lulu, and the line goes with its next save (the start that announces it
/// never saves that file). The text is untrusted (it holds a path and names
/// from a file), so it passes through the sanitiser.
pub(crate) fn ignored_key_notices(ignored: &[IgnoredApiKeys]) -> Vec<String> {
    ignored
        .iter()
        .map(|file| {
            let names: Vec<&str> = file.providers.iter().map(ProviderName::as_str).collect();
            let what = format!(
                "`api_key` in {} ({}) is ignored",
                crate::sanitize::path_text(&file.path),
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
            crate::sanitize::sanitize_text(&notice).into_owned()
        })
        .collect()
}

/// The one-time notices about where provider keys may come from: one for each
/// provider whose key a project config took away (it changed where the provider
/// sends its key, or which variable becomes it: `Config::withheld_keys_in_use`)
/// and that had a key to take, one for a project's `api_key_env` that lulu
/// ignored without taking a key, and one for an `api_key_env` that is no valid
/// variable name; except those `known` (the config in force before a reload)
/// already had. The text holds a path from a project file, so it passes through
/// the sanitiser; provider names are validated `ProviderName`s and a variable
/// name from a file is never shown.
pub(crate) fn withheld_key_notices(
    cfg: &Config,
    global: &Config,
    known: Option<&Config>,
) -> Vec<String> {
    let mut notices = withheld_notices(cfg, global, known);
    notices.extend(key_variable_notices(cfg, global, known));
    notices.extend(refused_key_notices(cfg, known));
    notices
}

/// The settings a project changed, as a phrase: `base_url`, or `base_url and protocol`.
pub(crate) fn settings_words(changed: &[&str]) -> String {
    match changed.split_last() {
        None => String::new(),
        Some((last, [])) => (*last).to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// The notice for `provider` alone when a project config took its key away and
/// it had one to lose, whether or not it was announced before: what `/provider`
/// says when a key is saved for a provider whose key is withheld.
pub(crate) fn withheld_key_notice_for(
    cfg: &Config,
    global: &Config,
    provider: &ProviderName,
) -> Option<String> {
    withheld_entries(cfg, global, None)
        .into_iter()
        .find_map(|(name, notice)| (name == provider).then_some(notice))
}

/// The notices of saved keys that were found and not used: the entry in the
/// keyring says the key was entered for another address than the provider has
/// now, or is not in the format lulu writes (`Config::refused_keys`). Said once
/// for each provider, except those `known` (the config in force before a reload)
/// already refused. A refusal is the keyring entry against the user's own file
/// ([`hydrate_pair_for`] checks the global document), so it is never a project's
/// doing, and a withheld notice cannot name a provider that has no saved entry
/// to refuse (that one is said for a key that was held, this one for a saved
/// key that was not). Both can appear for a provider whose saved entry is
/// refused while a key from the environment (a legacy name's variable) is
/// withheld by a project: two different keys, and both notices are true. The key and what the entry holds are never
/// shown; the provider's name is a validated `ProviderName`, and the text still
/// passes through the sanitiser.
fn refused_key_notices(cfg: &Config, known: Option<&Config>) -> Vec<String> {
    cfg.refused_keys
        .iter()
        .filter(|(name, refusal)| {
            known.is_none_or(|known| known.refused_keys.get(*name) != Some(*refusal))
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
            crate::sanitize::sanitize_text(&notice).into_owned()
        })
        .collect()
}

/// [`withheld_key_notices`]'s notices of withheld keys.
fn withheld_notices(cfg: &Config, global: &Config, known: Option<&Config>) -> Vec<String> {
    withheld_entries(cfg, global, known)
        .into_iter()
        .map(|(_, notice)| notice)
        .collect()
}

/// Each withheld provider that had a key to lose (and `known` did not already
/// have withheld), with its notice.
fn withheld_entries<'a>(
    cfg: &'a Config,
    global: &Config,
    known: Option<&Config>,
) -> Vec<(&'a ProviderName, String)> {
    cfg.withheld_keys_in_use(global)
        .into_iter()
        // A key withheld from a flag's address (no file) is for the flag's
        // caller to say.
        .filter(|(_, withheld)| !withheld.file.as_os_str().is_empty())
        .filter(|(name, _)| known.is_none_or(|known| known.key_withheld(name).is_none()))
        .map(|(name, withheld)| {
            let notice = format!(
                "{} changes the {} of {name}, so the key held for {name} was not used. Set them \
                 in your own config file, or give this project a provider of its own.",
                crate::sanitize::path_text(&withheld.file),
                settings_words(&withheld.changed)
            );
            (name, crate::sanitize::sanitize_text(&notice).into_owned())
        })
        .collect()
}

/// The notices about `api_key_env` that are not about a withheld key: a
/// project's setting lulu ignores (never honoured: it would read a variable of
/// the user's environment into a key sent where the project chose), and a name
/// in the user's own config that is no environment variable name.
fn key_variable_notices(cfg: &Config, global: &Config, known: Option<&Config>) -> Vec<String> {
    let asked_before = |name: &ProviderName, text: &str| {
        known.is_some_and(|known| {
            known
                .providers
                .get(name)
                .and_then(|section| section.project_api_key_env.as_ref())
                .is_some_and(|asked| asked.name == text)
        })
    };
    let ignored = cfg
        .ignored_project_key_variables(global)
        .into_iter()
        .filter(|(name, asked)| !asked_before(name, &asked.name))
        .map(|(name, asked)| {
            let whose = asked.file.as_ref().map_or_else(
                || "A project config".to_string(),
                |file| crate::sanitize::path_text(file),
            );
            format!(
                "{whose} sets api_key_env for {name}, which lulu ignores: which environment \
                 variable becomes a key is set in your own config file only."
            )
        });
    let invalid = cfg
        .invalid_key_variables()
        .into_iter()
        .filter(|name| known.is_none_or(|known| !known.invalid_key_variables().contains(name)))
        .map(|name| {
            format!(
                "api_key_env of {name} is not an environment variable name (letters, digits and \
                 `_`, not starting with a digit, and not a system variable such as PATH or HOME), \
                 so it is ignored."
            )
        });
    ignored
        .chain(invalid)
        .map(|notice| crate::sanitize::sanitize_text(&notice).into_owned())
        .collect()
}

/// Fetch the keys of the providers the global file marks into `cfg` (the merged
/// runtime config) and `global`, and no others. It writes nothing: no config
/// file, no keyring entry.
pub(crate) fn prepare(cfg: &mut Config, global: &mut Config, source: &KeySource) {
    let outcome = hydrate_pair_for(cfg, global, source.store.as_ref(), source.selected.as_ref());
    if !outcome.is_complete() {
        tracing::warn!(?outcome, "some provider keys could not be fetched");
    }
}

/// How long a non-interactive run (`-1`, `acp`) waits for the OS keyring at
/// boot. A locked Keychain over SSH, or a Secret Service that never answers,
/// would otherwise hang a script or an editor with nobody to unlock it; after
/// this the run goes on with the environment's keys and says so. Observed
/// behaviour is documented in the README: a keyring with no UI to prompt
/// answers "unavailable" at once, so this bound is for the one that neither
/// answers nor refuses.
pub(crate) const HEADLESS_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// [`prepare`] on its own OS thread (not the runtime's blocking pool, whose
/// shutdown waits for it: a keyring call that never returns must not keep the
/// process alive), for `wait` at most when given. Past the limit the configs
/// come back as loaded and the keyring marked unavailable. The notices come
/// back with them: how the key source was chosen, one for each config file
/// holding an ignored `api_key:` (`ignored`), one for each provider a project config
/// took its key from ([`withheld_key_notices`]), and the timeout.
pub(crate) async fn prepare_off_thread(
    cfg: Config,
    global: Config,
    source: KeySource,
    ignored: &[IgnoredApiKeys],
    wait: Option<std::time::Duration>,
) -> Result<(Config, Config, Vec<String>), String> {
    let mut notices: Vec<String> = source.warning.clone().into_iter().collect();
    notices.extend(ignored_key_notices(ignored));
    let fallback = wait.map(|_| (cfg.clone(), global.clone()));
    // The thread takes the source: remember the service its store keeps keys
    // in, for the configs the timeout returns.
    let service = source.store.keyring_service().map(str::to_string);
    let (reply, result) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("lulu-boot-keys".to_string())
        .spawn(move || {
            let (mut cfg, mut global) = (cfg, global);
            prepare(&mut cfg, &mut global, &source);
            let _ = reply.send((cfg, global));
        })
        .map_err(|error| format!("could not start the key boot thread: {error}"))?;
    let stopped = || "fetching provider keys failed unexpectedly".to_string();
    let Some(limit) = wait else {
        let (cfg, global) = result.await.map_err(|_| stopped())?;
        notices.extend(withheld_key_notices(&cfg, &global, None));
        return Ok((cfg, global, notices));
    };
    if let Ok(outcome) = tokio::time::timeout(limit, result).await {
        let (cfg, global) = outcome.map_err(|_| stopped())?;
        notices.extend(withheld_key_notices(&cfg, &global, None));
        return Ok((cfg, global, notices));
    }
    let (mut cfg, mut global) = fallback.ok_or_else(stopped)?;
    cfg.set_keyring_unavailable(true);
    global.set_keyring_unavailable(true);
    cfg.keyring_service.clone_from(&service);
    global.keyring_service = service;
    notices.push(format!(
        "The OS keyring did not answer within {} s; keys come from the environment \
         this time.",
        limit.as_secs()
    ));
    notices.extend(withheld_key_notices(&cfg, &global, None));
    Ok((cfg, global, notices))
}

/// Fetch the keys of the providers the user's own config (`global`) marks into
/// it and into `cfg`, the merged view, on an OS thread, for at most `wait`
/// (`lulu engine check`: a non-interactive command that must not hang on a
/// keyring that never answers). A key was entered for the address of the user's
/// own file, so that is the document it is checked against; `cfg` takes it by
/// the same rule as at boot ([`prepare`]). Past the limit both come back without
/// keys, the keyring marked unavailable.
pub(crate) async fn hydrate_pair_off_thread(
    cfg: Config,
    global: Config,
    source: KeySource,
    wait: std::time::Duration,
) -> Result<(Config, Config), String> {
    let fallback = (cfg.clone(), global.clone());
    let (reply, result) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("lulu-engine-keys".to_string())
        .spawn(move || {
            let (mut cfg, mut global) = (cfg, global);
            prepare(&mut cfg, &mut global, &source);
            let _ = reply.send((cfg, global));
        })
        .map_err(|error| format!("could not start the key thread: {error}"))?;
    if let Ok(outcome) = tokio::time::timeout(wait, result).await {
        return outcome.map_err(|_| "fetching provider keys failed unexpectedly".to_string());
    }
    let (mut cfg, mut global) = fallback;
    cfg.set_keyring_unavailable(true);
    global.set_keyring_unavailable(true);
    Ok((cfg, global))
}

#[cfg(test)]
mod tests;
