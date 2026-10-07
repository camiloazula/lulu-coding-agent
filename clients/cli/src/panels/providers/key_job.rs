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
//!
//! A key is written WITH the address it was entered for (a `BoundKey`): the
//! entry itself says where its key may go, so no other process's write of the
//! file can make it go elsewhere. A re-pointing of a provider that has a saved
//! key is a job too ([`KeyJob::repoint`]): the entry is rewritten for the new
//! address first, then the edit is saved, and a save that fails puts the old
//! address back.

use std::sync::Arc;

use agent::config::schema::ProviderConfig;
use agent::config::{Config, ProviderName};
use agent::credentials::{
    read_provider_key, same_key_address, write_provider_key, BoundKey, CredentialError,
    CredentialStore, ExposeSecret, KeyAddress, SecretString,
};

use crate::config_writer::{ConfigWriter, FlushError};
use crate::panels::apply_config_change;

/// A change to the config that a re-pointing makes: it runs on the runtime and
/// the global documents once the keyring has moved the key.
#[derive(Clone)]
pub(crate) struct Edit(Arc<dyn Fn(&mut Config) + Send + Sync>);

impl Edit {
    pub(crate) fn new(change: impl Fn(&mut Config) + Send + Sync + 'static) -> Self {
        Self(Arc::new(change))
    }

    /// Make the change in `config`.
    pub(crate) fn apply(&self, config: &mut Config) {
        (self.0)(config);
    }
}

impl std::fmt::Debug for Edit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Edit(..)")
    }
}

/// What the loop does once the keyring has answered.
#[derive(Debug)]
enum Then {
    /// A configured provider's key: record the mark and reload.
    Record,
    /// A new provider: its section goes in with the key's mark.
    Create(Box<ProviderConfig>),
    /// A provider with a saved key is re-pointed: the keyring has moved the
    /// key from `from` to `to`; the edit is saved now, and `from` goes back
    /// when it cannot be.
    Repoint {
        edit: Edit,
        from: KeyAddress,
        to: KeyAddress,
    },
    /// A step that must be taken back: the keyring is put as it was, then the
    /// first words are said, with the second when that fails too.
    Undo(String, &'static str),
}

/// What the keyring half does.
#[derive(Debug, Clone)]
enum Op {
    /// Write the key with its address, or (`None`) take the entry out.
    Write(Option<BoundKey>),
    /// Rewrite the entry for another address: the saved key moves with the
    /// provider, but only while it was entered for `from`.
    Rebind { from: KeyAddress, to: KeyAddress },
}

/// A keyring write and what follows it. The key never shows in `Debug`.
#[derive(Debug)]
pub(crate) struct KeyJob {
    provider: ProviderName,
    op: Op,
    then: Then,
}

/// The keyring half of a [`KeyJob`]: owned, so a thread can take it.
pub(crate) struct KeyWrite {
    provider: ProviderName,
    op: Op,
}

impl KeyWrite {
    /// Write the key, or delete the entry, or move it to its new address.
    /// Blocking: never on the event loop.
    pub(crate) fn run(&self, store: &dyn CredentialStore) -> Result<(), CredentialError> {
        match &self.op {
            Op::Write(key) => write_provider_key(store, &self.provider, key.as_ref()),
            Op::Rebind { from, to } => rebind(store, &self.provider, from, to),
        }
    }
}

/// Rewrite the entry of `provider` for the address `to`, when it holds a key
/// entered for `from`. An entry that is absent, entered for another address, or
/// not in the format is left alone: it is not this change's to move, and it is
/// refused where it does not belong.
fn rebind(
    store: &dyn CredentialStore,
    provider: &ProviderName,
    from: &KeyAddress,
    to: &KeyAddress,
) -> Result<(), CredentialError> {
    match read_provider_key(store, provider)? {
        Some(Ok(bound)) if same_key_address(bound.address(), from) => {
            let moved = BoundKey::new(bound.into_key(), to.clone());
            write_provider_key(store, provider, Some(&moved))
        }
        _ => Ok(()),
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
    /// Save `key` (bound to the address it is entered for) as `provider`'s key;
    /// the provider is configured.
    pub(crate) fn record(provider: ProviderName, key: BoundKey) -> Self {
        Self {
            provider,
            op: Op::Write(Some(key)),
            then: Then::Record,
        }
    }

    /// Create `provider` from `section`, with `key` as its key.
    pub(crate) fn create(provider: ProviderName, section: ProviderConfig, key: BoundKey) -> Self {
        Self {
            provider,
            op: Op::Write(Some(key)),
            then: Then::Create(Box::new(section)),
        }
    }

    /// Re-point `provider`, which has a saved key: move the key's recorded
    /// address from `from` to `to`, then make `edit` (the change of address).
    pub(crate) fn repoint(
        provider: ProviderName,
        from: KeyAddress,
        to: KeyAddress,
        edit: Edit,
    ) -> Self {
        Self {
            provider,
            op: Op::Rebind {
                from: from.clone(),
                to: to.clone(),
            },
            then: Then::Repoint { edit, from, to },
        }
    }

    pub(crate) fn provider(&self) -> &ProviderName {
        &self.provider
    }

    /// What is said when the job could not start because another operation
    /// holds the loop's pending slot.
    pub(crate) fn not_started(&self) -> &'static str {
        match self.then {
            Then::Repoint { .. } => "nothing was changed.",
            _ => "the API key was not saved.",
        }
    }

    /// The keyring half, to run off the loop.
    pub(crate) fn write(&self) -> KeyWrite {
        KeyWrite {
            provider: self.provider.clone(),
            op: self.op.clone(),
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
        let Self { provider, op, then } = self;
        let key = match &op {
            Op::Write(Some(bound)) => Some(copy(bound.key())),
            _ => None,
        };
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
            (Then::Undo(reason, _), Ok(())) => refused(reason),
            (Then::Undo(reason, failed), Err(_)) => refused(format!("{reason}{failed}")),
            (Then::Repoint { .. }, Err(error)) => {
                if matches!(error, CredentialError::Unavailable(_)) {
                    Arc::make_mut(cfg).set_keyring_unavailable(true);
                    Arc::make_mut(global_cfg).set_keyring_unavailable(true);
                }
                refused(format!(
                    "Could not move the saved key of {provider} to its new address: {error}. \
                     Nothing was changed."
                ))
            }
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
            (Then::Repoint { edit, from, to }, Ok(())) => {
                match commit_repoint(&edit, cfg, global_cfg, writer) {
                    Ok(()) => Finished {
                        settled: settled(true, false),
                        next: Next::Reload(None),
                    },
                    // The save may still land: the entry is left as it is, at
                    // the new address, and the person is told either may be.
                    Err(error @ FlushError::TimedOut(_)) => refused(format!(
                        "The save of the change to {provider} did not finish ({error}). It may \
                         or may not have been made; if its key is missing, enter it again in \
                         /provider."
                    )),
                    // The file keeps the old address: the key's goes back to it.
                    Err(error @ FlushError::Failed(_)) => Finished {
                        settled: settled(false, false),
                        next: Next::Undo(Self {
                            op: Op::Rebind { from: to, to: from },
                            then: Then::Undo(
                                format!(
                                    "Could not save the change to {provider}: {error}. It was \
                                     not made."
                                ),
                                " Its saved key could not be moved back: enter it again in \
                                 /provider.",
                            ),
                            provider,
                        }),
                    },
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
                            op: Op::Write(None),
                            then: Then::Undo(
                                format!("Could not save {provider}: {error}. Nothing was created."),
                                " Its key could not be removed from the OS keyring.",
                            ),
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

/// Make `edit` in the runtime and global configs and write the file. The one
/// write a re-pointing waits for, as a creation does: the configs only change
/// when the file did. The error is the writer's.
fn commit_repoint(
    edit: &Edit,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Result<(), FlushError> {
    let mut new_cfg = (**cfg).clone();
    edit.apply(&mut new_cfg);
    let mut new_global = (**global_cfg).clone();
    edit.apply(&mut new_global);
    new_global.inherit_protocols(&new_cfg);
    // What the next start would compute for each provider's key: the route test
    // between the user's file as it now is and the merged view, as
    // `apply_config_change` does for any edit.
    let providers: Vec<_> = new_cfg.providers.keys().cloned().collect();
    for provider in &providers {
        new_cfg.withhold_by_route(&new_global, provider);
    }
    writer.save(new_global.clone());
    writer.flush_checked()?;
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
