//! The jobs that write a key, or move it with its provider's address: a typed
//! key recorded, a provider created with one, a provider with a saved key
//! re-pointed (§9.12). What the loop does once the keyring answered.

use std::sync::Arc;

use crate::credentials::{CredentialError, SecretString};
use config::schema::ProviderConfig;
use config::{Config, ProviderName};

use super::{copy, ConfigEdit, Finished, KeyJob, KeyJobEnd, KeyringAction, Next, Then};
use crate::settings::config_writer::apply_config_change;
use crate::settings::config_writer::{ConfigWriter, FlushError};

/// The loop's half of a job that writes or moves a key, once the keyring
/// answered `result`.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
pub(super) fn finish(
    provider: ProviderName,
    op: &KeyringAction,
    then: Then,
    result: Result<(), CredentialError>,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Finished {
    let key = match op {
        KeyringAction::Write(Some(bound)) => Some(copy(bound.key())),
        _ => None,
    };
    let refused = |words: String| Finished {
        settled: KeyJobEnd::nothing_saved(provider.clone()),
        next: Next::Refused(words),
    };
    match (then, result) {
        (Then::Repoint { .. }, Err(error)) => {
            if error.is_unavailable() {
                Arc::make_mut(cfg).set_keyring_unavailable(true);
                Arc::make_mut(global_cfg).set_keyring_unavailable(true);
            }
            refused(format!(
                "Could not move the saved key of {provider} to its new address: {error}. \
                 Nothing was changed."
            ))
        }
        (then, Err(error)) => {
            if error.is_unavailable() {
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
                .then(|| {
                    crate::bundle::boot_keys::withheld_key_notice_for(cfg, global_cfg, &provider)
                })
                .flatten();
            Finished {
                settled: KeyJobEnd::key_saved(provider.clone()),
                next: Next::Reload(notice),
            }
        }
        (Then::Repoint { edit, from, to }, Ok(())) => {
            match commit_repoint(&edit, cfg, global_cfg, writer) {
                Ok(()) => Finished {
                    settled: KeyJobEnd::key_saved(provider.clone()),
                    next: Next::Reload(None),
                },
                // The save may still land: the entry is left as it is, at
                // the new address, and the person is told either may be.
                Err(error @ FlushError::TimedOut { .. }) => refused(format!(
                    "The save of the change to {provider} did not finish ({error}). It may \
                     or may not have been made; if its key is missing, enter it again in \
                     /provider."
                )),
                // The file keeps the old address: the key's goes back to it.
                Err(error) => {
                    let done = format!(
                        "Could not save the change to {provider}: {error}. It was not made."
                    );
                    Finished {
                        settled: KeyJobEnd::nothing_saved(provider.clone()),
                        next: Next::Step(KeyJob {
                            op: KeyringAction::Rebind { from: to, to: from },
                            then: Then::Undo(
                                done.clone(),
                                format!(
                                    "{done} Its saved key could not be moved back: enter it \
                                     again in /provider."
                                ),
                            ),
                            provider,
                        }),
                    }
                }
            }
        }
        (Then::Create(section), Ok(())) => {
            match commit_creation(&provider, &section, key.as_ref(), cfg, global_cfg, writer) {
                Ok(()) => Finished {
                    settled: KeyJobEnd::provider_created(provider.clone()),
                    next: Next::Reload(Some(format!("Created provider {provider}."))),
                },
                // The save may still land: the key stays in the keyring, for
                // the provider the file may yet name.
                Err(error @ FlushError::TimedOut { .. }) => refused(format!(
                    "The save of {provider} did not finish ({error}). It may or may not have \
                     been created; its key stays in the OS keyring."
                )),
                // The file does not have the provider: its key must not
                // stay in the keyring either.
                Err(error) => {
                    let done = format!("Could not save {provider}: {error}. Nothing was created.");
                    Finished {
                        settled: KeyJobEnd::nothing_saved(provider.clone()),
                        next: Next::Step(KeyJob {
                            op: KeyringAction::Write(None),
                            then: Then::Undo(
                                done.clone(),
                                format!("{done} Its key could not be removed from the OS keyring."),
                            ),
                            provider,
                        }),
                    }
                }
            }
        }
        // Taken before the keyring's answer is looked at.
        (Then::Rename { .. } | Then::Renamed { .. } | Then::Delete(_) | Then::Undo(..), Ok(())) => {
            refused("The change could not be finished.".to_string())
        }
    }
}

/// Add the provider `provider` (and the mark of `key`, when it has one) to the
/// runtime and global configs and write the file. The one write a creation
/// waits for: a provider that did not reach the file must not look created,
/// so the configs only change when it did. The error is the writer's.
pub(crate) fn commit_creation(
    provider: &ProviderName,
    section: &ProviderConfig,
    key: Option<&SecretString>,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> Result<(), FlushError> {
    let add = |edited_cfg: &mut Config| {
        edited_cfg.add_provider(provider.clone(), section.clone());
        if let Some(key) = key {
            edited_cfg.apply_key_change(provider, Some(copy(key)));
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
    edit: &ConfigEdit,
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
    writer.flush()?;
    *global_cfg = Arc::new(new_global);
    *cfg = Arc::new(new_cfg);
    writer.settle_documents(global_cfg, cfg);
    Ok(())
}
