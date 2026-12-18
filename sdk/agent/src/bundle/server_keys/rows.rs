//! A key's row: what the book knows of it, what the row says, and the rows of the servers.

use capabilities_core::{
    from_env_words, not_allowed_words, use_words, EnvSource, EnvStanding, SecretEnv,
    SecretFromStore, ServerSecrets,
};

use super::{KeyBook, KEY_ROW};

/// What the book knows of one key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyState {
    /// Not read yet: the answer is on its way.
    Checking,
    /// The store keeps a value.
    Set,
    /// The store keeps none.
    Missing,
    /// A value is being written.
    Saving,
    /// The entry is being forgotten.
    Forgetting,
    /// The keyring could not be read.
    Unreadable,
}

impl KeyState {
    /// The state as one word: what a frontend that has only words (ACP's
    /// config option) sends and reads back.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Checking => "checking",
            Self::Set => "set",
            Self::Missing => "missing",
            Self::Saving => "saving",
            Self::Forgetting => "forgetting",
            Self::Unreadable => "unreadable",
        }
    }

    /// The state a word names ([`Self::word`]).
    #[must_use]
    pub fn from_word(word: &str) -> Option<Self> {
        [
            Self::Checking,
            Self::Set,
            Self::Missing,
            Self::Saving,
            Self::Forgetting,
            Self::Unreadable,
        ]
        .into_iter()
        .find(|state| state.word() == word)
    }
}

/// The value of a word-only frontend's option that forgets the key.
pub const FORGET_WORD: &str = "forget";

/// The value of a word-only frontend's option that reads the key's state
/// from the store again (after it was set in a terminal).
pub const CHECK_WORD: &str = "check";

/// The value of a word-only frontend's option that allows a plugin's key to be
/// read from its variable where the keyring is off ([`KeyRow::allow`]).
pub const USE_WORD: &str = "use";

/// The value of a word-only frontend's option that takes that allowance back
/// ([`KeyRow::stop_using`]).
pub const STOP_WORD: &str = "stop";

/// Where a frontend that cannot take a key safely sends the person to set
/// it: `lulu keys set`, which reads it hidden from the terminal. An editor
/// speaking ACP is one: a value sent through it sits in the editor's protocol
/// log and its own state, and in lulu's log at trace level, before lulu sees
/// it. A key read from the environment is set by exporting its variable.
#[must_use]
pub fn set_in_terminal_words(row: &KeyRow) -> String {
    if row.read_only() {
        return export_words(row);
    }
    format!(
        "Set it in a terminal with `lulu keys set \"{}\"` (it reads the key hidden), then check again.",
        row.account
    )
}

/// What a frontend that takes no key says when one is sent anyway: nothing
/// was written, and where to set it.
#[must_use]
pub fn no_key_here_words(row: &KeyRow) -> String {
    format!(
        "Nothing was saved: lulu takes no key through the editor. {}",
        set_in_terminal_words(row)
    )
}

/// What to do about a key that is read from the environment: export its
/// variable before lulu starts, which is when the server reads it. The words
/// of every frontend that lists the key and of an edit that is refused.
#[must_use]
pub fn export_words(row: &KeyRow) -> String {
    match &row.source {
        EnvSource::Variable(variable) => format!(
            "Export {variable} before you start lulu: a server's key is read from lulu's \
             environment when the server starts."
        ),
        EnvSource::NotAllowed(variable) => format!(
            "A plugin's key is not read from lulu's environment until you allow it: choose {} \
             on the key, then export {variable} before you start lulu.",
            use_words(variable)
        ),
        EnvSource::Unusable(why) => format!("{why}."),
    }
}

/// One key a server is owed, as a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyRow {
    /// The server's id: `<plugin>/<server>`, or the user's own name.
    pub server: String,
    /// The plugin that declares the server, when one does.
    pub plugin: Option<String>,
    pub secret: SecretFromStore,
    /// Where the key is kept (`mcp:<server>:<variable>`).
    pub account: String,
    pub state: KeyState,
    /// Why the OS keyring is left alone in this run by the person's choice
    /// (`key_store: env`), when it is: the key is then read from the
    /// environment ([`Self::source`]) and can be neither read from nor kept in
    /// the keyring.
    pub off: Option<String>,
    /// Where the key is read from where the keyring is off: the variable of
    /// lulu's environment (the declared one, or the one the user's config maps
    /// it to), none until the user allows a plugin's key, or why the mapping
    /// cannot be used.
    pub source: EnvSource,
}

impl KeyRow {
    /// The row's id in a list: [`KEY_ROW`] and the account.
    #[must_use]
    pub fn id(&self) -> String {
        format!("{KEY_ROW}{}", self.account)
    }

    /// The row's label: what the declaration calls the key.
    #[must_use]
    pub fn label(&self) -> &str {
        &self.secret.label
    }

    /// The hint beside the field: `Get a key at app.tavily.com`.
    #[must_use]
    pub fn hint(&self) -> Option<String> {
        self.secret.hint()
    }

    /// Whether the key is read from the environment and nothing can be typed
    /// for it: the keyring is off by choice.
    #[must_use]
    pub fn read_only(&self) -> bool {
        self.off.is_some()
    }

    /// The variable the key is read from, where the keyring is off and the
    /// mapping can be used.
    #[must_use]
    pub fn variable(&self) -> Option<&str> {
        self.source.variable().filter(|_| self.read_only())
    }

    /// The variable a plugin's key would be read from once the person allows
    /// it, where the keyring is off and it waits for that.
    #[must_use]
    pub fn awaiting(&self) -> Option<&str> {
        self.source.awaiting().filter(|_| self.read_only())
    }

    /// The action that allows a plugin's key to be read from its variable:
    /// `Use $BRAVE_API_KEY`. `None` where nothing waits for it.
    #[must_use]
    pub fn use_label(&self) -> Option<String> {
        self.awaiting().map(use_words)
    }

    /// Allow the key to be read: write the mapping of the variable to itself
    /// into `cfg`, the user's own config (`SecretEnv::allow`). The person's
    /// act, so a frontend runs it only from an action they chose.
    pub fn allow(&self, cfg: &mut config::Config) {
        SecretEnv::allow(cfg, &self.server, &self.secret.env);
    }

    /// Whether the person allowed a plugin's key to be read, which they may
    /// take back ([`Self::stop_using`]).
    #[must_use]
    pub fn can_stop_using(&self) -> bool {
        self.plugin.is_some() && self.variable().is_some()
    }

    /// The action that takes the allowance back: `Stop using $BRAVE_API_KEY`.
    #[must_use]
    pub fn stop_label(&self) -> Option<String> {
        self.variable()
            .filter(|_| self.can_stop_using())
            .map(|variable| format!("Stop using ${variable}"))
    }

    /// Take the allowance back: the mapping goes from `cfg`, and nothing is
    /// read for the key from the next time the server starts.
    pub fn stop_using(&self, cfg: &mut config::Config) {
        SecretEnv::revoke(cfg, &self.server, &self.secret.env);
    }

    /// What is said once the person allowed the key.
    #[must_use]
    pub fn allowed_words(&self) -> String {
        let label = self.label();
        match &self.source {
            EnvSource::NotAllowed(variable) => format!(
                "Allowed {label}: it is read from ${variable} when the server starts. Export \
                 {variable} before you start lulu if it is not set."
            ),
            _ => format!("{label} is already read from lulu's environment."),
        }
    }

    /// What is said once the person took the allowance back.
    #[must_use]
    pub fn stopped_words(&self) -> String {
        format!(
            "Stopped reading {} from lulu's environment: it is not read until you allow it again.",
            self.label()
        )
    }

    /// What the row says its value is: the note `/status` prints, never the
    /// key. While the book does not know yet, or a write is running, it says
    /// that instead. Where the key is read from the environment, it says from
    /// which variable and what to do when it is not set.
    #[must_use]
    pub fn value_text(&self) -> String {
        let label = self.label();
        if self.read_only() {
            return self
                .secret
                .env_note(&self.source, self.state == KeyState::Set);
        }
        match self.state {
            KeyState::Set => self.secret.note(true),
            KeyState::Missing => self.secret.note(false),
            KeyState::Checking => format!("checking: {label}"),
            KeyState::Saving => format!("saving: {label}"),
            KeyState::Forgetting => format!("forgetting: {label}"),
            KeyState::Unreadable => format!("keyring not readable: {label}"),
        }
    }

    /// The key's state alone, for a place that names the key beside it (a
    /// labelled box): `Set`, `Missing`, `Optional: none set`; where the key is
    /// read from the environment, where from and whether it is set (`From
    /// $BRAVE_API_KEY · set`). [`Self::value_text`] is the same said where
    /// nothing else names the key.
    #[must_use]
    pub fn state_words(&self) -> String {
        if self.read_only() {
            return match &self.source {
                EnvSource::Variable(variable) => from_env_words(variable, self.env_standing()),
                EnvSource::NotAllowed(variable) => not_allowed_words(variable),
                EnvSource::Unusable(why) => why.clone(),
            };
        }
        match self.state {
            KeyState::Set => "Set".to_string(),
            KeyState::Missing if self.secret.optional => "Optional: none set".to_string(),
            KeyState::Missing => "Missing".to_string(),
            KeyState::Checking => "Checking…".to_string(),
            KeyState::Saving => "Saving…".to_string(),
            KeyState::Forgetting => "Forgetting…".to_string(),
            KeyState::Unreadable => "Keyring not readable".to_string(),
        }
    }

    /// How the key stands where it is read from the environment: set wins,
    /// then whether the server runs without it.
    fn env_standing(&self) -> EnvStanding {
        if self.state == KeyState::Set {
            EnvStanding::Set
        } else if self.secret.optional {
            EnvStanding::MissingOptional
        } else {
            EnvStanding::Missing
        }
    }

    /// Whether a value is kept (an edit that empties it forgets it).
    #[must_use]
    pub fn is_set(&self) -> bool {
        self.state == KeyState::Set
    }

    /// Whether the server cannot be called for want of this key.
    #[must_use]
    pub fn blocks_calls(&self) -> bool {
        self.state == KeyState::Missing && !self.secret.optional
    }

    /// Whether a write or a read is running.
    #[must_use]
    pub fn busy(&self) -> bool {
        matches!(
            self.state,
            KeyState::Checking | KeyState::Saving | KeyState::Forgetting
        )
    }
}

/// The key rows of `servers`, in the order they are declared, each in the
/// state `book` knows. A key the book has not read yet is asked for. Where the
/// keyring is off by choice, a key is as set as its variable is exported in
/// lulu's environment (`env` says which variable each is read from), and the
/// keyring is not asked.
#[must_use]
pub fn key_rows(servers: &[ServerSecrets], book: &KeyBook, env: &SecretEnv) -> Vec<KeyRow> {
    key_rows_in(servers, book, env, &|variable| {
        std::env::var_os(variable).is_some_and(|value| !value.is_empty())
    })
}

/// [`key_rows`] with `exported` saying whether a variable of the environment is
/// set to something: the environment is never read directly.
#[must_use]
pub fn key_rows_in(
    servers: &[ServerSecrets],
    book: &KeyBook,
    env: &SecretEnv,
    exported: &dyn Fn(&str) -> bool,
) -> Vec<KeyRow> {
    let off = book.keyring_off().map(str::to_string);
    let mut rows = Vec::new();
    for server in servers {
        for secret in &server.secrets {
            let account = secret.account(&server.server);
            let source = env.source_of(&server.server, secret);
            let state = if off.is_none() {
                KeyState::Checking
            } else if source.variable().is_some_and(exported) {
                KeyState::Set
            } else {
                KeyState::Missing
            };
            rows.push(KeyRow {
                server: server.server.clone(),
                plugin: server.plugin.clone(),
                secret: secret.clone(),
                state,
                account,
                off: off.clone(),
                source,
            });
        }
    }
    if off.is_none() {
        book.want(rows.iter().map(|row| row.account.clone()));
        for row in &mut rows {
            row.state = book.state(&row.account);
        }
    }
    rows
}
