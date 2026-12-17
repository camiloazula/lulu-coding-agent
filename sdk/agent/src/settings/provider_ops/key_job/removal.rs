//! Deleting a provider that has a saved key (§9.12).
//!
//! The keyring entry goes first (a key the keyring cannot give up keeps the
//! provider, so no secret is left behind with nothing to find it by), then the
//! section. The first is a [`KeyJob`]'s keyring half, off the event loop; the
//! second is its loop half. A deletion the file cannot take puts the entry back
//! as it was (a job too).

use std::sync::Arc;

use crate::credentials::{
    bound_key, provider_account, write_provider_key, CredentialError, CredentialStore,
    ExposeSecret, SecretString,
};
use config::{Config, ProviderName, Removal};

use super::{Finished, KeyAnswer, KeyJob, KeyJobEnd, KeyringAction, Next, Then};
use crate::present::ActionWords;
use crate::settings::config_writer::{ConfigWriter, FlushError};

/// Said when the keyring could not be reached for a removal. `off` is why it
/// was left alone when that was the person's choice (`key_store: env`,
/// `LULU_KEYRING`): then lulu never asked it, and a key kept there earlier is
/// still there.
fn key_may_remain(off: Option<&str>) -> String {
    match off {
        Some(why) => format!(
            " The OS keyring is off ({why}), so lulu did not touch it and its key may remain \
             there: remove it from the keyring itself."
        ),
        None => " The OS keyring is unavailable, so its key may remain there: remove it from the \
                 keyring itself."
            .to_string(),
    }
}

/// The entry as the keyring gave it before the key went.
pub(super) type Entry = Result<Option<SecretString>, CredentialError>;

/// The keyring half of a deletion: read the entry (to put it back exactly if
/// the deletion cannot be saved), then remove it. A keyring that cannot be
/// reached does not keep the provider: it goes, and the message says its key may
/// remain there.
///
/// A store that blows up or fails in the middle of the removal may have removed
/// the entry first: the entry that was read comes back when the store no longer
/// has it, so a refusal ("it was not deleted") never leaves a marked provider
/// with no key behind it.
pub(super) fn remove_entry(
    store: &dyn CredentialStore,
    provider: &ProviderName,
) -> Result<KeyAnswer, CredentialError> {
    let account = provider_account(provider.as_str());
    let entry = store.get(&account);
    let removed = crate::panics::catch(|| write_provider_key(store, provider, None));
    match removed {
        Ok(Ok(())) => Ok(KeyAnswer::Removed {
            entry,
            remains: false,
        }),
        Ok(Err(error)) if error.is_unavailable() => Ok(KeyAnswer::Removed {
            entry,
            remains: true,
        }),
        Ok(Err(error)) => {
            restore_if_gone(store, &account, &entry);
            Err(error)
        }
        Err(_) => {
            restore_if_gone(store, &account, &entry);
            Err(CredentialError::Backend(
                "the keyring call failed unexpectedly".to_string(),
            ))
        }
    }
}

/// Put `entry` (as read before a removal that was refused) back unless the store
/// still holds something under `account`. A store that cannot be read now is not
/// taken to hold it: `raw` is the exact entry just read, so it is written
/// either way. The store has already failed once: it is asked under a catch,
/// and a second failure leaves things as they are.
fn restore_if_gone(store: &dyn CredentialStore, account: &str, entry: &Entry) {
    if let Ok(Some(raw)) = entry {
        let _ = crate::panics::catch(|| {
            if !matches!(store.get(account), Ok(Some(_))) {
                let _ = store.set(account, raw);
            }
        });
    }
}

/// Put `raw` back under `provider`'s account as it was read.
pub(super) fn put_back(
    store: &dyn CredentialStore,
    provider: &ProviderName,
    raw: &SecretString,
) -> Result<(), CredentialError> {
    store.set(&provider_account(provider.as_str()), raw)
}

/// The keyring answered the removal for the deletion of `provider`.
pub(super) fn after_removal(
    provider: ProviderName,
    words: ActionWords,
    answer: Result<KeyAnswer, CredentialError>,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Finished {
    let refused = |words: String| Finished {
        settled: KeyJobEnd::nothing_saved(provider.clone()),
        next: Next::Refused(words),
    };
    let (entry, remains) = match answer {
        Ok(KeyAnswer::Removed { entry, remains }) => (entry, remains),
        Ok(_) => {
            return refused(format!(
                "Could not remove the key of {provider} from the OS keyring. It was not deleted."
            ));
        }
        Err(error) => {
            return refused(format!(
                "Could not remove the key of {provider} from the OS keyring: {error}. \
                 It was not deleted."
            ));
        }
    };
    let may_remain = remains.then(|| key_may_remain(cfg.keyring_off_words()));
    match commit_deletion(&provider, cfg, global_cfg, writer) {
        // The write may still land, so the entry is not put back: a deletion that
        // lands would otherwise leave it behind for a provider that is gone.
        Err(error @ FlushError::TimedOut { .. }) => refused(format!(
            "The save of the deletion of {provider} did not finish ({error}). It may or may \
             not have been deleted;{}",
            if let Some(remain) = &may_remain {
                remain.as_str()
            } else {
                " its key is gone from the OS keyring, so if it is still listed, enter the \
                 key again in /provider."
            }
        )),
        Ok(cleared_model) => Finished {
            settled: KeyJobEnd {
                deleted: true,
                ..KeyJobEnd::nothing_saved(provider.clone())
            },
            next: Next::Reload(Some(deleted_words(
                &provider,
                cleared_model,
                may_remain.as_deref(),
                words,
            ))),
        },
        Err(error) => {
            // The file still has the provider, marked as having a key: put the
            // key back so that is true, rather than leave a mark with nothing
            // behind it.
            // What the entry held goes back as it was read. Only when it could
            // not be read does the key held in memory stand in (never one from
            // the environment): bound to the address the provider had, which the
            // untouched global document still says. The user's own document holds
            // the key entered for the address it has; the merged view may hold
            // one a project withheld.
            let restore = if remains {
                None
            } else {
                match entry {
                    Ok(Some(raw)) => Some(KeyringAction::Put(raw)),
                    // There was nothing to lose.
                    Ok(None) => None,
                    Err(_) => global_cfg
                        .held_keys
                        .resolved_keys
                        .get(&provider)
                        .and_then(|key| {
                            bound_key(
                                global_cfg,
                                &provider,
                                SecretString::from(key.expose_secret().to_string()),
                            )
                            .ok()
                        })
                        .map(|bound| KeyringAction::Write(Some(bound))),
                }
            };
            let done =
                format!("Could not save the deletion of {provider}: {error}. It was not deleted.");
            match restore {
                None => refused(done),
                Some(op) => Finished {
                    settled: KeyJobEnd::nothing_saved(provider.clone()),
                    next: Next::Step(KeyJob {
                        provider: provider.clone(),
                        op,
                        then: Then::Undo(
                            done,
                            format!(
                                "Could not save the deletion of {provider}: {error}. Its key \
                                 could not be put back in the OS keyring."
                            ),
                        ),
                    }),
                },
            }
        }
    }
}

/// Remove `provider`'s section from the runtime and global configs, and the model
/// in use with it when it was this provider's, and write the file. The last
/// provider can go too: this is the user's own action, so the write's fail-safes
/// are told so. The one place a panel waits for the write: a deletion that did
/// not reach the file must not look done, so the configs only change when it did.
/// Whether the model in use went with it comes back, or the writer's error.
pub(crate) fn commit_deletion(
    provider: &ProviderName,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Result<bool, FlushError> {
    let forget = |edited_cfg: &mut Config| {
        edited_cfg.remove_provider(provider);
        edited_cfg.set_resolved_key(provider, None);
        edited_cfg.clear_effort(provider);
        edited_cfg.clear_thinking(provider);
        if edited_cfg
            .model
            .as_ref()
            .is_some_and(|model| model.provider == *provider)
        {
            edited_cfg.model = None;
        }
    };
    let mut new_cfg = (**cfg).clone();
    forget(&mut new_cfg);
    let mut new_global = (**global_cfg).clone();
    let removal = Removal {
        every_provider: new_global.providers.len() == 1,
        model: new_global
            .model
            .as_ref()
            .is_some_and(|model| model.provider == *provider),
    };
    forget(&mut new_global);
    writer.save_removing(new_global.clone(), removal);
    writer.flush()?;
    let cleared_model = cfg
        .model
        .as_ref()
        .is_some_and(|model| model.provider == *provider);
    *global_cfg = Arc::new(new_global);
    *cfg = Arc::new(new_cfg);
    writer.settle_documents(global_cfg, cfg);
    Ok(cleared_model)
}

/// What is said when `provider` is gone. `remains` is what to say about a key
/// the keyring may still hold ([`key_may_remain`]), when it was not reached.
pub(crate) fn deleted_words(
    provider: &ProviderName,
    cleared_model: bool,
    remains: Option<&str>,
    words: ActionWords,
) -> String {
    let mut message = format!("Deleted provider {provider}.");
    if cleared_model {
        // No model selected is the state a fresh install starts in; the
        // agent is rebuilt into it.
        message.push_str(" It served the model in use: pick another in ");
        message.push_str(words.model_place());
        message.push('.');
    }
    if let Some(remain) = remains {
        message.push_str(remain);
    }
    message
}

#[cfg(test)]
mod tests {
    use super::key_may_remain;

    /// A keyring that was left alone by choice is not said to be unreachable,
    /// and either way the person is told the key may still be there.
    #[test]
    fn a_key_that_may_remain_says_why_the_keyring_was_not_reached() {
        let off = key_may_remain(Some("key_store: env"));
        assert!(off.contains("off (key_store: env)"), "{off}");
        assert!(!off.contains("unavailable"), "{off}");
        assert!(off.contains("may remain"), "{off}");
        let unavailable = key_may_remain(None);
        assert!(unavailable.contains("unavailable"), "{unavailable}");
        assert!(unavailable.contains("may remain"), "{unavailable}");
    }
}
