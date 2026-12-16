//! A provider's key written off the event loop (§9.12).
//!
//! The OS keyring can wait as long as the person does (a Keychain prompt), so
//! a form never calls it on the loop. It hands out a [`KeyJob`] instead
//! ([`Effect::WriteKey`](super::Effect)); the run loop runs
//! its [`KeyWrite`], the one call that touches the keyring, on a thread of its
//! own, and when the keyring has answered the job's other half,
//! [`KeyJob::finish`], runs back on the loop: it is the one that changes the
//! config, so it sees the config as it stands then, and it runs whether or not
//! the form is still open. A creation whose file cannot be written hands out a
//! second job that takes the key out of the keyring again; one whose save did
//! not finish in time keeps the key, since the write may still land.
//!
//! A key is written WITH the address it was entered for (a `BoundKey`): the
//! entry itself says where its key may go, so no other process's write of the
//! file can make it go elsewhere. A re-pointing of a provider that has a saved
//! key is a job too ([`KeyJob::repoint`]): the entry is rewritten for the new
//! address first, then the edit is saved, and a save that fails puts the old
//! address back.
//!
//! So are the rename and the deletion of a provider that has a saved key
//! ([`rename`], [`removal`]): the same two halves, in the same order as ever (the
//! keyring first, the file second, the entry that is no longer wanted last), and
//! each step the keyring takes after the config was written, or must take back,
//! is a job of its own ([`Next::Step`]).

use std::sync::Arc;

use crate::credentials::{
    read_provider_key, same_key_address, write_provider_key, BoundKey, CredentialError,
    CredentialStore, ExposeSecret, KeyAddress, SecretString,
};
use config::schema::ProviderConfig;
use config::{Config, ProviderName};

use crate::present::ActionWords;
use crate::settings::config_writer::ConfigWriter;

mod removal;
mod rename;
mod write;

pub(super) use removal::{commit_deletion, deleted_words};
use rename::Dropped;
pub(super) use rename::{commit_rename, failed_words, renamed_words, timed_out_words, RenameError};
pub(crate) use write::commit_creation;

/// A change to the config that a re-pointing makes: it runs on the runtime and
/// the global documents once the keyring has moved the key.
#[derive(Clone)]
pub struct ConfigEdit(Arc<dyn Fn(&mut Config) + Send + Sync>);

impl ConfigEdit {
    pub fn new(change: impl Fn(&mut Config) + Send + Sync + 'static) -> Self {
        Self(Arc::new(change))
    }

    /// Make the change in `cfg`.
    pub fn apply(&self, cfg: &mut Config) {
        (self.0)(cfg);
    }
}

impl std::fmt::Debug for ConfigEdit {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Edit(..)")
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
        edit: ConfigEdit,
        from: KeyAddress,
        to: KeyAddress,
    },
    /// A provider with a saved key is renamed to `new`: the keyring has copied
    /// its entry; the config is written now.
    Rename { new: ProviderName },
    /// The last step of a rename from `from` (the job's provider is the new
    /// name): the old entry is taken out.
    Renamed { from: ProviderName },
    /// A provider with a saved key is deleted: the keyring has removed the
    /// entry; the section is written out now.
    Delete(ActionWords),
    /// A step that must be taken back: the keyring is put as it was, then the
    /// first words are said, or the second when that fails too.
    Undo(String, String),
}

/// What the keyring half does.
#[derive(Debug, Clone)]
enum KeyringAction {
    /// Write the key with its address, or (`None`) take the entry out.
    Write(Option<BoundKey>),
    /// Rewrite the entry for another address: the saved key moves with the
    /// provider, but only while it was entered for `from`.
    Rebind { from: KeyAddress, to: KeyAddress },
    /// A rename's first step: copy the entry under the name `new` and read it
    /// back (`held` stands in for an entry the keyring has none of).
    Copy {
        new: ProviderName,
        held: Option<SecretString>,
    },
    /// Take the entry `drop` out, leaving `keep` holding `key`.
    Drop {
        drop: String,
        keep: String,
        key: SecretString,
    },
    /// A deletion's first step: read the entry, then remove it.
    Remove,
    /// Put an entry back as it was read.
    Put(SecretString),
}

/// What the keyring half learned, for the loop's half.
#[derive(Debug)]
pub enum KeyAnswer {
    /// The entry is as the job wanted it.
    Done,
    /// A rename's copy: the entry as it stands under the new name (`None`: there
    /// was no key to copy).
    Copied(Option<SecretString>),
    /// How taking an entry out went.
    Dropped(Dropped),
    /// A deletion's removal: the entry as it was before (to put back exactly),
    /// and whether the keyring could not be reached (its key may remain).
    Removed {
        entry: removal::Entry,
        remains: bool,
    },
    /// The step changed nothing, for these words.
    Refused(String),
}

/// A keyring write and what follows it. The key never shows in `Debug`.
#[derive(Debug)]
pub struct KeyJob {
    provider: ProviderName,
    op: KeyringAction,
    then: Then,
}

/// The keyring half of a [`KeyJob`]: owned, so a thread can take it.
pub struct KeyWrite {
    provider: ProviderName,
    op: KeyringAction,
}

impl KeyWrite {
    /// Write the key, or delete the entry, or move it to its new address, or
    /// whatever else the job is. Blocking: never on the event loop.
    pub fn run(&self, store: &dyn CredentialStore) -> Result<KeyAnswer, CredentialError> {
        match &self.op {
            KeyringAction::Write(key) => {
                write_provider_key(store, &self.provider, key.as_ref()).map(|()| KeyAnswer::Done)
            }
            KeyringAction::Rebind { from, to } => {
                rebind(store, &self.provider, from, to).map(|()| KeyAnswer::Done)
            }
            KeyringAction::Copy { new, held } => Ok(rename::copy_entry(
                store,
                &self.provider,
                new,
                held.as_ref(),
            )),
            KeyringAction::Drop { drop, keep, key } => Ok(KeyAnswer::Dropped(
                rename::drop_entry_guarded(store, drop, keep, key),
            )),
            KeyringAction::Remove => removal::remove_entry(store, &self.provider),
            KeyringAction::Put(raw) => {
                removal::put_back(store, &self.provider, raw).map(|()| KeyAnswer::Done)
            }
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
pub struct KeyJobEnd {
    pub provider: ProviderName,
    /// The key is saved (and a new provider exists).
    pub saved: bool,
    /// The provider did not exist before the job and does now.
    pub created: bool,
    /// The provider has this name now (a rename).
    pub renamed_to: Option<ProviderName>,
    /// The provider is gone.
    pub deleted: bool,
    /// Another step of the change is still to run (a rename's old entry going):
    /// the form keeps saying `saving…`, under the name it has now.
    pub step_left: bool,
}

impl KeyJobEnd {
    /// A job that saved no key and changed no name.
    pub fn nothing_saved(provider: ProviderName) -> Self {
        Self {
            provider,
            saved: false,
            created: false,
            renamed_to: None,
            deleted: false,
            step_left: false,
        }
    }

    /// A job that saved the key of a provider that was there before it.
    pub fn key_saved(provider: ProviderName) -> Self {
        Self {
            saved: true,
            ..Self::nothing_saved(provider)
        }
    }

    /// A job that created the provider and saved its key.
    pub fn provider_created(provider: ProviderName) -> Self {
        Self {
            saved: true,
            created: true,
            ..Self::nothing_saved(provider)
        }
    }
}

/// What the loop does after a job's last step.
#[derive(Debug)]
pub enum Next {
    /// The agent rebuilds from the new config, saying the message when it has.
    Reload(Option<String>),
    /// The agent rebuilds from the config with `from` named `to`, saying the
    /// message when it has (the sessions' efforts follow the name).
    Renamed {
        from: ProviderName,
        to: ProviderName,
        message: String,
    },
    /// It did not happen: the reason, shown as an error.
    Refused(String),
    /// A step is left: a keyring entry to take out or put back. Nothing is
    /// said until it ends.
    Step(KeyJob),
}

#[derive(Debug)]
pub struct Finished {
    pub settled: KeyJobEnd,
    pub next: Next,
}

impl KeyJob {
    /// Save `key` (bound to the address it is entered for) as `provider`'s key;
    /// the provider is configured.
    pub fn record(provider: ProviderName, key: BoundKey) -> Self {
        Self {
            provider,
            op: KeyringAction::Write(Some(key)),
            then: Then::Record,
        }
    }

    /// Create `provider` from `section`, with `key` as its key.
    pub fn create(provider: ProviderName, section: ProviderConfig, key: BoundKey) -> Self {
        Self {
            provider,
            op: KeyringAction::Write(Some(key)),
            then: Then::Create(Box::new(section)),
        }
    }

    /// Re-point `provider`, which has a saved key: move the key's recorded
    /// address from `from` to `to`, then make `edit` (the change of address).
    pub fn repoint(
        provider: ProviderName,
        from: KeyAddress,
        to: KeyAddress,
        edit: ConfigEdit,
    ) -> Self {
        Self {
            provider,
            op: KeyringAction::Rebind {
                from: from.clone(),
                to: to.clone(),
            },
            then: Then::Repoint { edit, from, to },
        }
    }

    /// Rename `old_provider`, which has a saved key, to `new_provider`: copy the key's entry
    /// under the new name, then write the config. `held` is the key this
    /// session holds, bound to the address the section has, as an entry: it
    /// stands in for an entry the keyring has none of.
    pub fn rename(
        old_provider: ProviderName,
        new_provider: ProviderName,
        held: Option<SecretString>,
    ) -> Self {
        Self {
            provider: old_provider,
            op: KeyringAction::Copy {
                new: new_provider.clone(),
                held,
            },
            then: Then::Rename { new: new_provider },
        }
    }

    /// Delete `provider`, which has a saved key: remove its entry, then its
    /// section.
    pub fn remove(provider: ProviderName, words: ActionWords) -> Self {
        Self {
            provider,
            op: KeyringAction::Remove,
            then: Then::Delete(words),
        }
    }

    pub fn provider(&self) -> &ProviderName {
        &self.provider
    }

    /// What is said when the job could not start because another operation
    /// holds the loop's pending slot.
    pub fn not_started(&self) -> &'static str {
        match self.then {
            Then::Repoint { .. } | Then::Rename { .. } | Then::Delete(_) => "nothing was changed.",
            _ => "the API key was not saved.",
        }
    }

    /// The keyring half, to run off the loop.
    pub fn write(&self) -> KeyWrite {
        KeyWrite {
            provider: self.provider.clone(),
            op: self.op.clone(),
        }
    }

    /// The loop's half, once the keyring answered `result`.
    pub fn finish(
        self,
        result: Result<KeyAnswer, CredentialError>,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> Finished {
        let Self { provider, op, then } = self;
        match then {
            Then::Rename { new } => {
                rename::after_copy(provider, new, result, cfg, global_cfg, writer)
            }
            Then::Renamed { from } => rename::after_cleanup(from, provider, &result),
            Then::Delete(words) => {
                removal::after_removal(provider, words, result, cfg, global_cfg, writer)
            }
            Then::Undo(done, failed) => {
                // Taken back, or not: the words say which.
                let undone = !matches!(result, Err(_) | Ok(KeyAnswer::Dropped(Dropped::KeyLost)));
                Finished {
                    settled: KeyJobEnd::nothing_saved(provider),
                    next: Next::Refused(if undone { done } else { failed }),
                }
            }
            then => write::finish(
                provider,
                &op,
                then,
                result.map(|_| ()),
                cfg,
                global_cfg,
                writer,
            ),
        }
    }
}

fn copy(key: &SecretString) -> SecretString {
    SecretString::from(key.expose_secret().to_string())
}

#[cfg(any(test, feature = "test-support"))]
impl KeyJob {
    /// The job run to its end on this thread, the way the run loop does it
    /// across a thread and a message: the keyring half, the loop's half, and
    /// the steps it may ask for. How it ended, and what the loop would do next.
    pub fn run_to_end(
        self,
        store: &dyn CredentialStore,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> (KeyJobEnd, Next) {
        let mut job = self;
        loop {
            let result = job.write().run(store);
            let finished = job.finish(result, cfg, global_cfg, writer);
            match finished.next {
                Next::Step(next) => job = next,
                next => return (finished.settled, next),
            }
        }
    }
}
