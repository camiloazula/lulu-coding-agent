//! A rename's keyring steps and what the loop does between them (§9.12).
//!
//! Renaming a provider that has a saved key moves everything that names it, or
//! none: the keyring entry is copied under the new name and read back (a
//! [`KeyJob`] with the copy as its keyring half), the config is written (the
//! loop's half), and only then does the old entry go (a second job). A copy that
//! does not read back, or a write that fails, takes the new entry out again (a
//! job too), so no step leaves a key where nothing names it, or a name without
//! its key. A write that does not finish in time takes nothing back: it may
//! still land, and both entries stay.

use std::sync::Arc;

use crate::credentials::{provider_account, CredentialStore, ExposeSecret, SecretString};
use config::{Config, ProviderName, Removal};

use super::{copy, Finished, KeyAnswer, KeyJob, KeyJobEnd, KeyringAction, Next, Then};
use crate::settings::config_writer::{ConfigWriter, FlushError};

/// Said when a keyring that holds one entry for two spellings of a name lost
/// the key in a rename and would not take it back.
pub(super) const LOST_KEY: &str = " The OS keyring lost its key: enter it again in /provider.";

/// The keyring half of a rename: copy the entry of `old_provider` under `new_provider` and read it
/// back. `held` (the key this session holds, bound to the address the section
/// has, as an entry) stands in for an entry the keyring has none of.
///
/// The keyring's entry is the truth: another process may have changed the key
/// since this one read it. The session's copy stands in only for an entry the
/// keyring has none of: an entry that cannot be read may hold a newer key than
/// this session's, so the rename is refused (copying the older one would put it
/// under the new name and delete the newer one with the old). One narrow
/// residual is known and left: a store that answers wrong bytes once on this
/// first read gets those bytes copied. The entry is copied AS IT IS, with the
/// address it records: a key not entered for this provider's address stays
/// refused under the new name, and is never made to match by the move.
///
/// An entry already under the new name that is not the key being copied is not
/// this provider's (an orphan of a provider that was deleted when the keyring
/// could not be reached, or another lulu's): the rename is refused and it is
/// left as it is, since the copy would replace it. The key being copied under
/// the new name is no obstacle: a keyring that folds case answers it for a
/// rename that only changes case.
pub(super) fn copy_entry(
    store: &dyn CredentialStore,
    old_provider: &ProviderName,
    new_provider: &ProviderName,
    held: Option<&SecretString>,
) -> KeyAnswer {
    let old_account = provider_account(old_provider.as_str());
    let new_account = provider_account(new_provider.as_str());
    // Reading changes nothing, so a store that blows up here has done no harm.
    let read = crate::panics::catch(|| store.get(&old_account));
    let key = match read {
        Ok(Ok(Some(found))) => Some(found),
        Ok(Ok(None)) => held.map(copy),
        Ok(Err(error)) => {
            return KeyAnswer::Refused(format!(
                "Could not read the key of {old_provider} from the OS keyring: {error}. \
                 It was not renamed."
            ));
        }
        Err(_) => return KeyAnswer::Refused(unexpected_words(old_provider)),
    };
    if let Some(words) = occupied(
        store,
        old_provider,
        new_provider,
        &new_account,
        key.as_ref(),
    ) {
        return KeyAnswer::Refused(words);
    }
    // No key to copy: the config alone is renamed.
    let Some(key) = key else {
        return KeyAnswer::Copied(None);
    };
    // A store that blows up after it took the write may hold the copy: it is
    // taken out again before the answer, as a copy that does not read back is.
    if let Ok(answer) =
        crate::panics::catch(|| write_copy(store, old_provider, &old_account, &new_account, &key))
    {
        return answer;
    }
    let lost = crate::panics::catch(|| {
        discard_bad_copy(store, &new_account, &old_account, &key) == Dropped::KeyLost
    })
    .unwrap_or(true);
    KeyAnswer::Refused(format!(
        "{COPY_FAILED} {old_provider} was not renamed.{}",
        if lost { LOST_KEY } else { "" }
    ))
}

/// Why the rename of `old_provider` to `new_provider` cannot go on, when the account of `new_provider`
/// holds an entry that is not `key` (the key being copied; none when there is
/// nothing to copy, and then any entry is another's), or cannot be looked at.
/// A refusal changes nothing: the entry is left as it is.
fn occupied(
    store: &dyn CredentialStore,
    old_provider: &ProviderName,
    new_provider: &ProviderName,
    new_account: &str,
    key: Option<&SecretString>,
) -> Option<String> {
    match crate::panics::catch(|| store.get(new_account)) {
        Ok(Ok(None)) => None,
        Ok(Ok(Some(there)))
            if key.is_some_and(|key| there.expose_secret() == key.expose_secret()) =>
        {
            None
        }
        Ok(Ok(Some(_))) => Some(format!(
            "The OS keyring already holds a key under {new_provider} that is not this provider's. \
             {old_provider} was not renamed; remove that entry first (lulu keys forget \"{new_provider}\")."
        )),
        Ok(Err(error)) => Some(format!(
            "Could not check the OS keyring for a key under {new_provider}: {error}. \
             {old_provider} was not renamed."
        )),
        Err(_) => Some(format!(
            "The OS keyring failed unexpectedly while checking for a key under {new_provider}. \
             {old_provider} was not renamed."
        )),
    }
}

const COPY_FAILED: &str =
    "The OS keyring failed unexpectedly while copying its key under the new name.";

fn unexpected_words(old_provider: &ProviderName) -> String {
    format!(
        "The OS keyring failed unexpectedly while reading the key of {old_provider}. It was not renamed."
    )
}

/// Write `key` under `new_account` and read it back.
fn write_copy(
    store: &dyn CredentialStore,
    old_provider: &ProviderName,
    old_account: &str,
    new_account: &str,
    key: &SecretString,
) -> KeyAnswer {
    // A write that failed wrote nothing: there is nothing to take back, and on a
    // keyring that holds one entry for two spellings deleting "the new entry"
    // would delete the key's only copy.
    if store.set(new_account, key).is_err() {
        return KeyAnswer::Refused(format!(
            "Could not copy its key to the OS keyring under the new name. {old_provider} was not renamed."
        ));
    }
    if !holds(store, new_account, key) {
        let lost = discard_bad_copy(store, new_account, old_account, key) == Dropped::KeyLost;
        return KeyAnswer::Refused(format!(
            "Could not copy its key to the OS keyring under the new name. {old_provider} was not \
             renamed.{}",
            if lost { LOST_KEY } else { "" }
        ));
    }
    KeyAnswer::Copied(Some(copy(key)))
}

/// The keyring answered the copy of a rename of `old_provider` to `new_provider`: write the
/// config, or say why not. With a key copied, the next step (the old entry
/// going, or the new one when the write failed) is a job of its own.
pub(super) fn after_copy(
    old_provider: ProviderName,
    new_provider: ProviderName,
    answer: Result<KeyAnswer, crate::credentials::CredentialError>,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Finished {
    let refused = |words: String| Finished {
        settled: KeyJobEnd::nothing_saved(old_provider.clone()),
        next: Next::Refused(words),
    };
    let moved = match answer {
        Ok(KeyAnswer::Copied(moved)) => moved,
        Ok(KeyAnswer::Refused(words)) => return refused(words),
        Ok(_) => {
            return refused(format!(
                "Could not copy its key to the OS keyring under the new name. {old_provider} was not \
                 renamed."
            ));
        }
        Err(error) => {
            return refused(format!(
                "Could not copy its key to the OS keyring under the new name: {error}. {old_provider} was \
                 not renamed."
            ));
        }
    };
    // What the copy was made for must still be true when the config is written:
    // the old provider is there and the new name free (`commit_rename` checks).
    match (
        commit_rename(&old_provider, &new_provider, cfg, global_cfg, writer),
        moved,
    ) {
        // The write may still land: neither entry is touched.
        (Err(RenameError::Flush(error @ FlushError::TimedOut { .. })), _) => {
            refused(timed_out_words(&old_provider, &error))
        }
        // The file still has the old provider: the new entry goes.
        (Err(error), Some(key)) => {
            let done = failed_words(&old_provider, &error);
            Finished {
                settled: KeyJobEnd::nothing_saved(old_provider.clone()),
                next: Next::Step(KeyJob {
                    provider: old_provider.clone(),
                    op: KeyringAction::Drop {
                        drop: provider_account(new_provider.as_str()),
                        keep: provider_account(old_provider.as_str()),
                        key,
                    },
                    then: Then::Undo(done.clone(), format!("{done}{LOST_KEY}")),
                }),
            }
        }
        (Err(error), None) => refused(failed_words(&old_provider, &error)),
        // The file has the new name: the old entry goes last. The form follows
        // the name now and says `saving…` until that ends.
        (Ok(()), Some(key)) => Finished {
            settled: KeyJobEnd {
                renamed_to: Some(new_provider.clone()),
                step_left: true,
                ..KeyJobEnd::nothing_saved(old_provider.clone())
            },
            next: Next::Step(KeyJob {
                provider: new_provider.clone(),
                op: KeyringAction::Drop {
                    drop: provider_account(old_provider.as_str()),
                    keep: provider_account(new_provider.as_str()),
                    key,
                },
                then: Then::Renamed { from: old_provider },
            }),
        },
        (Ok(()), None) => Finished {
            settled: KeyJobEnd {
                renamed_to: Some(new_provider.clone()),
                ..KeyJobEnd::nothing_saved(old_provider.clone())
            },
            next: Next::Renamed {
                message: renamed_words(&old_provider, &new_provider),
                from: old_provider,
                to: new_provider,
            },
        },
    }
}

/// The old entry's removal ended as `answer` says: the rename is done.
pub(super) fn after_cleanup(
    from_provider: ProviderName,
    to_provider: ProviderName,
    answer: &Result<KeyAnswer, crate::credentials::CredentialError>,
) -> Finished {
    let mut message = renamed_words(&from_provider, &to_provider);
    match answer {
        Ok(KeyAnswer::Dropped(Dropped::Done)) => {}
        Ok(KeyAnswer::Dropped(Dropped::KeyLost)) => message.push_str(LOST_KEY),
        _ => message.push_str(" Its old keyring entry could not be removed."),
    }
    Finished {
        settled: KeyJobEnd {
            renamed_to: Some(to_provider.clone()),
            ..KeyJobEnd::nothing_saved(from_provider.clone())
        },
        next: Next::Renamed {
            from: from_provider,
            to: to_provider,
            message,
        },
    }
}

pub(crate) fn renamed_words(old_provider: &ProviderName, new_provider: &ProviderName) -> String {
    format!("Renamed provider {old_provider} to {new_provider}.")
}

/// A save that did not finish: it may still land.
pub(crate) fn timed_out_words(old_provider: &ProviderName, error: &FlushError) -> String {
    format!(
        "The save of the rename of {old_provider} did not finish ({error}). It may or may not have been \
         renamed; if its key is missing, enter it again in /provider."
    )
}

/// A save that failed: the file still has the old provider.
pub(crate) fn failed_words(old_provider: &ProviderName, error: &RenameError) -> String {
    format!("Could not save the rename of {old_provider}: {error}. It was not renamed.")
}

/// Why a rename's write was not made, or did not finish.
#[derive(Debug, thiserror::Error)]
pub(crate) enum RenameError {
    /// The documents no longer have the old provider, or already have the new
    /// name: nothing was written.
    #[error("{old_provider} or {new_provider} changed meanwhile")]
    Changed {
        old_provider: ProviderName,
        new_provider: ProviderName,
    },
    #[error(transparent)]
    Flush(#[from] FlushError),
}

/// Rename `old_provider` to `new_provider` in the runtime and global configs (the model in use,
/// the saved effort and thinking go with it) and write the file. The one write
/// a rename waits for: the configs only change when the file did. The error is
/// the writer's, or says the documents changed before it.
pub(crate) fn commit_rename(
    old_provider: &ProviderName,
    new_provider: &ProviderName,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Result<(), RenameError> {
    // A document that no longer has `old_provider`, or already has `new_provider`, is not renamed:
    // saving it as if it were would leave the file with neither name.
    let mut new_cfg = (**cfg).clone();
    let mut new_global = (**global_cfg).clone();
    if !new_cfg.rename_provider(old_provider, new_provider)
        || !new_global.rename_provider(old_provider, new_provider)
    {
        return Err(RenameError::Changed {
            old_provider: old_provider.clone(),
            new_provider: new_provider.clone(),
        });
    }
    writer.save_removing(new_global.clone(), Removal::NONE);
    writer.flush()?;
    *global_cfg = Arc::new(new_global);
    *cfg = Arc::new(new_cfg);
    writer.settle_documents(global_cfg, cfg);
    Ok(())
}

/// [`drop_entry`] for a store that can blow up in the middle of it: whatever it
/// did before it did is looked at again, and the answer says what the keyring
/// holds now (the entry to keep with the key, the other one gone or not).
pub(super) fn drop_entry_guarded(
    store: &dyn CredentialStore,
    drop: &str,
    keep: &str,
    key: &SecretString,
) -> Dropped {
    if let Ok(done) = crate::panics::catch(|| drop_entry(store, drop, keep, key)) {
        return done;
    }
    crate::panics::catch(|| {
        let kept =
            holds(store, keep, key) || (store.set(keep, key).is_ok() && holds(store, keep, key));
        if !kept {
            return Dropped::KeyLost;
        }
        // A store that holds one entry for two spellings of a name (it folds
        // case) has only the entry that was just read back: it is the one to keep.
        if drop != keep && drop.to_lowercase() == keep.to_lowercase() {
            return Dropped::Done;
        }
        if matches!(store.get(drop), Ok(None)) {
            Dropped::Done
        } else {
            Dropped::NotDeleted
        }
    })
    .unwrap_or(Dropped::KeyLost)
}

/// What became of a keyring entry [`drop_entry`] was asked to remove.
#[derive(Debug, PartialEq, Eq)]
pub enum Dropped {
    /// The entry is gone and the one to keep still holds the key.
    Done,
    /// The entry stays (the store would not write the one to keep, or would not
    /// delete it), and the one to keep still holds the key.
    NotDeleted,
    /// The entry to keep no longer holds the key: deleting the other took it
    /// with it (the store holds one entry for both spellings), or a write or a
    /// delete that failed left it corrupt, and putting the key back failed.
    KeyLost,
}

/// Whether the store reads `key` back under `account`.
fn holds(store: &dyn CredentialStore, account: &str, key: &SecretString) -> bool {
    store
        .get(account)
        .ok()
        .flatten()
        .is_some_and(|back| back.expose_secret() == key.expose_secret())
}

/// Delete the keyring entry `drop`, leaving `keep` holding `key`.
///
/// A rename moves a key from one account to another. On a store that tells two
/// names apart (the Secret Service, a plain map) deleting the old one is all it
/// takes, even when the names differ only in case; on one that does not (the
/// Windows Credential Manager folds case) the two names are ONE entry, and
/// deleting the old one deletes the new. Names alone cannot say which store this
/// is, so `keep` is written first (a store that cannot write it deletes nothing:
/// the key's only copy may be the entry about to go), then `drop` is deleted,
/// `keep` is read back, and a key that went with it is written again. Whatever
/// fails, `keep` is read back before the answer: it is never `NotDeleted` over
/// an entry the store has since corrupted.
pub(super) fn drop_entry(
    store: &dyn CredentialStore,
    drop: &str,
    keep: &str,
    key: &SecretString,
) -> Dropped {
    if store.set(keep, key).is_err() || store.delete(drop).is_err() {
        return if holds(store, keep, key) {
            Dropped::NotDeleted
        } else {
            Dropped::KeyLost
        };
    }
    if holds(store, keep, key) {
        return Dropped::Done;
    }
    if store.set(keep, key).is_ok() && holds(store, keep, key) {
        Dropped::Done
    } else {
        Dropped::KeyLost
    }
}

/// Take back a copy under `new` that did not read back: the entry under `old`
/// is left unwritten when it still reads back (a store that just failed to keep
/// a write is not asked to write the intact original again), else
/// [`drop_entry`] puts the key back first.
///
/// The entry under `old` is read AGAIN after the delete, whatever the delete
/// answered: on a keyring that holds one entry for both spellings the first read
/// may be that very entry, and a delete that failed may still have removed it.
/// Only an original that reads back after the delete is left as it is.
fn discard_bad_copy(
    store: &dyn CredentialStore,
    new: &str,
    old: &str,
    key: &SecretString,
) -> Dropped {
    if !holds(store, old, key) {
        return drop_entry(store, new, old, key);
    }
    let deleted = store.delete(new).is_ok();
    if holds(store, old, key) {
        return if deleted {
            Dropped::Done
        } else {
            Dropped::NotDeleted
        };
    }
    if store.set(old, key).is_ok() && holds(store, old, key) {
        Dropped::Done
    } else {
        Dropped::KeyLost
    }
}

#[cfg(test)]
mod tests;
