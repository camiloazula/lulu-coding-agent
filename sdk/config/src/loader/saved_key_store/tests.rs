//! The saved `key_store` read alone: names, a file that does not load, unknown values.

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
    let no_protocol = "key_store: env\nproviders:\n  Mine:\n    base_url: http://localhost:1/v1\n";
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
    // A file that exists and cannot be read at all (here, a directory, named
    // without the separator `temp_dir` ends in: Windows reads that as no file).
    let folder = unique_path_for_tests();
    std::fs::create_dir(&folder).unwrap();
    let saved = saved_key_store(&folder);
    std::fs::remove_dir(&folder).unwrap();
    assert_eq!(saved.store, KeyStore::Env);
    assert_eq!(saved.problem, Some(SavedKeyStoreProblem::Unreadable));
}
