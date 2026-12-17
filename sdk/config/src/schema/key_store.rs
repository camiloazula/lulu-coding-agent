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

use model::ProviderName;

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
        self.save_base.changed_this_session.key_store = true;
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

    /// What to tell someone whose OS keyring is unavailable, for `provider`:
    /// the environment is the only place its key can come from: the variable
    /// its `api_key_env` names, or (for the providers named `anthropic` and
    /// `openai`, while they keep their own protocol) their own variable, so a
    /// key from the environment never reaches another provider's endpoint.
    ///
    /// Where the keyring is off by the person's choice (`key_store: env`), it
    /// says that instead: the machine may have one. (`LULU_KEYRING=unavailable`
    /// stands in for a machine with none and is worded as one;
    /// `LULU_KEYRING=memory` sets no unavailable flag, so no sentence about a
    /// missing keyring is asked for.)
    #[must_use]
    pub fn keyring_unavailable_note(&self, provider: &ProviderName) -> String {
        let lead = self.keyring_off_words().map_or_else(
            || "No OS keyring on this machine".to_string(),
            |words| format!("The OS keyring is off ({words})"),
        );
        self.environment_instead(provider, &lead)
    }

    /// What to tell someone who chose `key_store: env` in this run, which still
    /// has the keyring (the choice applies from the next start): a key typed
    /// now is not kept there, because the person said lulu is to leave it
    /// alone. `None` where the keyring is already off or not chosen away.
    #[must_use]
    pub fn keyring_chosen_off_note(&self, provider: &ProviderName) -> Option<String> {
        if self.keyring_unavailable() || self.key_store() != KeyStore::Env {
            return None;
        }
        Some(self.environment_instead(
            provider,
            "key_store: env is chosen, so keys are not kept in the OS keyring (it applies from \
             the next start)",
        ))
    }

    /// `lead`, then where `provider`'s key can come from instead.
    fn environment_instead(&self, provider: &ProviderName, lead: &str) -> String {
        if let Some(var) = self
            .key_variable(provider)
            .or_else(|| self.env_key_var(provider))
        {
            return format!("{lead}. Set {var} in the environment instead.");
        }
        format!(
            "{lead}, and only the providers named `anthropic` and \
             `openai` read an environment variable of their own (ANTHROPIC_API_KEY, \
             OPENAI_API_KEY): {provider} has no key source until it has an `api_key_env`."
        )
    }

    /// What a missing key's error says about the keyring, when it was asked for
    /// none: `OS keyring unavailable`, or `OS keyring off by choice`.
    #[must_use]
    pub fn keyring_missing_note(&self) -> Option<&'static str> {
        self.keyring_unavailable().then(|| {
            if self.keyring_off_by_choice() {
                "OS keyring off by choice"
            } else {
                "OS keyring unavailable"
            }
        })
    }
}

#[cfg(test)]
mod tests;
