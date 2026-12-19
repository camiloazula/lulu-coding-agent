//! The keys the MCP servers are owed ([`ServerKeyBooks`]): read from where
//! they are kept, listed among the config options, and saved from them.

use std::sync::Mutex as StdMutex;

use agent::capabilities_core::SecretEnv;

use crate::{AcpState, Error, Result, SessionConfigOption, SessionConfigSelectOption};

/// How long a session start or a check waits for the keyring to say which keys
/// servers are owed are kept: a keyring that asks the person first never
/// holds up the editor; its answer lands in the book later.
const KEY_READ_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// The keys the MCP servers are owed: the book they are read from and
/// saved to, and the plugins' servers that ask for one. Each keeps its own
/// lock.
pub(crate) struct ServerKeyBooks {
    /// The keys MCP servers are owed from the credential store, and the store
    /// (`agent::server_keys`): set by the client's boot. With none, the config
    /// options list no key.
    pub(crate) server_keys: StdMutex<Option<agent::server_keys::KeyBook>>,
    /// The servers plugins bundle that are owed keys, as the last look at the
    /// plugin folders found them (`settings::read_server_keys`): the config
    /// options are built on every step, so they never read the folders.
    pub(crate) plugin_key_servers: StdMutex<Vec<agent::capabilities_core::ServerSecrets>>,
}

impl AcpState {
    /// Keep the keys MCP servers are owed in `book`: the config options then
    /// list one for each key a server declares.
    pub(crate) fn set_server_keys(&self, book: agent::server_keys::KeyBook) {
        if let Ok(mut held) = self.key_books.server_keys.lock() {
            *held = Some(book);
        }
    }

    /// The book of server keys, when the boot gave ACP a credential store.
    pub(crate) fn server_key_book(&self) -> Option<agent::server_keys::KeyBook> {
        self.key_books
            .server_keys
            .lock()
            .ok()
            .and_then(|held| held.clone())
    }

    /// Look at the plugins again for the keys their servers declare, then read
    /// every declared key from the store, so the options sent next say `set`
    /// or `missing` rather than `checking`. The plugin folders are read off
    /// the executor, and the keyring is given [`KEY_READ_WAIT`]: a keyring
    /// that waits on the person never holds up a session's start; a key it
    /// answers for later says `checking` until then.
    pub(crate) async fn read_server_keys(&self) {
        let Some(book) = self.server_key_book() else {
            return;
        };
        let cfg = self.current_config();
        let dirs = self
            .threads
            .workspace_dirs
            .lock()
            .map(|held| held.clone())
            .unwrap_or_default();
        let roots = self.plugin_roots(&dirs);
        let scanned = tokio::task::spawn_blocking(move || {
            let mut servers: Vec<agent::capabilities_core::ServerSecrets> = Vec::new();
            for secrets in capability_plugins::sheet::entries_in(&cfg, &roots)
                .into_iter()
                .flat_map(|entry| entry.secrets)
            {
                if !servers.iter().any(|held| held.server == secrets.server) {
                    servers.push(secrets);
                }
            }
            servers
        })
        .await;
        if let (Ok(servers), Ok(mut held)) = (scanned, self.key_books.plugin_key_servers.lock()) {
            *held = servers;
        }
        let accounts: Vec<String> = self
            .server_key_rows()
            .iter()
            .filter(|row| !row.read_only())
            .map(|row| row.account.clone())
            .collect();
        let _ = tokio::time::timeout(KEY_READ_WAIT, book.refresh(accounts)).await;
    }

    /// The keys every server declares, the user's own and the plugins' (as
    /// [`Self::read_server_keys`] last found them): the rows the config
    /// options show. Empty without a credential store. Reads no folder and no
    /// keyring: the options are built on every step's usage report.
    pub(crate) fn server_key_rows(&self) -> Vec<agent::server_keys::KeyRow> {
        let Some(book) = self.server_key_book() else {
            return Vec::new();
        };
        let cfg = self.current_config();
        let mut declared = agent::mcp_config::server_secrets(&cfg);
        if let Ok(plugins) = self.key_books.plugin_key_servers.lock() {
            for secrets in plugins.iter() {
                if !declared.iter().any(|held| held.server == secrets.server) {
                    declared.push(secrets.clone());
                }
            }
        }
        agent::server_keys::key_rows(&declared, &book, &SecretEnv::of_config(&cfg))
    }

    /// Put first among each of `entries`' notes, as `/plugins` lists them,
    /// one per key its servers are owed, in the words `/status` prints (`key
    /// missing: Tavily API key`): read from the keyring first, within
    /// [`KEY_READ_WAIT`].
    pub(crate) async fn add_plugin_key_notes(
        &self,
        entries: &mut [capability_plugins::sheet::Entry],
    ) {
        let Some(book) = self.server_key_book() else {
            return;
        };
        let declared: Vec<_> = entries
            .iter()
            .flat_map(|entry| entry.secrets.iter().cloned())
            .collect();
        let env = SecretEnv::of_config(&self.current_config());
        // A key read from the environment is never asked of the keyring.
        let accounts = agent::server_keys::key_rows(&declared, &book, &env)
            .into_iter()
            .filter(|row| !row.read_only())
            .map(|row| row.account);
        let _ = tokio::time::timeout(KEY_READ_WAIT, book.refresh(accounts)).await;
        for entry in entries {
            let notes = agent::server_keys::key_rows(&entry.secrets, &book, &env)
                .iter()
                .map(agent::server_keys::KeyRow::value_text)
                .collect::<Vec<_>>();
            entry.notes.splice(0..0, notes);
        }
    }

    /// `session/set_config_option` on a key option: `forget` clears the entry
    /// through the one shared op, `check` (or a state word, an editor sending
    /// the value back) reads the keyring again, and anything else is refused
    /// with nothing written: the option takes no key ([`key_option`]).
    pub(crate) async fn set_server_key(
        &self,
        conversation: &str,
        option: &str,
        value: &str,
    ) -> Result<()> {
        use agent::server_keys::{
            no_key_here_words, KeyState, CHECK_WORD, FORGET_WORD, STOP_WORD, USE_WORD,
        };
        let Some(book) = self.server_key_book() else {
            return Err(Error::invalid_params().data(format!("unknown config option `{option}`")));
        };
        let rows = self.server_key_rows();
        let Some(row) = agent::server_keys::find_row(&rows, option) else {
            return Err(Error::invalid_params().data(format!("unknown config option `{option}`")));
        };
        // The person's choice of `Use $VAR` (or to take it back) is the one
        // act that lets lulu read a plugin's key from its environment: it
        // writes the user's own config and the servers start again with it.
        if value == USE_WORD || value == STOP_WORD {
            let allow = value == USE_WORD;
            if allow && row.awaiting().is_none() || !allow && !row.can_stop_using() {
                return Err(Error::invalid_params()
                    .data(format!("`{value}` does not apply to this key now")));
            }
            let row = row.clone();
            self.save_default(conversation, move |cfg| {
                if allow {
                    row.allow(cfg);
                } else {
                    row.stop_using(cfg);
                }
            })
            .await;
            return Ok(());
        }
        if value == CHECK_WORD || KeyState::from_word(value).is_some() {
            if row.read_only() {
                // Nothing to read again: the environment is the one it was.
                return Ok(());
            }
            let _ = tokio::time::timeout(KEY_READ_WAIT, book.refresh([row.account.clone()])).await;
            return Ok(());
        }
        if value != FORGET_WORD {
            return Err(Error::invalid_params().data(no_key_here_words(row)));
        }
        let said = book.edit(row, "").await;
        if said.failed {
            return Err(Error::invalid_params().data(said.text));
        }
        Ok(())
    }
}

/// A key an MCP server is owed, as an ACP config option: its current value is
/// the state in a word (`set`, `missing`), named in the words `/status`
/// prints, with `check` to read the keyring again and, for a kept key,
/// `forget` to clear it. The option never takes the key: a value sent through
/// an editor sits in its protocol log and its own state (an editor may keep a
/// select's last value and send it again), and in lulu's log at trace level,
/// before lulu could refuse it; and an editor's picker offers no box to type
/// one. The description says how to set it in a terminal instead.
///
/// The option is named for the key and the server it is owed by (`name`, the
/// name the transcript and `/status` say); its id and its account keep the
/// server's id.
pub(crate) fn key_option(row: &agent::server_keys::KeyRow, name: &str) -> SessionConfigOption {
    use agent::server_keys::{set_in_terminal_words, CHECK_WORD, FORGET_WORD, STOP_WORD, USE_WORD};
    let terminal = set_in_terminal_words(row);
    let description = match row.hint() {
        Some(hint) => format!("{hint}. {terminal}"),
        None => terminal,
    };
    // A key read from the environment has one choice, where it comes from
    // and whether it is set: there is no keyring to read again and nothing to
    // forget, and the environment does not change during a run. A plugin's key
    // that waits for the person's consent has the choice that gives it
    // (`Use $VAR`), and one they gave has the choice that takes it back.
    let mut choices = if row.read_only() {
        let mut choices = vec![SessionConfigSelectOption::new(
            row.state.word(),
            row.state_words(),
        )];
        if let Some(label) = row.use_label() {
            choices.push(SessionConfigSelectOption::new(USE_WORD, label));
        }
        if let Some(label) = row.stop_label() {
            choices.push(SessionConfigSelectOption::new(STOP_WORD, label));
        }
        choices
    } else {
        vec![
            SessionConfigSelectOption::new(row.state.word(), row.value_text()),
            SessionConfigSelectOption::new(CHECK_WORD, "Check the keyring again"),
        ]
    };
    if row.is_set() && !row.read_only() {
        choices.push(SessionConfigSelectOption::new(
            FORGET_WORD,
            "Forget the key",
        ));
    }
    SessionConfigOption::select(
        row.id(),
        format!("{} ({name})", row.label()),
        row.state.word(),
        choices,
    )
    .description(description)
}
