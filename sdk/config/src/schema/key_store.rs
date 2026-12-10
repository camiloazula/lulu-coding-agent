//! Where provider keys are kept: the `key_store` setting.
//!
//! The user's own config file says where lulu looks for and keeps a provider's
//! key: the OS keyring (the default), or nowhere, so that every key comes from
//! an environment variable (`api_key_env`, and the variables of the providers
//! named `anthropic` and `openai`). The setting is global-only: a project file
//! that set it could make a cloned repository choose how the user's keys are
//! read, so the project merge drops it. It applies at the next start, because
//! the store is chosen before the agent is built; what is in force now is
//! [`KeysInForce`], stamped on the config at boot.

use super::Config;

/// Where provider keys are kept, as the config saves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeyStore {
    /// The OS keyring, under the Lulu home's service.
    #[default]
    Keyring,
    /// No store: every key comes from the environment, and the OS keyring is
    /// never constructed or touched.
    Env,
}

impl KeyStore {
    pub const ALL: [Self; 2] = [Self::Keyring, Self::Env];

    /// The canonical name, as the config and `/security keys` spell it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Keyring => "keyring",
            Self::Env => "env",
        }
    }

    /// The store `value` names, without regard to case or surrounding space.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        Self::ALL
            .into_iter()
            .find(|store| value.eq_ignore_ascii_case(store.as_str()))
    }

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Keyring => "OS keyring",
            Self::Env => "Environment",
        }
    }

    #[must_use]
    pub const fn blurb(self) -> &'static str {
        match self {
            Self::Keyring => "Keys you enter are kept in the OS keyring.",
            Self::Env => {
                "Keys come from environment variables only (`api_key_env`); the OS keyring is \
                 never touched."
            }
        }
    }
}

/// Where this process keeps provider keys, which is not always what the config
/// saves: `LULU_KEYRING` wins for the run, and a change of the setting applies
/// at the next start. Stamped on the config at boot; `None` there means nothing
/// has said (a config built in code).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeysInForce {
    /// The OS keyring.
    Keyring,
    /// The environment only, the OS keyring untouched: by the saved setting, or
    /// (`by_variable`) because `LULU_KEYRING=unavailable` stands in for a
    /// machine with none, and reads as one in every sentence (the setting is the
    /// person's choice, the variable's is a pretence).
    Env { by_variable: bool },
    /// In this process's memory only (`LULU_KEYRING=memory`): nothing is
    /// read from or kept in the OS keyring.
    Memory,
}

impl KeysInForce {
    /// The saved setting this is the same as, if there is one: `memory` is
    /// the variable's alone, and a run `LULU_KEYRING` chose is never "the
    /// setting".
    #[must_use]
    pub const fn saved_value(self) -> Option<KeyStore> {
        match self {
            Self::Keyring => Some(KeyStore::Keyring),
            Self::Env { by_variable: false } => Some(KeyStore::Env),
            Self::Env { by_variable: true } | Self::Memory => None,
        }
    }

    /// Whether the keys come from the environment alone: the keyring is not
    /// asked, so a frontend says what it says of a keyring that cannot be
    /// (`Config::keyring_unavailable`). Memory mode is not: keys are kept in
    /// memory, and nothing says the keyring is missing.
    #[must_use]
    pub const fn env_only(self) -> bool {
        matches!(self, Self::Env { .. })
    }

    /// Why the OS keyring is left alone, where the person chose it: `key_store:
    /// env` or `LULU_KEYRING=memory`; `None` when it is used, and for
    /// `LULU_KEYRING=unavailable`, which stands in for a machine with none and
    /// is worded as one.
    #[must_use]
    pub const fn off_because(self) -> Option<&'static str> {
        match self {
            Self::Keyring | Self::Env { by_variable: true } => None,
            Self::Env { by_variable: false } => Some("key_store: env"),
            Self::Memory => Some("LULU_KEYRING=memory"),
        }
    }
}

impl Config {
    /// Where the saved config keeps provider keys; [`KeyStore::Keyring`] when
    /// it names none or one this build does not know. Only the user's own file
    /// sets it: the project merge drops a project's.
    #[must_use]
    pub fn key_store(&self) -> KeyStore {
        self.key_store
            .as_deref()
            .and_then(KeyStore::parse)
            .unwrap_or_default()
    }

    /// Save `store` as the setting: the default is omitted from the file. A
    /// claim ([`SessionChanges::key_store`](super::SessionChanges)): the next
    /// save writes this choice over what another process saved, where any other
    /// takes the file's.
    pub fn set_key_store(&mut self, store: KeyStore) {
        self.changed_this_session.key_store = true;
        self.key_store = match store {
            KeyStore::Keyring => None,
            other => Some(other.as_str().to_string()),
        };
    }

    /// Where this process keeps provider keys, as boot stamped it; `None` for
    /// a config no boot has seen.
    #[must_use]
    pub fn keys_in_force(&self) -> Option<KeysInForce> {
        self.keys_in_force
    }

    /// Record where this process keeps provider keys (boot does).
    pub fn set_keys_in_force(&mut self, in_force: KeysInForce) {
        self.keys_in_force = Some(in_force);
    }

    /// Why the OS keyring is off in this process by choice (see
    /// [`KeysInForce::off_because`]), `None` when it is used or merely
    /// unavailable.
    #[must_use]
    pub fn keyring_off_words(&self) -> Option<&'static str> {
        self.keys_in_force.and_then(KeysInForce::off_because)
    }

    /// Whether the OS keyring is off in this process by choice, as opposed to
    /// missing or unanswering.
    #[must_use]
    pub fn keyring_off_by_choice(&self) -> bool {
        self.keyring_off_words().is_some()
    }
}

#[cfg(test)]
mod tests {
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
}
