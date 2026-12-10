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
mod tests {
    use super::*;
    use crate::loader::{remove_config_for_tests, unique_path_for_tests};

    fn read(text: &str) -> SavedKeyStore {
        let path = unique_path_for_tests();
        std::fs::write(&path, text).unwrap();
        let saved = saved_key_store(&path);
        remove_config_for_tests(&path);
        saved
    }

    #[test]
    fn no_file_or_no_setting_is_the_keyring() {
        let missing = saved_key_store(&unique_path_for_tests());
        assert_eq!(missing, SavedKeyStore::plain(KeyStore::Keyring));
        for text in ["", "# nothing\n", "model: a:b\n", "key_store:\n", "{}"] {
            assert_eq!(
                read(text),
                SavedKeyStore::plain(KeyStore::Keyring),
                "{text}"
            );
        }
    }

    #[test]
    fn the_names_are_read_whatever_the_case() {
        assert_eq!(read("key_store: env\n").store, KeyStore::Env);
        assert_eq!(read("key_store: ' ENV '\n").store, KeyStore::Env);
        assert_eq!(read("key_store: Keyring\n").store, KeyStore::Keyring);
        assert!(read("key_store: env\n").problem.is_none());
    }

    /// A provider with no protocol fails `check_protocols`, and the rest of the
    /// file may not even deserialize: the choice is still read.
    #[test]
    fn the_setting_is_read_when_the_rest_of_the_file_does_not_load() {
        let no_protocol =
            "key_store: env\nproviders:\n  Mine:\n    base_url: http://localhost:1/v1\n";
        let path = unique_path_for_tests();
        std::fs::write(&path, no_protocol).unwrap();
        assert!(super::super::read_global(&path).is_err());
        assert_eq!(saved_key_store(&path), SavedKeyStore::plain(KeyStore::Env));
        remove_config_for_tests(&path);
        // Wrong types elsewhere in the file.
        let wrong = read("key_store: env\nproviders: 7\nmodel: [1, 2]\n");
        assert_eq!(wrong, SavedKeyStore::plain(KeyStore::Env));
    }

    #[test]
    fn a_value_it_does_not_know_is_reported_and_means_the_keyring() {
        for (text, said) in [
            ("key_store: envv\n", "envv"),
            ("key_store: memory\n", "memory"),
            ("key_store: true\n", "true"),
            ("key_store: 3\n", "3"),
        ] {
            let saved = read(text);
            assert_eq!(saved.store, KeyStore::Keyring, "{text}");
            assert_eq!(
                saved.problem,
                Some(SavedKeyStoreProblem::Unrecognised(said.to_string())),
                "{text}"
            );
        }
    }

    /// The choice may be in the part that cannot be read: the keyring is not
    /// asked.
    #[test]
    fn a_file_that_is_not_readable_yaml_fails_closed_to_the_environment() {
        for text in [
            "key_store: env\n  : : [unclosed",
            "key_store: [env\n",
            "- a list\n- not a mapping\n",
            "just a scalar",
            "key_store: env\nkey_store: keyring\n",
        ] {
            let saved = read(text);
            assert_eq!(saved.store, KeyStore::Env, "{text}");
            assert_eq!(
                saved.problem,
                Some(SavedKeyStoreProblem::Unreadable),
                "{text}"
            );
        }
        // A file that exists and cannot be read at all (here, a directory).
        let saved = saved_key_store(&std::env::temp_dir());
        assert_eq!(saved.store, KeyStore::Env);
        assert_eq!(saved.problem, Some(SavedKeyStoreProblem::Unreadable));
    }
}
