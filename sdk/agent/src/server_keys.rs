//! The keys an MCP server is owed from the credential store, as every
//! frontend shows and edits them (Settings › Plugins › `<plugin>`, Settings ›
//! Integrations › MCP servers › `<plugin>/<server>`, ACP's config options).
//!
//! A server declares the environment variables it wants a key in
//! ([`ServerSecrets`]: a plugin's `secrets` stanza, or the `secrets` list of a
//! server the user configured); the value lives in the OS keyring under
//! `mcp:<server>:<variable>` and nowhere else. This module is the one row
//! model for them and the one operation that writes them:
//!
//! - [`key_rows`] turns the declared secrets into [`KeyRow`]s: a label, the
//!   address to get the key at as a hint, and a value text that is the note
//!   `/status` prints (`key set: Tavily API key`, `key missing: …`, `no key
//!   (optional): …`), never the key.
//! - [`KeyBook`] holds what the store is known to keep, and does every read
//!   and write on a thread of its own: the keyring can wait as long as the
//!   person does, so no frontend calls it on its event loop. A frontend draws
//!   rows from the book, asks it to [`KeyBook::edit`], and is woken
//!   ([`KeyBook::on_change`]) when an answer lands.
//!
//! A server's key is kept in the OS keyring, or, where the person left the
//! keyring off (`key_store: env`), is not kept by lulu at all: each declared
//! secret is read from lulu's own environment
//! ([`capabilities_core::SecretEnv`]): for a server the user configured, from
//! the variable of its own name or the one their config maps it to; for a
//! **plugin's** server, from the variable their config maps for it and from
//! none until they allow it. The rows then say where it comes from and whether
//! it is set (`From $BRAVE_API_KEY · set`, [`KeyRow::state_words`]), or that
//! it is not read until the person chooses `Use $BRAVE_API_KEY`
//! ([`KeyRow::allow`], which writes the mapping that is their consent, and
//! [`KeyRow::stop_using`], which takes it away), and offer nothing to type: an
//! edit is refused in words that name the variable ([`KeyRow::read_only`]),
//! also in the run that was started on the keyring and has been told since to
//! stop using it ([`KeyBook::keyring_chosen_off`]). Whether the variable is
//! exported is read from the environment as the rows are built, which does not
//! change during a run, and never from the keyring.
//!
//! Editing writes the entry, and an empty edit forgets it. The value is
//! never held after the write: not in a row, a hint, a notice, a log or a
//! snapshot. The MCP capability picks a key saved or forgotten here up at the
//! server's next request (each one reads the store again and, when a key
//! differs from what the server started with, starts it again), so no reload
//! follows and the book need not tell it.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};

use capabilities_core::{
    from_env_words, not_allowed_words, use_words, EnvSource, SecretEnv, SecretFromStore,
    ServerSecrets,
};
use config::credentials::{CredentialStore, ExposeSecret, SecretString};

/// The id prefix of a key row: `key:` and the account the key is kept under.
pub const KEY_ROW: &str = "key:";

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
                EnvSource::Variable(variable) => {
                    from_env_words(variable, self.state == KeyState::Set, self.secret.optional)
                }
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

/// The rows of one server among `rows`.
pub fn rows_of<'a>(rows: &'a [KeyRow], server: &'a str) -> impl Iterator<Item = &'a KeyRow> {
    rows.iter().filter(move |row| row.server == server)
}

/// The one-line notice a plugin's row shows when a key its servers need is
/// missing (`key missing: Tavily API key`): the first such key, in the words
/// `/status` prints. `None` when none is missing, optional keys included.
#[must_use]
pub fn missing_notice<'a>(rows: impl IntoIterator<Item = &'a KeyRow>) -> Option<String> {
    rows.into_iter()
        .find(|row| row.blocks_calls())
        .map(KeyRow::value_text)
}

/// The key row `row_id` names among `rows`.
#[must_use]
pub fn find_row<'a>(rows: &'a [KeyRow], row_id: &str) -> Option<&'a KeyRow> {
    rows.iter().find(|row| row.id() == row_id)
}

/// What an operation said, for the frontend to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub text: String,
    /// The operation did not do what was asked.
    pub failed: bool,
}

impl Said {
    fn ok(text: String) -> Self {
        Self {
            text,
            failed: false,
        }
    }

    fn refused(text: String) -> Self {
        Self { text, failed: true }
    }
}

/// An operation in flight: awaiting it gives what it said. Dropping it does
/// not stop it.
pub struct Done(DoneInner);

enum DoneInner {
    Now(Option<Said>),
    Later(tokio::sync::oneshot::Receiver<Said>),
}

impl std::fmt::Debug for Done {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Done(..)")
    }
}

impl Future for Done {
    type Output = Said;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Said> {
        match &mut self.0 {
            DoneInner::Now(said) => Poll::Ready(said.take().unwrap_or_else(|| {
                Said::refused("The key was not written: the answer was lost.".to_string())
            })),
            DoneInner::Later(receiver) => Pin::new(receiver).poll(cx).map(|answer| {
                answer.unwrap_or_else(|_| {
                    Said::refused(
                        "The key was not written: the keyring did not answer.".to_string(),
                    )
                })
            }),
        }
    }
}

type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct State {
    known: HashMap<String, KeyState>,
    reading: HashSet<String>,
    working: HashMap<String, KeyState>,
    wake: Option<Wake>,
    /// The person has chosen to leave the OS keyring from the next start
    /// (`key_store: env`) while this run still has it: no key is written.
    chosen_off: bool,
}

struct Inner {
    store: Arc<dyn CredentialStore>,
    /// Run on the calling thread (tests): the answer is there when the call
    /// returns.
    inline: bool,
    state: Mutex<State>,
}

/// What the credential store is known to keep for the keys servers are owed,
/// and the one place they are written. Cheap to clone; clones share it.
#[derive(Clone)]
pub struct KeyBook {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for KeyBook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyBook").finish_non_exhaustive()
    }
}

impl KeyBook {
    /// A book over `store`. Every read and write runs on a thread of its own.
    #[must_use]
    pub fn new(store: Arc<dyn CredentialStore>) -> Self {
        Self::build(store, false)
    }

    /// A book whose reads and writes run on the calling thread, so a test
    /// sees the answer when the call returns.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn inline(store: Arc<dyn CredentialStore>) -> Self {
        Self::build(store, true)
    }

    fn build(store: Arc<dyn CredentialStore>, inline: bool) -> Self {
        Self {
            inner: Arc::new(Inner {
                store,
                inline,
                state: Mutex::new(State::default()),
            }),
        }
    }

    /// Why the OS keyring is left alone in this run by the person's choice
    /// (`key_store: env`): the store says. `None` where it is used, or stands in
    /// for a machine that has none.
    #[must_use]
    pub fn keyring_off(&self) -> Option<&str> {
        self.inner.store.off_because()
    }

    /// Say whether the person has chosen the environment for the next start
    /// (`key_store: env`), which the config writer does at each save. This run
    /// may still have the keyring (the choice applies at the next start), and
    /// until then no key is written to it or forgotten from it: lulu never
    /// touches the keyring after the person said not to.
    pub fn keyring_chosen_off(&self, chosen: bool) {
        self.lock().chosen_off = chosen;
    }

    /// The words an edit of `row` is refused in while the keyring is off, or
    /// chosen off for the next start; `None` where keys can be kept.
    fn edit_refusal(&self, row: &KeyRow) -> Option<String> {
        let label = row.label();
        if let Some(why) = self.keyring_off() {
            return Some(env_words(label, row, &format!("with {why}, ")));
        }
        self.lock().chosen_off.then(|| {
            env_words(
                label,
                row,
                "key_store: env is chosen, so from the next start ",
            )
        })
    }

    /// Call `wake` whenever an answer lands, from the thread that got it, so
    /// a frontend can redraw. Replaces an earlier one.
    pub fn on_change(&self, wake: impl Fn() + Send + Sync + 'static) {
        self.lock().wake = Some(Arc::new(wake));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// What is known of the key kept under `account`.
    #[must_use]
    pub fn state(&self, account: &str) -> KeyState {
        let state = self.lock();
        state
            .working
            .get(account)
            .or_else(|| state.known.get(account))
            .copied()
            .unwrap_or(KeyState::Checking)
    }

    /// Read the keys in `accounts` the book does not know yet.
    pub fn want(&self, accounts: impl IntoIterator<Item = String>) {
        let unknown: Vec<String> = {
            let mut state = self.lock();
            accounts
                .into_iter()
                .filter(|account| {
                    !state.known.contains_key(account)
                        && !state.working.contains_key(account)
                        && state.reading.insert(account.clone())
                })
                .collect()
        };
        if !unknown.is_empty() {
            drop(self.read_accounts(unknown));
        }
    }

    /// Read `accounts` again, whatever the book knows: the config changed, or
    /// the store did. Awaiting it waits for the answers.
    pub fn refresh(&self, accounts: impl IntoIterator<Item = String>) -> Done {
        // An account already being read is read again, not skipped: the
        // returned `Done` must cover every account asked for, so a caller that
        // awaits it (ACP's `/plugins` right after a session opens, which
        // starts a read of its own) never shows `checking` for one. A second
        // read of a keyring entry has no effect beyond its answer.
        let accounts: Vec<String> = {
            let mut state = self.lock();
            let mut asked = Vec::new();
            for account in accounts {
                if state.working.contains_key(&account) {
                    continue;
                }
                state.reading.insert(account.clone());
                asked.push(account);
            }
            asked
        };
        self.read_accounts(accounts)
    }

    fn read_accounts(&self, accounts: Vec<String>) -> Done {
        let book = self.clone();
        self.run("lulu-key-read", accounts.clone(), move || {
            let store = Arc::clone(&book.inner.store);
            let answers: Vec<(String, KeyState)> = accounts
                .iter()
                .map(|account| {
                    let found = match store.get(account) {
                        Ok(Some(_)) => KeyState::Set,
                        Ok(None) => KeyState::Missing,
                        Err(_) => KeyState::Unreadable,
                    };
                    (account.clone(), found)
                })
                .collect();
            {
                let mut state = book.lock();
                for (account, found) in answers {
                    state.reading.remove(&account);
                    if !state.working.contains_key(&account) {
                        state.known.insert(account, found);
                    }
                }
            }
            book.changed();
            Said::ok(String::new())
        })
    }

    /// Edit the key of `row` to what was typed: an empty edit forgets the
    /// entry, anything else (surrounding space trimmed) is the new value. The
    /// answer says what happened, and never holds the key.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn edit(&self, row: &KeyRow, typed: &str) -> Done {
        if let Some(words) = self.edit_refusal(row) {
            return Done(DoneInner::Now(Some(Said::refused(words))));
        }
        let typed = typed.trim();
        if typed.is_empty() {
            return self.forget(row);
        }
        if typed.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Done(DoneInner::Now(Some(Said::refused(
                "A key has no spaces or line breaks. Paste only the key.".to_string(),
            ))));
        }
        self.save(row, SecretString::from(typed.to_string()))
    }

    fn save(&self, row: &KeyRow, value: SecretString) -> Done {
        let account = row.account.clone();
        let label = row.label().to_string();
        if !self.begin(&account, KeyState::Saving) {
            return busy(&label);
        }
        let book = self.clone();
        self.run("lulu-key-write", vec![account.clone()], move || {
            let result = book.inner.store.set(&account, &value);
            let said = match result {
                Ok(()) => {
                    // Redaction learns it at once, so it never shows in a
                    // request even before the server is spawned.
                    redaction::learn_secret(value.expose_secret());
                    book.finish(&account, KeyState::Set);
                    Said::ok(saved_words(&label))
                }
                Err(error) => {
                    book.finish_unchanged(&account);
                    Said::refused(save_failed_words(&label, &error.to_string()))
                }
            };
            book.changed();
            said
        })
    }

    fn forget(&self, row: &KeyRow) -> Done {
        let account = row.account.clone();
        let label = row.label().to_string();
        if !self.begin(&account, KeyState::Forgetting) {
            return busy(&label);
        }
        let book = self.clone();
        self.run("lulu-key-forget", vec![account.clone()], move || {
            let said = match book.inner.store.delete(&account) {
                Ok(()) => {
                    book.finish(&account, KeyState::Missing);
                    Said::ok(forgot_words(&label))
                }
                Err(error) => {
                    book.finish_unchanged(&account);
                    Said::refused(forget_failed_words(&label, &error.to_string()))
                }
            };
            book.changed();
            said
        })
    }

    /// Mark `account` as being worked on; whether it was free.
    fn begin(&self, account: &str, working: KeyState) -> bool {
        let mut state = self.lock();
        if state.working.contains_key(account) {
            return false;
        }
        state.working.insert(account.to_string(), working);
        drop(state);
        self.changed();
        true
    }

    fn finish(&self, account: &str, now: KeyState) {
        let mut state = self.lock();
        state.working.remove(account);
        state.known.insert(account.to_string(), now);
    }

    fn finish_unchanged(&self, account: &str) {
        self.lock().working.remove(account);
    }

    fn changed(&self) {
        let wake = self.lock().wake.clone();
        if let Some(wake) = wake {
            wake();
        }
    }

    /// Let go of `accounts` a read or a write held without an answer: the
    /// rows say what the book knew before, and the next edit is not refused
    /// as still running.
    fn release(&self, accounts: &[String]) {
        {
            let mut state = self.lock();
            for account in accounts {
                state.working.remove(account);
                state.reading.remove(account);
            }
        }
        self.changed();
    }

    /// Run `work` on a thread of its own (the keyring can wait as long as the
    /// person does; not Tokio's blocking pool, which the runtime waits for
    /// when it drops), or here for an inline book. When the work never ends
    /// (it panicked, or its thread could not be started), the `accounts` it
    /// held are let go ([`Self::release`]).
    fn run(
        &self,
        name: &str,
        accounts: Vec<String>,
        work: impl FnOnce() -> Said + Send + 'static,
    ) -> Done {
        let book = self.clone();
        let held = accounts.clone();
        let guarded = move || {
            crate::panics::catch(work).unwrap_or_else(|_| {
                book.release(&held);
                Said::refused("The keyring call failed unexpectedly.".to_string())
            })
        };
        if self.inner.inline {
            return Done(DoneInner::Now(Some(guarded())));
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        let spawned = std::thread::Builder::new()
            .name(name.to_string())
            .spawn(move || {
                let _ = tx.send(guarded());
            });
        match spawned {
            Ok(_) => Done(DoneInner::Later(rx)),
            Err(error) => {
                self.release(&accounts);
                Done(DoneInner::Now(Some(Said::refused(format!(
                    "The keyring call could not be started: {error}."
                )))))
            }
        }
    }
}

fn busy(label: &str) -> Done {
    Done(DoneInner::Now(Some(Said::refused(format!(
        "Still working on {label}; try again in a moment."
    )))))
}

/// What is said when a key is edited while the OS keyring is off by choice
/// (`lead` says why, or that it will be from the next start): a server's key
/// is then read from lulu's environment, so nothing was changed, and which
/// variable to export.
fn env_words(label: &str, row: &KeyRow, lead: &str) -> String {
    let what = match &row.source {
        EnvSource::Variable(variable) => {
            format!("{label} is read from ${variable} and no key is kept in the OS keyring")
        }
        EnvSource::NotAllowed(_) => format!(
            "{label} is not read from lulu's environment until you allow it, and no key is \
             kept in the OS keyring"
        ),
        EnvSource::Unusable(_) => format!("{label} cannot be read from lulu's environment"),
    };
    format!(
        "Could not change {label}: {lead}{what}. Nothing was changed. {}",
        export_words(row)
    )
}

/// What is said when a key was written.
#[must_use]
pub fn saved_words(label: &str) -> String {
    format!("Saved {label}. The server uses it from its next call.")
}

/// What is said when a key was forgotten.
#[must_use]
pub fn forgot_words(label: &str) -> String {
    format!("Forgot {label}.")
}

/// What is said when a key could not be written.
#[must_use]
pub fn save_failed_words(label: &str, why: &str) -> String {
    format!("Could not save {label}: {why}. Nothing was changed.")
}

/// What is said when a key could not be forgotten.
#[must_use]
pub fn forget_failed_words(label: &str, why: &str) -> String {
    format!("Could not forget {label}: {why}. Nothing was changed.")
}

#[cfg(test)]
mod tests;
