//! Where this process keeps provider keys: the OS keyring or the environment
//! (the user's own config's `key_store`), unless `LULU_KEYRING` says otherwise
//! for this run, under the service of the Lulu home in force. The SDK takes all
//! three as arguments (`KeySource::choose`); choosing them is the terminal
//! client's.

use agent::boot_keys::{KeySource, KEYRING_ENV};
use agent::Config;

/// The saved `key_store` of `global` (the user's own config; a project's is
/// dropped by the merge), unless [`KEYRING_ENV`] says `keyring`, `memory` or
/// `unavailable`. Under the service of the Lulu home in force: every home, the
/// default one included, has `lulu-coding-agent:<canonical path of the home>`,
/// so a sandbox (`--home`, `LULU_HOME`, or only another `HOME`) neither reads
/// nor overwrites the user's keys.
pub(crate) fn from_env(global: &Config) -> KeySource {
    from_variable(std::env::var(KEYRING_ENV).ok().as_deref(), global)
}

/// [`from_env`] with the variable's value given: what the tests drive, since the
/// environment is the process's and shared by every test in it.
fn from_variable(variable: Option<&str>, global: &Config) -> KeySource {
    KeySource::choose(
        variable,
        global.key_store(),
        agent::credentials::service_for_home(agent::StorageDirs::lulu_home().root()),
    )
}

#[cfg(test)]
mod tests {
    use agent::config::{KeyStore, KeysInForce};

    use super::*;

    fn saved(store: KeyStore) -> Config {
        let mut cfg = Config::default();
        cfg.set_key_store(store);
        cfg
    }

    /// The saved setting is what runs when the variable says nothing: the
    /// environment, with no keyring service and an answer of unavailable.
    #[test]
    fn the_saved_env_setting_leaves_the_os_keyring_alone() {
        let source = from_variable(None, &saved(KeyStore::Env));
        assert_eq!(source.in_force(), KeysInForce::Env { by_variable: false });
        assert!(source.store.keyring_service().is_none());
        assert!(!source.store.is_available());
        assert!(source.store.get("provider:Groq").is_err());
        assert!(source.warning().is_none());
    }

    #[test]
    fn the_default_and_a_saved_keyring_use_the_home_service() {
        for cfg in [Config::default(), saved(KeyStore::Keyring)] {
            let source = from_variable(None, &cfg);
            assert_eq!(source.in_force(), KeysInForce::Keyring);
            let service = source
                .store
                .keyring_service()
                .expect("the keyring's service");
            assert!(service.starts_with("lulu-coding-agent:"), "{service}");
        }
    }

    /// `LULU_KEYRING` wins over the saved setting, both ways.
    #[test]
    fn the_variable_wins_over_the_saved_setting() {
        let env = saved(KeyStore::Env);
        assert_eq!(
            from_variable(Some("memory"), &env).in_force(),
            KeysInForce::Memory
        );
        assert_eq!(
            from_variable(Some("keyring"), &env).in_force(),
            KeysInForce::Keyring
        );
        assert_eq!(
            from_variable(Some("unavailable"), &Config::default()).in_force(),
            KeysInForce::Env { by_variable: true }
        );
        // A word it does not know is reported, and the setting applies.
        let typo = from_variable(Some("Memory"), &env);
        assert_eq!(typo.in_force(), KeysInForce::Env { by_variable: false });
        assert!(typo.warning().is_some());
    }
}
