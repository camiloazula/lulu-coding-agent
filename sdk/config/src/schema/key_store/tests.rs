//! The `key_store` setting: names, unknown values, the default, and what is in force.

use super::*;

#[test]
fn the_names_round_trip_and_ignore_case_and_space() {
    for store in KeyStore::ALL {
        assert_eq!(KeyStore::parse(store.as_str()), Some(store));
    }
    assert_eq!(KeyStore::parse(" ENV "), Some(KeyStore::Env));
    assert_eq!(KeyStore::parse("memory"), None);
    assert_eq!(KeyStore::parse(""), None);
}

#[test]
fn an_unknown_or_missing_value_reads_as_the_keyring() {
    let mut cfg = Config::default();
    assert_eq!(cfg.key_store(), KeyStore::Keyring);
    cfg.key_store = Some("nope".to_string());
    assert_eq!(cfg.key_store(), KeyStore::Keyring);
    cfg.key_store = Some("Env".to_string());
    assert_eq!(cfg.key_store(), KeyStore::Env);
}

#[test]
fn the_default_is_left_out_of_the_file() {
    let mut cfg = Config::default();
    cfg.set_key_store(KeyStore::Env);
    assert_eq!(cfg.key_store.as_deref(), Some("env"));
    assert!(serde_yaml::to_string(&cfg)
        .unwrap()
        .contains("key_store: env"));
    cfg.set_key_store(KeyStore::Keyring);
    assert_eq!(cfg.key_store, None);
    assert!(!serde_yaml::to_string(&cfg).unwrap().contains("key_store"));
}

/// Where the keyring is off by choice, no sentence says the machine has none.
#[test]
fn a_keyring_off_by_choice_is_not_said_to_be_missing() {
    let provider = model::ProviderName::new("Groq").unwrap();
    let mut cfg = Config::default();
    cfg.set_keyring_unavailable(true);
    // Nothing says why: as before.
    assert!(cfg
        .keyring_unavailable_note(&provider)
        .starts_with("No OS keyring on this machine"));
    assert_eq!(cfg.keyring_missing_note(), Some("OS keyring unavailable"));
    // The variable that stands in for such a machine reads as one.
    cfg.set_keys_in_force(KeysInForce::Env { by_variable: true });
    assert!(cfg
        .keyring_unavailable_note(&provider)
        .starts_with("No OS keyring on this machine"));
    assert_eq!(cfg.keyring_missing_note(), Some("OS keyring unavailable"));
    for in_force in [KeysInForce::Env { by_variable: false }, KeysInForce::Memory] {
        cfg.set_keys_in_force(in_force);
        let note = cfg.keyring_unavailable_note(&provider);
        assert!(note.starts_with("The OS keyring is off ("), "{note}");
        assert!(!note.contains("on this machine"), "{note}");
        assert!(note.contains(in_force.off_because().unwrap()), "{note}");
        assert_eq!(cfg.keyring_missing_note(), Some("OS keyring off by choice"));
    }
    // A keyring that was asked and did not answer is no choice.
    cfg.set_keys_in_force(KeysInForce::Keyring);
    assert_eq!(cfg.keyring_missing_note(), Some("OS keyring unavailable"));
    cfg.set_keyring_unavailable(false);
    assert_eq!(cfg.keyring_missing_note(), None);
}

#[test]
fn what_is_in_force_names_the_setting_only_when_it_is_the_setting() {
    assert_eq!(KeysInForce::Keyring.saved_value(), Some(KeyStore::Keyring));
    assert_eq!(
        KeysInForce::Env { by_variable: false }.saved_value(),
        Some(KeyStore::Env)
    );
    assert_eq!(KeysInForce::Env { by_variable: true }.saved_value(), None);
    assert_eq!(KeysInForce::Memory.saved_value(), None);
    assert!(!KeysInForce::Keyring.env_only());
    assert!(!KeysInForce::Memory.env_only());
    assert!(KeysInForce::Env { by_variable: true }.env_only());
}
