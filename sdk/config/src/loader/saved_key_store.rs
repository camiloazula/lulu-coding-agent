//! The `key_store` the user's own config file says, read on its own.
//!
//! Where provider keys are kept is chosen before anything else about the
//! config matters, and a person who chose `env` must never be put back on the
//! OS keyring because some other part of the file did not load:
//! [`load_global_config`](super::load_global_config) falls back to the defaults
//! when the file does not parse or a provider has no protocol, and the
//! defaults say `keyring`. So the choice is read here, from the YAML alone,
//! independent of the rest of the file deserializing or passing the protocol
//! check.

use std::io::ErrorKind;
use std::path::Path;

use crate::schema::KeyStore;

/// Why [`saved_key_store`] did not simply read the setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SavedKeyStoreProblem {
    /// The file exists but cannot be read as YAML (or at all): the setting
    /// cannot be known, so keys are not read from the OS keyring until the
    /// file is fixed (`env`).
    Unreadable,
    /// The setting holds a value this build does not know (the text as the
    /// file spells it): the OS keyring applies.
    Unrecognised(String),
}

/// The `key_store` a config file saves, and what was wrong with reading it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedKeyStore {
    /// Where the file says keys are kept: the OS keyring when it says nothing
    /// or no file exists, the environment when it cannot be read.
    pub store: KeyStore,
    /// Set when `store` is not simply what the file says.
    pub problem: Option<SavedKeyStoreProblem>,
}

impl SavedKeyStore {
    fn plain(store: KeyStore) -> Self {
        Self {
            store,
            problem: None,
        }
    }
}

/// The `key_store` saved in the config file at `path`, from its YAML alone.
///
/// - No file, an empty file, or no `key_store` key: [`KeyStore::Keyring`], the
///   default.
/// - A value [`KeyStore::parse`] knows: that store.
/// - A value it does not know: the keyring, with
///   [`SavedKeyStoreProblem::Unrecognised`] so a frontend can say so.
/// - A file that exists but cannot be read, or is not a YAML mapping: fail
///   closed to [`KeyStore::Env`], with [`SavedKeyStoreProblem::Unreadable`].
///   The user's choice may be in the part that cannot be read, and the keyring
///   is only ever touched on their say.
#[must_use]
pub fn saved_key_store(path: &Path) -> SavedKeyStore {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return SavedKeyStore::plain(KeyStore::Keyring);
        }
        Err(_) => return unreadable(),
    };
    let Ok(document) = serde_yaml::from_str::<serde_yaml::Value>(&text) else {
        return unreadable();
    };
    let setting = match &document {
        serde_yaml::Value::Null => return SavedKeyStore::plain(KeyStore::Keyring),
        serde_yaml::Value::Mapping(map) => map.get("key_store"),
        _ => return unreadable(),
    };
    match setting {
        None | Some(serde_yaml::Value::Null) => SavedKeyStore::plain(KeyStore::Keyring),
        Some(serde_yaml::Value::String(value)) => {
            KeyStore::parse(value).map_or_else(|| unrecognised(value.clone()), SavedKeyStore::plain)
        }
        Some(other) => unrecognised(
            serde_yaml::to_string(other)
                .map(|text| text.trim().to_string())
                .unwrap_or_default(),
        ),
    }
}

/// [`saved_key_store`] of the user's own config file, `~/.lulu/config.yaml` of
/// the Lulu home in force. Reads the file; creates nothing.
#[must_use]
pub fn saved_global_key_store() -> SavedKeyStore {
    saved_key_store(&crate::StorageDirs::lulu_home().config_file())
}

fn unreadable() -> SavedKeyStore {
    SavedKeyStore {
        store: KeyStore::Env,
        problem: Some(SavedKeyStoreProblem::Unreadable),
    }
}

fn unrecognised(value: String) -> SavedKeyStore {
    SavedKeyStore {
        store: KeyStore::Keyring,
        problem: Some(SavedKeyStoreProblem::Unrecognised(value)),
    }
}

#[cfg(test)]
mod tests;
