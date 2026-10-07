//! A provider's key written off the event loop (§9.12).
//!
//! The OS keyring can wait as long as the person does (a Keychain prompt), so
//! the form never calls it on the loop. It hands out a [`KeyJob`] instead
//! ([`PanelAction::WriteKey`](crate::panels::PanelAction)); the run loop runs
//! its [`KeyWrite`], the one call that touches the keyring, on a thread of its
//! own, and when the keyring has answered the job's other half,
//! [`KeyJob::finish`], runs back on the loop: it is the one that changes the
//! config, so it sees the config as it stands then, and it runs whether or not
//! the form is still open. A creation whose file cannot be written hands out a
//! second job that takes the key out of the keyring again.

use std::sync::Arc;

use agent::config::schema::ProviderConfig;
use agent::config::{Config, ProviderName};
use agent::credentials::{
    write_provider_key, CredentialError, CredentialStore, ExposeSecret, SecretString,
};

use crate::config_writer::ConfigWriter;
use crate::panels::apply_config_change;

/// What the loop does once the keyring has answered.
#[derive(Debug)]
enum Then {
    /// A configured provider's key: record the mark and reload.
    Record,
    /// A new provider: its section goes in with the key's mark.
    Create(Box<ProviderConfig>),
    /// A creation whose file could not be written: the key it put in the
    /// keyring goes again, then this is said.
    Undo(String),
}

/// A keyring write and what follows it. The key never shows in `Debug`.
#[derive(Debug)]
pub(crate) struct KeyJob {
    provider: ProviderName,
    /// `None` takes the entry out.
    key: Option<SecretString>,
    then: Then,
}

/// The keyring half of a [`KeyJob`]: owned, so a thread can take it.
pub(crate) struct KeyWrite {
    provider: ProviderName,
    key: Option<SecretString>,
}

impl KeyWrite {
    /// Write the key, or delete the entry. Blocking: never on the event loop.
    pub(crate) fn run(&self, store: &dyn CredentialStore) -> Result<(), CredentialError> {
        write_provider_key(store, &self.provider, self.key.as_ref())
    }
}

/// How a job ended, for the form that started it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settled {
    pub(crate) provider: ProviderName,
    /// The key is saved (and a new provider exists).
    pub(crate) saved: bool,
    /// The provider did not exist before the job and does now.
    pub(crate) created: bool,
}

/// What the loop does after a job's last step.
#[derive(Debug)]
pub(crate) enum Next {
    /// The agent rebuilds from the new config, saying the message when it has.
    Reload(Option<String>),
    /// It did not happen: the reason, shown as an error.
    Refused(String),
    /// A step is left: the keyring entry to take out again. Nothing is said
    /// until it ends.
    Undo(KeyJob),
}

#[derive(Debug)]
pub(crate) struct Finished {
    pub(crate) settled: Settled,
    pub(crate) next: Next,
}

impl KeyJob {
    /// Save `key` as `provider`'s key; the provider is configured.
    pub(crate) fn record(provider: ProviderName, key: SecretString) -> Self {
        Self {
            provider,
            key: Some(key),
            then: Then::Record,
        }
    }

    /// Create `provider` from `section`, with `key` as its key.
    pub(crate) fn create(
        provider: ProviderName,
        section: ProviderConfig,
        key: SecretString,
    ) -> Self {
        Self {
            provider,
            key: Some(key),
            then: Then::Create(Box::new(section)),
        }
    }

    pub(crate) fn provider(&self) -> &ProviderName {
        &self.provider
    }

    /// The keyring half, to run off the loop.
    pub(crate) fn write(&self) -> KeyWrite {
        KeyWrite {
            provider: self.provider.clone(),
            key: self.key.as_ref().map(copy),
        }
    }

    /// The loop's half, once the keyring answered `result`.
    pub(crate) fn finish(
        self,
        result: Result<(), CredentialError>,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> Finished {
        let Self {
            provider,
            key,
            then,
        } = self;
        let settled = |saved: bool, created: bool| Settled {
            provider: provider.clone(),
            saved,
            created,
        };
        let refused = |words: String| Finished {
            settled: settled(false, false),
            next: Next::Refused(words),
        };
        match (then, result) {
            (Then::Undo(reason), Ok(())) => refused(reason),
            (Then::Undo(reason), Err(_)) => refused(format!(
                "{reason} Its key could not be removed from the OS keyring."
            )),
            (then, Err(error)) => {
                if matches!(error, CredentialError::Unavailable(_)) {
                    // Now known: the row says so and the next edit is refused
                    // up front.
                    Arc::make_mut(cfg).set_keyring_unavailable(true);
                    Arc::make_mut(global_cfg).set_keyring_unavailable(true);
                }
                let outcome = if matches!(then, Then::Create(_)) {
                    "Nothing was created."
                } else {
                    "It was not saved anywhere."
                };
                refused(format!(
                    "Could not save the API key for {provider}: {error}. {outcome}"
                ))
            }
            (Then::Record, Ok(())) => {
                apply_config_change(cfg, global_cfg, writer, |config| {
                    config.apply_key_change(&provider, key.as_ref().map(copy));
                });
                // The key is the user's, saved for the address their own config
                // gives. A provider whose address only a project file sets has
                // none there: the next start withholds the key, so this session
                // does too, and says why (as for a key withheld already).
                let withheld = Arc::make_mut(cfg).withhold_by_route(global_cfg, &provider);
                let notice = withheld
                    .then(|| crate::boot_keys::withheld_key_notice_for(cfg, global_cfg, &provider))
                    .flatten();
                Finished {
                    settled: settled(true, false),
                    next: Next::Reload(notice),
                }
            }
            (Then::Create(section), Ok(())) => {
                match commit_creation(&provider, &section, key.as_ref(), cfg, global_cfg, writer) {
                    Ok(()) => Finished {
                        settled: settled(true, true),
                        next: Next::Reload(Some(format!("Created provider {provider}."))),
                    },
                    // The file does not have the provider: its key must not
                    // stay in the keyring either.
                    Err(error) => Finished {
                        settled: settled(false, false),
                        next: Next::Undo(Self {
                            key: None,
                            then: Then::Undo(format!(
                                "Could not save {provider}: {error}. Nothing was created."
                            )),
                            provider,
                        }),
                    },
                }
            }
        }
    }
}

fn copy(key: &SecretString) -> SecretString {
    SecretString::from(key.expose_secret().to_string())
}

/// Add the provider `name` (and the mark of `key`, when it has one) to the
/// runtime and global configs and write the file. The one write a creation
/// waits for: a provider that did not reach the file must not look created,
/// so the configs only change when it did. The error is the writer's.
pub(super) fn commit_creation(
    name: &ProviderName,
    section: &ProviderConfig,
    key: Option<&SecretString>,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Result<(), String> {
    let add = |config: &mut Config| {
        config.add_provider(name.clone(), section.clone());
        if let Some(key) = key {
            config.apply_key_change(name, Some(copy(key)));
        }
    };
    let mut new_cfg = (**cfg).clone();
    add(&mut new_cfg);
    let mut new_global = (**global_cfg).clone();
    add(&mut new_global);
    writer.save(new_global.clone());
    writer.flush()?;
    *global_cfg = Arc::new(new_global);
    *cfg = Arc::new(new_cfg);
    writer.settle_documents(global_cfg, cfg);
    Ok(())
}

#[cfg(test)]
impl KeyJob {
    /// The job run to its end on this thread, the way the run loop does it
    /// across a thread and a message: the keyring half, the loop's half, and
    /// the undo it may ask for. How it ended, and what the loop would do next.
    pub(crate) fn run_to_end(
        self,
        store: &dyn CredentialStore,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> (Settled, Next) {
        let mut job = self;
        loop {
            let result = job.write().run(store);
            let finished = job.finish(result, cfg, global_cfg, writer);
            match finished.next {
                Next::Undo(next) => job = next,
                next => return (finished.settled, next),
            }
        }
    }
}

#[cfg(test)]
impl Next {
    /// The panel action the same outcome had when the form wrote its key on
    /// the loop itself.
    pub(crate) fn into_action(self) -> crate::panels::PanelAction {
        use crate::panels::PanelAction;
        match self {
            Next::Reload(None) => PanelAction::ReloadConfig,
            Next::Reload(Some(message)) => PanelAction::ReloadConfigWithMessage(message),
            Next::Refused(words) => PanelAction::Message(words),
            Next::Undo(_) => PanelAction::None,
        }
    }
}
