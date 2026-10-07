//! What a rename in the provider form needs besides the config edit: whether a
//! project config also sets the provider (then the rename is refused), and how
//! an entry leaves the keyring on any backend.

use agent::config::{Config, ProviderName};
use agent::credentials::{CredentialStore, ExposeSecret, SecretString};

/// Whether this project's config (`cfg`, the merged view) touches `name`: it has
/// a section for it (even one restating the user's own), or it sets anything
/// about it that the user's own config (`global`) does not: any field of the
/// section (an address, a protocol, `allow_insecure_http`, an engine, the tool
/// and body settings, a model's settings, the `api_key_env` it asked for), or
/// the model in use. A rename done only in the global file would leave the
/// project's section under the old name with no protocol of its own, and the
/// project config would then fail to load. One helper, so a field added to a
/// provider's section is covered the day it is added: the sections are compared
/// as they would be written.
pub(super) fn project_sets_provider(cfg: &Config, global: &Config, name: &ProviderName) -> bool {
    let section = |config: &Config| {
        let mut value = config
            .providers
            .get(name)
            .and_then(|section| serde_json::to_value(section).ok())
            .unwrap_or(serde_json::Value::Null);
        // The protocol is compared as it resolves: a project restating what the
        // name already says changes nothing.
        if let Some(fields) = value.as_object_mut() {
            fields.remove("protocol");
        }
        value
    };
    let in_project =
        |check: fn(&agent::ProviderConfig) -> bool| cfg.providers.get(name).is_some_and(check);
    // The model in use is on this provider and is not the user's own choice (the
    // project names the provider, or another model on it), or a project file
    // sets `model` at all while the one in use is on it (even the user's own
    // value again): on the next start its `model` would name a provider that
    // no longer exists.
    let on_it = cfg
        .model
        .as_ref()
        .is_some_and(|model| model.provider == *name);
    let model_is_the_projects = on_it && (cfg.model != global.model || cfg.model_in_project_config);
    cfg.protocol_of(name) != global.protocol_of(name)
        || section(cfg) != section(global)
        || in_project(|section| section.project_api_key_env.is_some())
        || in_project(|section| section.in_project_config)
        || model_is_the_projects
}

/// What became of a keyring entry [`drop_entry`] was asked to remove.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Dropped {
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
pub(super) fn discard_bad_copy(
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
